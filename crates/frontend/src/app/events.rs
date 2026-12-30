//! Worker events into the UI: the drain, voice and screen events, and the big `NetworkMessage` dispatch.
//!
//! A child of `app`: everything private to `AppState` is in reach
//! through `super::*`, so these are the same methods, only filed.

// A child module of `app`: its parent's private items and imports are
// its own, which is the whole point of the file split.
#[allow(clippy::wildcard_imports)]
use super::*;

impl AppState {
    /// Drain every worker channel. Bounded like the FLTK loop was, and
    /// `FrameReady` is coalesced per stream: if frames queued while the
    /// UI thread was busy, blitting each stale frame just replays the
    /// past — show the newest, skip the rest.
    pub(super) fn drain(app: &Rc<RefCell<AppState>>) {
        let mut st = app.borrow_mut();

        // Global hotkeys — collect first, then handle.
        let mut hotkey_actions = Vec::new();
        if let Some(hotkeys) = &st.hotkeys {
            while let Some(action) = hotkeys.poll() {
                hotkey_actions.push(action);
            }
        }
        for (action, pressed) in hotkey_actions {
            if !st.connected {
                continue;
            }
            match (action, pressed) {
                // A hold, not a toggle: both edges matter.
                (BindableAction::PushToTalk, held) => {
                    st.voice.tx.send(VoiceControl::PushToTalkHeld(held)).ok();
                    st.main.global::<State>().set_ptt_held(held);
                }
                (_, false) => {}
                (BindableAction::ToggleMute, true) => st.handle_toggle_mute(),
                (BindableAction::ToggleDeafen, true) => st.handle_toggle_deafen(),
                (BindableAction::ToggleScreenShare, true) => st.handle_toggle_screenshare(),
            }
        }

        // A bounded share each pass, so one busy source cannot hold the
        // event loop; what is left posts the next pass at once. The
        // cut-off used to wait for the next message or the 2 s timer —
        // a join burst on a big server left rows late.
        let mut more = false;
        for _ in 0..256 {
            match st.network.msg_rx.try_recv() {
                Ok(msg) => st.handle_network_message(msg),
                Err(_) => break,
            }
        }
        more |= !st.network.msg_rx.is_empty();

        for _ in 0..32 {
            match st.voice.event_rx.try_recv() {
                Ok(evt) => st.handle_voice_event(evt),
                Err(_) => break,
            }
        }
        more |= !st.voice.event_rx.is_empty();

        // Our camera (1.5): its few events, and the self-view's newest
        // picture.
        while let Ok(evt) = st.camera.event_rx.try_recv() {
            st.handle_camera_event(evt);
        }

        // Non-frame screen events, forwarded by the present-prep
        // thread (which owns screen.event_rx now — see present.rs).
        for _ in 0..64 {
            match st.ui_screen_rx.try_recv() {
                Ok(evt) => st.handle_screen_event(evt),
                Err(_) => break,
            }
        }
        more |= !st.ui_screen_rx.is_empty();
        if more {
            super::wake();
        }
        // Frames arrive as ready-made SharedPixelBuffers: the copy was
        // paid on the prep thread; presenting is an Image wrap + a
        // property set. Newest-per-stream (older frames were coalesced
        // prep-side, before anyone paid for their conversion).
        let now = Instant::now();
        let is_camera = |id: &u64| id & client::protocol::recording::CAMERA_TRACK_BIT != 0;
        let (prepared, wait) = {
            let st = &mut *st;
            let mut slots = st.present.slots.lock().unwrap();
            // A phone draws the whole screen for whatever changed, so its
            // cameras wait for each other. A stream's picture draws it
            // anyway, and takes them along.
            let stream = !slots.keys().all(is_camera);
            let wait = if SINGLE_WINDOW_HOST && !stream {
                let waiting = !slots.is_empty() || st.camera.shared.preview_waits();
                st.camera_pace.wait(waiting, now)
            } else {
                None
            };
            let prepared: Vec<_> = if wait.is_none() {
                slots.drain().map(|(_, f)| f).collect()
            } else {
                Vec::new()
            };
            (prepared, wait)
        };
        if let Some(wait) = wait {
            if !st.camera_timer.running() {
                st.camera_timer
                    .start(slint::TimerMode::SingleShot, wait, super::wake);
            }
            return;
        }
        st.take_camera_preview();
        for frame in prepared {
            st.present_frame(frame);
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  EVENT HANDLERS
    // ════════════════════════════════════════════════════════════════

    pub(super) fn handle_voice_event(&mut self, evt: VoiceEvent) {
        match evt {
            VoiceEvent::Started => {
                // No sound here: this event fires whenever the engine
                // boots, including for standalone mic tests. The join
                // ding is sent from handle_init_client instead.
                info!("Voice engine ready");
            }
            VoiceEvent::Error(what, detail) => {
                log::warn!("voice: {what:?}: {detail}");
                let key = match what {
                    client::voice::VoiceFailure::NoPlayback => "voice-failed-playback",
                    client::voice::VoiceFailure::NoMicrophone => "voice-failed-microphone",
                    client::voice::VoiceFailure::InputDevice => "voice-failed-input",
                    client::voice::VoiceFailure::OutputDevice => "voice-failed-output",
                };
                self.show_settings_error(&t!(key), crate::settingsui::TAB_AUDIO);
            }
            // Our own speech shows from this local edge, at once; the
            // server's echo of it is ignored (`UserSpeaking`).
            VoiceEvent::SpeakingChanged(speaking) => {
                if let Some(id) = self.session.our_client_id {
                    if let Some(user) = self.session.users.get_mut(&id) {
                        user.is_speaking = speaking;
                    }
                    self.refresh_voice_row(id);
                }
            }
        }
    }

    /// Present one prepared frame: wrap the (already-copied) pixel
    /// buffer in an Image handle and hand it to the viewer window. The
    /// heavy work happened on the prep thread; this path stays well
    /// under a millisecond, which is what lets the UI keep up with
    /// 60 fps streams.
    pub(super) fn present_frame(&mut self, f: crate::present::PreparedFrame) {
        // A camera's picture goes to its tile in Channel view.
        if f.meta.client_id & client::protocol::recording::CAMERA_TRACK_BIT != 0 {
            let meta = f.meta;
            if self.camera_frame(f) {
                self.tally_shown(&meta);
            }
            return;
        }
        let Some(viewer) = self.viewers.get_mut(&f.meta.client_id) else {
            return;
        };
        viewer.update_frame(f.buffer, &f.meta);
        self.tally_shown(&f.meta);
    }

    /// For the stream's summary line (`client::viewlog`): decoded →
    /// handed to the UI, this side's whole share of a frame's way. A
    /// camera's line counted none, so a tile that stopped changing
    /// could not be told from frames that stopped coming.
    fn tally_shown(&self, meta: &client::screen::FrameMeta) {
        let to_screen = u64::try_from(meta.decoded_at.elapsed().as_micros()).unwrap_or(u64::MAX);
        if let Ok(mut tallies) = self.screen.shared.present.lock() {
            let tally = tallies.entry(meta.client_id).or_default();
            tally.shown += 1;
            tally.to_screen_us = tally.to_screen_us.saturating_add(to_screen);
            tally.to_screen_max_us = tally.to_screen_max_us.max(to_screen);
        }
    }

    pub(super) fn handle_screen_event(&mut self, evt: ScreenEvent) {
        match evt {
            ScreenEvent::SharingStarted { quality } => {
                info!("Screen share started: {quality}");
                self.push_activity(&t!("chat-share-started", "quality" => quality.to_string()));
                self.main.global::<State>().set_sharing(true);
                // The stats line's 1-second timer, for as long as the
                // share lasts. (It was never stopped: one tick a second
                // for good after the first share, and one more timer
                // with every share after it — review P2-38.)
                self.stream_stats_timer.start(
                    slint::TimerMode::Repeated,
                    Duration::from_secs(1),
                    move || with_current(AppState::update_stream_stats),
                );
            }
            ScreenEvent::SharingStopped => {
                info!("Screen share stopped");
                self.push_activity(&t!("chat-share-stopped"));
                self.main.global::<State>().set_sharing(false);
                self.stop_stream_stats();
            }
            ScreenEvent::Error(what, detail) => {
                log::warn!("screen: {what:?}: {detail}");
                match what {
                    client::screen::ScreenFailure::Capture => {
                        self.show_error(&t!("share-failed-capture"));
                    }
                    client::screen::ScreenFailure::Encoder => self.show_settings_error(
                        &t!("share-failed-encoder"),
                        crate::settingsui::TAB_STREAM,
                    ),
                    client::screen::ScreenFailure::Decoder => {
                        self.show_error(&t!("stream-failed-decoder"));
                    }
                }
            }
            // Frames never reach this handler anymore: the
            // present-prep thread consumes them from screen.event_rx
            // and the UI receives PreparedFrames through the slot map
            // instead (see present.rs / present_frame below).
            ScreenEvent::FrameReady { .. } => {
                debug_assert!(false, "FrameReady is consumed by the present-prep thread");
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn handle_network_message(&mut self, msg: NetworkMessage) {
        match msg {
            NetworkMessage::Server(msg) => self.handle_server_message(msg),
            NetworkMessage::Connected {
                cameras,
                fixed_recordings,
            } => {
                self.connected = true;
                self.sync_device_timer();
                self.begin_chat_settling();
                self.session.stage.server_cameras = cameras;
                self.session.live.fixed_recordings = fixed_recordings;
                self.sync_camera_button();
                // Keybinds act only in a session: watched from here to
                // `teardown_connection`.
                if let Some(hotkeys) = &mut self.hotkeys {
                    hotkeys.set_connected(true);
                }
                self.account_deleted = false;
                self.reconnect_attempts = 0;
                self.main.global::<State>().set_error_text("".into());
                self.clear_connect_verdicts();
                // Admitted: from now on the key is the login, so the
                // code has done its one job.
                if let Some(server) = self.settings.default_server_mut()
                    && server.invite_code.take().is_some()
                {
                    self.save_settings();
                    crate::settingsui::refresh_servers(self);
                }
                crate::settingsui::refresh_safety(self);
            }
            NetworkMessage::NeedInvite { why } => {
                let s = self.main.global::<State>();
                match why {
                    client::NeedInviteReason::UnknownKey => {
                        info!("Connect refused: this device needs an invite");
                        s.set_invite_prompt_text(t!("connect-need-invite").into());
                        s.set_invite_prompt(true);
                    }
                    client::NeedInviteReason::KeyRetired => {
                        info!("Connect refused: this device was unlinked");
                        s.set_invite_prompt(false);
                        s.set_connect_notice(t!("connect-key-retired").into());
                    }
                }
            }
            NetworkMessage::InviteInvalid { why } => {
                info!("Connect refused: invite {why:?}");
                // Whatever code we stored is no good; do not resend it.
                if let Some(server) = self.settings.default_server_mut() {
                    server.invite_code = None;
                }
                self.save_settings();
                let s = self.main.global::<State>();
                s.set_invite_prompt_text(
                    t!(match why {
                        client::InviteInvalidReason::Expired => "connect-invite-expired",
                        client::InviteInvalidReason::Revoked => "connect-invite-revoked",
                        client::InviteInvalidReason::Exhausted => "connect-invite-exhausted",
                        client::InviteInvalidReason::Unknown => "connect-invite-unknown",
                    })
                    .into(),
                );
                s.set_invite_code("".into());
                s.set_invite_prompt(true);
            }
            NetworkMessage::NameInUse => {
                info!("Connect refused: name in use");
                self.main
                    .global::<State>()
                    .set_connect_notice(t!("nickname-taken").into());
            }
            NetworkMessage::FileMessage {
                conv,
                from,
                username,
                id,
                ts,
                client_id,
                attachment,
            } => {
                if self.is_blocked(&from) {
                    self.hide_message(id);
                    return;
                }
                let key = match conv {
                    client::ConvRef::General => None,
                    client::ConvRef::Dm(_) => Some(from),
                };
                let file = app_core::chat::FileMeta {
                    blob: attachment.blob_id,
                    name: attachment.name.clone(),
                    mime: attachment.mime.clone(),
                    size: attachment.size,
                };
                match conv {
                    client::ConvRef::General => {
                        let meta = Meta {
                            id,
                            ts: format_wall_time(ts),
                            ts_ms: ts,
                            day: local_day(ts),
                            user: username,
                            author: Some(from),
                            own: Some(client_id) == self.session.our_client_id,
                            pending: false,
                        };
                        // Our own post came back: the ack already turned
                        // the placeholder into this message.
                        let already = self.with_conversation(None, |app| app.history.has(id));
                        if !already {
                            self.want_picture(&file, key, id);
                            self.push_chat_file(&meta, file);
                        }
                    }
                    // The picture is fetched where the card is shown
                    // (`take_direct`): a DM never opened gets it with
                    // its page, and it used to be fetched twice.
                    client::ConvRef::Dm(_) => {
                        self.take_direct(from, &username, id, ts, Incoming::File(file));
                    }
                }
            }
            NetworkMessage::ConnectionLost { kind, detail } => {
                const MAX_AUTO_RECONNECTS: u32 = 5;
                // Network, not credentials: come back on our own, with
                // backoff (`reconnect_wait`), instead of dumping the
                // user on the connect screen with a transport error.
                // The user sees one plain sentence per kind; the
                // transport's wording goes to the log only.
                log::warn!("connection lost ({kind:?}): {detail}");
                let what = t!(match kind {
                    LossKind::Timeout => "error-lost-timeout",
                    LossKind::Reset => "error-lost-reset",
                    LossKind::Unreachable => "error-lost-unreachable",
                    LossKind::ServerRestart => "error-lost-restart",
                    LossKind::Full => "error-server-full",
                });
                // Where to go back to, if the reconnect is automatic.
                // Only a live session knows: a retry that failed in turn
                // is not in any room, and used to overwrite the room
                // saved when the session was lost.
                if self.connected {
                    self.rejoin_channel = if self.in_lobby() {
                        None
                    } else {
                        self.our_channel().map(|c| self.channel_name(c))
                    };
                }
                // In a room the host was holding the device awake.
                let was_in_room = self.kept_alive == Some(true);
                // A retry that failed never had a session: the last
                // teardown already cleared everything this one would.
                if self.connected || self.session.our_client_id.is_some() {
                    self.teardown_connection();
                }
                // Retrying: the host keeps the process alive meanwhile
                // (on a phone in the background, the retry could not run
                // otherwise).
                self.reconnect_hold = self.reconnect_attempts < MAX_AUTO_RECONNECTS;
                if self.reconnect_hold && was_in_room {
                    // Said again, as it was: Android's wake lock for a
                    // room runs out by itself and the
                    // audio streams that kept the device awake after
                    // that are closed now, so the retries get a new one.
                    crate::host::keep_alive(Some(&self.server_name), true);
                }
                self.show_connect_phase();
                if self.reconnect_attempts >= MAX_AUTO_RECONNECTS {
                    // On the card until the next try: no retry follows,
                    // so the 5 s toast left nothing to explain why.
                    self.main
                        .global::<State>()
                        .set_connect_notice(format!("{what} {}", t!("error-lost-gave-up")).into());
                } else {
                    self.reconnect_attempts += 1;
                    let wait = reconnect_wait(kind, self.reconnect_attempts);
                    let secs_text = wait.as_secs().max(1).to_string();
                    self.show_toast(
                        ToastKind::Warning,
                        &format!(
                            "{what} {}",
                            t!("error-reconnecting", "secs" => secs_text.as_str())
                        ),
                    );
                    self.reconnect_timer
                        .start(slint::TimerMode::SingleShot, wait, move || {
                            with_current(|app| {
                                if !app.connected {
                                    let nickname = app.settings.user.nickname.clone();
                                    app.handle_connect(&nickname);
                                }
                            });
                        });
                }
            }
            NetworkMessage::ServerIdentity {
                fingerprint,
                first_use,
            } => {
                // Trust on first use (or a signed key rotation): pin it
                // on the server entry so a different key is refused
                // from now on.
                let changed = self
                    .settings
                    .default_server()
                    .is_none_or(|s| s.fingerprint.as_deref() != Some(fingerprint.as_str()));
                if changed {
                    if let Some(server) = self.settings.default_server_mut() {
                        server.fingerprint = Some(fingerprint.clone());
                    }
                    self.save_settings();
                    crate::settingsui::refresh_servers(self);
                    if first_use {
                        info!("Pinned server identity {fingerprint}");
                        self.push_activity(
                            &t!("chat-identity-pinned", "fingerprint" => fingerprint.as_str()),
                        );
                    }
                }
            }
            NetworkMessage::IdentityChanged { expected, observed } => {
                // Nothing was sent to that server. No silent accept: the
                // user decides, by editing (or clearing) the pin.
                let text = t!(
                    "error-identity-changed",
                    "expected" => expected.as_str(),
                    "observed" => observed.as_str()
                );
                self.teardown_connection();
                self.show_connect_phase();
                // Stays on the card: it holds both fingerprints, which
                // take longer than 5 s to compare.
                self.main.global::<State>().set_connect_notice(text.into());
            }
            NetworkMessage::Disconnected { kind, detail } => {
                log::info!("disconnected ({kind:?}): {detail}");
                let what = match &kind {
                    // Said nowhere: the user knows.
                    DisconnectKind::UserRequested => String::new(),
                    DisconnectKind::Refused(client::RefusedReason::ServerFull) => {
                        t!("error-server-full")
                    }
                    DisconnectKind::Refused(client::RefusedReason::RateLimited) => {
                        t!("error-refused-rate-limited")
                    }
                    DisconnectKind::Refused(client::RefusedReason::Banned { until, reason }) => {
                        restriction_line("error-banned", *until, reason, "")
                    }
                    DisconnectKind::Refused(_) | DisconnectKind::Outdated => {
                        t!("error-outdated")
                    }
                    DisconnectKind::Removed { kind, reason, by } => {
                        let (key, until) = match kind {
                            client::RemovedKind::Disconnected => ("removed-disconnected", None),
                            client::RemovedKind::Kicked => ("removed-kicked", None),
                            client::RemovedKind::Banned { until } => ("removed-banned", *until),
                            client::RemovedKind::Replaced => ("removed-replaced", None),
                        };
                        restriction_line(key, until, reason, by)
                    }
                    DisconnectKind::LocalError => {
                        t!("error-local")
                    }
                    DisconnectKind::Other => t!("error-lost-generic"),
                };
                // The removal after our own account deletion is that,
                // not a kick: say what happened instead.
                let what = if std::mem::take(&mut self.account_deleted)
                    && matches!(kind, DisconnectKind::Removed { .. })
                {
                    self.account_deleted_notice()
                } else {
                    what
                };
                if self.connected {
                    self.teardown_connection();
                    self.show_connect_phase();
                } else {
                    // A retry that ended in a verdict: no reconnect is
                    // on its way any more, so the host lets go. The
                    // hold taken for the retry outlived it, and
                    // Android's "Connected" notification stayed up.
                    self.reconnect_hold = false;
                    self.kept_alive = None;
                    crate::host::keep_alive(None, false);
                }
                match kind {
                    DisconnectKind::UserRequested => {}
                    // Verdicts that stay on the card until the next try:
                    // a version mismatch too, which a retry cannot mend.
                    DisconnectKind::Refused(client::RefusedReason::Banned { .. })
                    | DisconnectKind::Removed { .. }
                    | DisconnectKind::Outdated => {
                        self.main.global::<State>().set_connect_notice(what.into());
                    }
                    // A full server is theirs, not ours: a warning.
                    DisconnectKind::Refused(client::RefusedReason::ServerFull) => {
                        self.show_toast(ToastKind::Warning, &what);
                    }
                    _ => self.show_error(&what),
                }
            }
            NetworkMessage::UserLeft {
                client_id,
                username,
            } => self.handle_user_left(client_id, &username),
            NetworkMessage::TextMessage {
                client_id,
                id,
                ts,
                username,
                text,
                author,
            } => {
                // The server keeps a blocked person's posts from us;
                // this is the backstop (an older server, a race with a
                // block just made).
                let author = author.or_else(|| self.account_of(client_id));
                if author.is_some_and(|a| self.is_blocked(&a)) || self.client_blocked(client_id) {
                    self.hide_message(id);
                    return;
                }
                let meta = Meta {
                    id,
                    ts: format_wall_time(ts),
                    ts_ms: ts,
                    day: local_day(ts),
                    user: username,
                    author,
                    own: Some(client_id) == self.session.our_client_id,
                    pending: false,
                };
                if meta.own {
                    self.session.chat.own_texts.insert(id, text.clone());
                }
                // Render shortcodes from clients that send them raw.
                let text = app_core::emoji::for_display(&text);
                self.push_chat_message(&meta, &text, false);
                // Ordinary messages are silent by design; a mention may
                // chime if the person asked for it.
                if !meta.own && self.settings.sounds.mention_on() && self.mentions_us(&text) {
                    self.alert_mention(&meta.user, &text);
                }
            }
            NetworkMessage::UploadProgress { upload, pct } => {
                // The ring on that upload's own card — a file's or an
                // image's. One that has no card (the
                // avatar) or whose card is gone shows nowhere.
                let card = match upload {
                    client::network::UploadKey::Image(token) => self
                        .session
                        .transfers
                        .image_uploads
                        .contains(&token)
                        .then_some((None, token)),
                    client::network::UploadKey::Blob(upload_id) => self
                        .session
                        .transfers
                        .pending_uploads
                        .get(&upload_id)
                        .map(|u| (u.conv, u.placeholder)),
                };
                if let Some((conv, id)) = card {
                    self.set_transfer(conv, id, Some((1, i32::from(pct.min(99)))));
                }
            }
            NetworkMessage::ImageMessage {
                client_id,
                id,
                ts,
                username,
                data,
            } => {
                if self.client_blocked(client_id) {
                    self.hide_message(id);
                    return;
                }
                let meta = Meta {
                    id,
                    ts: format_wall_time(ts),
                    ts_ms: ts,
                    day: local_day(ts),
                    user: username.clone(),
                    author: self.account_of(client_id),
                    own: Some(client_id) == self.session.our_client_id,
                    pending: false,
                };
                if meta.own {
                    self.drop_oldest_image_card();
                }
                let shown =
                    self.with_conversation(None, |app| media::push_image_row(app, &meta, data));
                if !shown {
                    self.push_chat_system(
                        &t!("chat-image-undisplayable", "name" => username.as_str()),
                    );
                }
            }
            NetworkMessage::NetworkStats {
                rtt_ms,
                loss_pct,
                kbps_up,
                kbps_down,
            } => {
                // Skip the label churn when nobody can see it (window in
                // the tray or minimized). Labels refresh at the next 2 s
                // sample once visible again.
                if self.main_on_screen() {
                    let audio_ms = self.voice.shared.jitter_buffer_ms();
                    self.update_link(stats::LinkSample {
                        rtt_ms,
                        loss_pct,
                        audio_ms,
                        kbps_up,
                        kbps_down,
                    });
                }
            }
            NetworkMessage::DownloadProgress { blob_id, pct } => {
                self.download_progress(blob_id, pct);
            }
            NetworkMessage::DownloadDone { blob_id, path } => self.download_done(blob_id, path),
            NetworkMessage::DownloadFailed { blob_id } => self.download_failed(blob_id),
            NetworkMessage::BlobProgress { blob_id, pct } => {
                if let Some(d) = self.session.transfers.pending_downloads.get(&blob_id) {
                    let (conv, msg_id) = (d.conv, d.msg_id);
                    self.set_transfer(conv, msg_id, Some((2, i32::from(pct))));
                }
            }
            NetworkMessage::BlobFailed { blob_id } => {
                // Asked again the next time it is wanted: a failure
                // used to keep it pending, never fetched again this
                // session.
                self.session.transfers.pending_pictures.remove(&blob_id);
                self.session.avatar_fetches.remove(&blob_id);
                if let Some(PendingDownload { name, conv, msg_id }) =
                    self.session.transfers.pending_downloads.remove(&blob_id)
                {
                    self.set_transfer(conv, msg_id, None);
                    self.show_toast(
                        ToastKind::Warning,
                        &t!("download-failed", "name" => name.as_str()),
                    );
                }
            }
            NetworkMessage::Blob { blob_id, data } => {
                if let Some(rows) = self.session.transfers.pending_pictures.remove(&blob_id) {
                    let shared: std::sync::Arc<[u8]> = data.as_slice().into();
                    for (conv, msg_id) in rows {
                        let bytes = std::sync::Arc::clone(&shared);
                        self.with_conversation(conv, |app| {
                            media::picture_from_file(app, msg_id, bytes);
                        });
                    }
                }
                // Only what a look asked for is an avatar. Every other
                // blob used to land here too — each chat picture decoded
                // on the UI thread, kept for the session and written to
                // the avatar cache for good.
                if self.session.avatar_fetches.remove(&blob_id) {
                    self.take_avatar_blob(blob_id, &data);
                }
                if let Some(PendingDownload { name, conv, msg_id }) =
                    self.session.transfers.pending_downloads.remove(&blob_id)
                {
                    self.set_transfer(conv, msg_id, None);
                    self.save_download(blob_id, name, conv, msg_id, data);
                }
            }
            // ── 1.1.1: direct messages — the conversation UI is the
            // next drop; until then a DM lands in the general view
            // marked as such, and a refusal is a toast. ───────────
            NetworkMessage::Direct {
                from,
                username,
                id,
                ts,
                text,
            } => {
                self.take_direct(from, &username, id, ts, Incoming::Text(&text));
            }
        }
    }

    /// What the server said, forwarded as it came. No catch-all, here as
    /// in the network thread: a new message is a compile error on both
    /// sides until someone says where it goes.
    #[allow(clippy::too_many_lines)]
    fn handle_server_message(&mut self, msg: ServerMessage) {
        use ServerMessage as M;
        match msg {
            M::Session {
                user_id,
                permissions,
                persistent,
            } => {
                self.session.permissions = permissions;
                self.session.our_user_id = Some(user_id);
                self.session.server_persistent = persistent;
                log::info!(
                    "session: user {}, permissions {permissions:#x}, persistent {persistent}",
                    short_id(&user_id)
                );
                self.push_permissions();
                self.send_own_profile();
            }
            M::InviteCreated {
                code,
                grants_role,
                expires_at,
                max_uses,
            } => self.on_invite_created(&code, grants_role, expires_at, max_uses),
            M::InviteDenied { reason } => self.on_invite_denied(reason),
            M::History {
                conv,
                messages,
                more,
            } => self.on_history(conv, &messages, more),
            M::HistoryUnavailable { retry_secs, .. } => {
                self.session.chat.history_page_pending = None;
                self.main.global::<State>().set_history_loading(false);
                self.push_chat_system(&t!("chat-history-unavailable", "secs" => retry_secs));
            }
            M::MessageEdited { msg_id, text } => self.on_message_edited(msg_id, &text),
            M::MessageDeleted { msg_id } => self.on_message_deleted(msg_id),
            M::ChatRateLimited { retry_ms } => {
                let secs = retry_ms.div_ceil(1000);
                self.show_toast(ToastKind::Warning, &t!("chat-rate-limited", "secs" => secs));
                self.session.said_refusal = Some((SaidRefusal::RateLimited, Instant::now()));
            }
            M::ProgressUpdate { xp, level } => self.on_level_up(xp, level),
            M::UserProgress {
                client_id,
                xp,
                level,
            } => {
                if let Some(user) = self.session.users.get_mut(&client_id) {
                    user.xp = Some(xp);
                    user.level = level;
                    self.update_user_list();
                }
            }
            M::RoleList { roles } => {
                self.session.roles = roles.into_iter().map(|r| (r.id, r)).collect();
                // Custom names on the cards, and in the roster's menu.
                self.update_user_list();
                crate::adminui::roles_changed(self);
            }
            // The log lives in the admin panel's Audit tab (1.5).
            M::AuditLine { entry } => crate::adminui::audit_line(self, &entry),
            M::HistoryAttachments { conv, items } => self.on_history_attachments(conv, items),
            M::ChannelDetails {
                channel_id,
                stable_id,
                owner,
                min_role,
                permanent,
                afk_after_min,
                is_afk,
            } => {
                let facts = ChannelFacts {
                    stable_id,
                    owner,
                    min_role,
                    permanent,
                    afk_after_min,
                    is_afk,
                };
                self.session.channel_details.insert(channel_id, facts);
                // One per channel after every list: cheap to re-derive
                // the sidebar each time, and the gates are right the
                // moment the last one lands.
                self.rebuild_channels();
                self.update_user_list();
            }
            M::ChannelDenied { reason } => self.on_channel_denied(reason),
            M::MovedIdle { after_min } => {
                let line = t!("chat-moved-idle", "min" => after_min);
                self.push_activity(&line);
                self.show_toast(ToastKind::Info, &line);
            }
            M::UserDetails {
                client_id,
                user_id,
                roles,
                level,
            } => self.on_user_details(client_id, user_id, &roles, level),
            M::Restricted {
                kind,
                until,
                reason,
            } => self.on_restricted(kind, until, &reason),
            M::RestrictionLifted { kind } => self.on_restriction_lifted(kind),
            M::AdminResult { request_id, result } => {
                self.handle_admin_result(request_id, result);
            }
            M::Init {
                usernames,
                client_id,
                server_name,
                greeting,
                channels,
                memberships,
            } => {
                self.handle_init_client(
                    client_id,
                    &usernames,
                    &server_name,
                    &greeting,
                    &channels,
                    &memberships,
                );
                self.open_pending_notice();
            }
            M::UserJoined {
                client_id,
                username,
                channel_id,
            } => self.handle_user_joined(client_id, username, channel_id),
            M::UserMovedChannel {
                client_id,
                channel_id,
            } => {
                let was = self.our_channel();
                self.handle_user_moved(client_id, channel_id);
                if Some(client_id) == self.session.our_client_id && was != Some(channel_id) {
                    self.arrived_in(channel_id);
                    self.cameras_after_our_move();
                }
            }
            M::JoinChannelDenied { channel_id, reason } => {
                self.handle_channel_join_denied(channel_id, reason);
            }
            M::ChannelListUpdated {
                channels,
                memberships,
            } => self.on_channel_list(&channels, &memberships),
            // Speaking and audio state touch one row, never the whole
            // roster.
            M::Speaking {
                client_id,
                is_speaking,
            } => {
                // Ours is the local edge's (`SpeakingChanged`): handling
                // the echo too updated our row twice per edge.
                if Some(client_id) != self.session.our_client_id {
                    if let Some(user) = self.session.users.get_mut(&client_id) {
                        user.is_speaking = is_speaking;
                    }
                    self.refresh_voice_row(client_id);
                }
            }
            M::AudioState {
                client_id,
                muted,
                deafened,
            } => {
                if let Some(user) = self.session.users.get_mut(&client_id) {
                    user.is_self_muted = muted;
                    user.is_self_deafened = deafened;
                }
                self.refresh_voice_row(client_id);
            }
            M::ShareDenied { reason } => {
                // The screen thread starts capturing optimistically
                // before the server answers — stop it so local state
                // matches the server's.
                if self.screen.shared.is_sharing.load(Ordering::Relaxed) {
                    self.screen.tx.send(ScreenControl::StopSharing).ok();
                }
                let why = describe_deny(reason);
                self.show_error(&t!("share-denied", "why" => why.as_str()));
            }
            M::SubscribeDenied { target_id, reason } => {
                // Close the viewer window WatchPeer opened optimistically.
                self.close_viewer(target_id);
                let username = self.username_of(target_id);
                let why = describe_deny(reason);
                self.push_chat_system(
                    &t!("watch-denied", "name" => username.as_str(), "why" => why.as_str()),
                );
            }
            M::ScreenShareStarted {
                client_id,
                width,
                height,
                scope: _,
            } => self.on_share_started(client_id, width.into(), height.into()),
            M::ScreenShareStopped { client_id } => self.on_share_stopped(client_id),
            // ── 1.1.2: profiles and blobs (spec §7, §7.1) ────────────
            M::UserProfile { client_id, profile } => {
                self.take_profile(client_id, profile);
            }
            M::ProfileUpdated { user_id, profile } => self.on_profile_updated(user_id, profile),
            M::Authors { authors } => self.take_authors(authors),
            // ── 1.5: timers, recordings, large files, cameras ────────
            M::ChannelClock {
                channel_id,
                running_ms,
            } => self.take_channel_clock(channel_id, running_ms),
            M::RecordingStarted {
                rec_id,
                channel_id,
                elapsed_ms,
                by_name,
                ..
            } => self.take_recording_started(rec_id, channel_id, elapsed_ms, &by_name),
            M::RecordingStopped {
                rec_id,
                channel_id,
                duration_ms,
                reason,
                by_name,
            } => {
                self.session.live.recorded.remove(&rec_id);
                self.take_recording_stopped(channel_id, duration_ms, reason, by_name);
            }
            M::RecordingDenied { channel_id, reason } => {
                self.take_recording_denied(channel_id, reason);
            }
            M::RecordingReady { item } => self.take_recording_ready(&item),
            M::Recordings { items, more } => self.take_recordings(&items, more),
            M::RecordingTranscript { rec_id, files } => {
                self.take_recording_transcript(rec_id, files);
            }
            M::CameraStarted {
                client_id,
                width,
                height,
            } => self.take_camera_started(client_id, width, height),
            M::CameraStopped { client_id } => self.take_camera_stopped(client_id),
            M::CameraDenied { target_id, reason } => {
                self.take_camera_denied(target_id, reason);
            }
            M::CameraKeyframeRequested { .. } => self.camera_keyframe_requested(),
            M::CameraHealth {
                worst_loss,
                viewers,
                ..
            } => self.camera_health(worst_loss, viewers),
            M::ProfileDenied {
                reason: client::protocol::ProfileDenyReason::RateLimited,
            } => self.profile_refused_for_now(),
            M::ProfileDenied { reason } => {
                self.show_toast(ToastKind::Warning, &t!(profile_denied_key(reason)));
            }
            M::UserRenamed { client_id, name } => self.on_user_renamed(client_id, &name),
            M::RenameDenied { reason } => {
                crate::settingsui::nickname_refused(self, &t!(rename_denied_key(reason)));
                self.show_toast(ToastKind::Warning, &t!(rename_denied_key(reason)));
            }
            M::UploadDone { upload_id, blob_id } => self.on_upload_done(upload_id, blob_id),
            M::UploadRejected { upload_id, reason } => {
                self.on_upload_rejected(upload_id, reason);
            }
            M::BlobMissing { blob_id } => self.on_blob_missing(blob_id),
            M::MessageAck { client_ref, msg_id } => self.on_message_ack(client_ref, msg_id),
            M::MessageFailed { client_ref, reason } => self.on_message_failed(client_ref, reason),
            M::Conversations { dms } => self.on_conversations(dms),
            M::ConversationPreviews { previews } => self.take_dm_previews(previews),
            // ── 1.2: blocks, reports, deleting the account ──────────
            M::Blocks { users } => self.take_blocks(users),
            M::ReportAck { result } => self.take_report_ack(result),
            M::AccountDeleted => self.take_account_deleted(),
            M::AccountDeleteRefused { reason } => {
                self.take_account_delete_refused(reason);
            }
            // The network thread's own: it uses these up, or hands them
            // on as another `NetworkMessage` or to the voice and screen
            // threads.
            M::Welcome { .. }
            | M::Refused { .. }
            | M::Removed { .. }
            | M::UserLeft { .. }
            | M::Chat(_)
            | M::ChatFrom { .. }
            | M::ChatImageChunk { .. }
            | M::FileMessage { .. }
            | M::Direct { .. }
            | M::AdminRows { .. }
            | M::UploadAccept { .. }
            | M::BlobChunk { .. }
            | M::BlobPart { .. }
            | M::KeyframeRequested { .. }
            | M::StreamHealth { .. }
            | M::VoiceReceiverReport { .. } => {}
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  CONNECTION FLOW
    // ════════════════════════════════════════════════════════════════
}

/// How long before reconnect attempt `attempt` (1, 2, …) after a loss of
/// `kind`: 2, 4, 8, 16, 30 s — a full server 5, 10, 20, 40, 60 s — each
/// moved by up to half either way. Every client used to come back at
/// exactly 2 s after a deploy, and an office behind one address filled
/// the server's waiting room at once, where a refusal was final.
fn reconnect_wait(kind: LossKind, attempt: u32) -> Duration {
    let step = attempt.saturating_sub(1).min(5);
    let secs = match kind {
        LossKind::Full => (5u64 << step).min(60),
        _ => (2u64 << step).min(30),
    };
    // A spread, not a secret: the clock's nanoseconds are as good as a
    // random number here.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let factor = 0.5 + f64::from(nanos % 1000) / 1000.0;
    Duration::from_secs(secs).mul_f64(factor)
}
