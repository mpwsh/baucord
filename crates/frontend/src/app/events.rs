//! Worker events into the UI: the drain, voice and screen events, and the big `NetworkMessage` dispatch.
//!
//! A child of `app`: everything private to `AppState` is in reach
//! through `super::*`, so these are the same methods, only filed.

// A child module of `app`: its parent's private items and imports are
// its own, which is the whole point of the file split.
#[allow(clippy::wildcard_imports)]
use super::*;

impl AppState {
    /// The stream-stopped sound for `client_id`'s share, after
    /// `SHARE_STOP_SETTLE`, if they are still in our channel then.
    fn play_share_stopped(client_id: u64) {
        /// Well past the gap between a stop and the leave the server
        /// sends with it; short enough to still read as the stream's
        /// end.
        const SHARE_STOP_SETTLE: Duration = Duration::from_millis(300);
        slint::Timer::single_shot(SHARE_STOP_SETTLE, move || {
            with_current(|app| {
                if app.in_our_channel(client_id) && app.settings.sounds.share_started_on() {
                    app.voice
                        .tx
                        .send(VoiceControl::PlaySound(SoundType::ShareStopped))
                        .ok();
                }
            });
        });
    }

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
        // a join burst on a big server left rows late (review 2026-10,
        // P2-1).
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
        st.take_camera_preview();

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
        let prepared: Vec<crate::present::PreparedFrame> = {
            let mut slots = st.present.slots.lock().unwrap();
            slots.drain().map(|(_, f)| f).collect()
        };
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
                self.show_error(&t!(key));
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
                let key = match what {
                    client::screen::ScreenFailure::Capture => "share-failed-capture",
                    client::screen::ScreenFailure::Encoder => "share-failed-encoder",
                    client::screen::ScreenFailure::Decoder => "stream-failed-decoder",
                };
                self.show_error(&t!(key));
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
            NetworkMessage::Connected {
                lobby,
                safety,
                cameras,
                history,
            } => {
                self.connected = true;
                if history {
                    self.begin_chat_settling();
                }
                self.session.stage.server_cameras = cameras;
                self.sync_camera_button();
                // Keybinds act only in a session: watched from here to
                // `teardown_connection` (review P1-3).
                if let Some(hotkeys) = &mut self.hotkeys {
                    hotkeys.set_connected(true);
                }
                self.lobby = lobby;
                self.session.safety.on = safety;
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
            NetworkMessage::Session {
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
                    .set_connect_notice(t!("connect-name-in-use").into());
            }
            NetworkMessage::InviteCreated {
                code,
                grants_role,
                expires_at,
                max_uses,
            } => {
                // A newcomer needs the server address, the port and this
                // code, as plain text; the code goes on the clipboard.
                let shown = client::invite::display_code(&code);
                crate::clipboard::set_clipboard_text(&shown);
                let role = self.role_name_of(grants_role);
                let expiry = describe_expiry(expires_at);
                let uses = match max_uses {
                    Some(n) => t!("invite-uses", "count" => n),
                    None => t!("invite-uses-unlimited"),
                };
                let s = self.main.global::<State>();
                if s.get_invite_dialog_open() {
                    // Minted from the dialog: it shows there, to copy.
                    s.set_invite_dialog_code(shown.into());
                    s.set_invite_dialog_summary(format!("{role} · {expiry} · {uses}").into());
                    s.set_invite_dialog_error("".into());
                } else {
                    self.push_command_output(&t!(
                        "chat-invite-created",
                        "code" => shown.as_str(),
                        "role" => role.as_str(),
                        "expiry" => expiry.as_str(),
                        "uses" => uses.as_str()
                    ));
                }
            }
            NetworkMessage::InviteDenied { reason } => {
                let line = t!(match reason {
                    client::InviteDenyReason::NoPermission => "chat-invite-no-permission",
                    client::InviteDenyReason::RoleNotAllowed => "chat-invite-role-not-allowed",
                });
                let s = self.main.global::<State>();
                if s.get_invite_dialog_open() {
                    s.set_invite_dialog_error(line.into());
                } else {
                    self.push_command_output(&line);
                }
            }
            NetworkMessage::History {
                conv,
                messages,
                more,
            } => {
                // A page lands in its own conversation, active or
                // parked; a DM's is always one we asked for.
                let key = match conv {
                    client::ConvRef::General => None,
                    client::ConvRef::Dm(user) => Some(user),
                };
                if let Some(user) = key
                    && let Some(meta) = self.session.chat.dm_meta.get_mut(&user)
                {
                    meta.fetched = true;
                }
                self.with_conversation(key, |app| app.take_history_page(key, &messages, more));
            }
            NetworkMessage::HistoryUnavailable { retry_secs, .. } => {
                self.session.chat.history_page_pending = None;
                self.main.global::<State>().set_history_loading(false);
                self.push_chat_system(&t!("chat-history-unavailable", "secs" => retry_secs));
            }
            NetworkMessage::MessageEdited { msg_id, text } => {
                if self.session.chat.pending_edit == Some(msg_id) {
                    self.session.chat.pending_edit = None;
                }
                // A blocked person's message: not shown, not narrated.
                if self.session.safety.hidden_messages.contains(&msg_id) {
                    return;
                }
                if let Some(own) = self.session.chat.own_texts.get_mut(&msg_id) {
                    own.clone_from(&text);
                }
                let text = app_core::emoji::for_display(&text);
                // In place when the message is on screen; a notice
                // when it scrolled out of the window (or predates it).
                let edited = self.with_conversation(None, |app| {
                    match app.history.edit_message(msg_id, &text) {
                        Some(delta) => {
                            app.sync_range(&delta);
                            true
                        }
                        None => false,
                    }
                });
                if !edited {
                    self.push_chat_system(&t!(
                        "chat-message-edited",
                        "id" => msg_id,
                        "text" => text.as_str()
                    ));
                }
            }
            NetworkMessage::MessageDeleted { msg_id } => {
                if self.session.chat.pending_delete == Some(msg_id) {
                    self.session.chat.pending_delete = None;
                }
                if self.session.safety.hidden_messages.remove(&msg_id) {
                    return;
                }
                self.session.chat.own_texts.remove(&msg_id);
                if self
                    .session
                    .chat
                    .editing
                    .as_ref()
                    .is_some_and(|e| e.msg_id == msg_id)
                {
                    self.edit_cancel();
                }
                // Off screen (scrolled out, or never shown): nothing to
                // say — an account's deletion takes up to 200 at once.
                self.with_conversation(None, |app| {
                    if let Some(delta) = app.history.delete_message(msg_id) {
                        app.sync_range(&delta);
                    }
                });
            }
            NetworkMessage::ChatRateLimited { retry_ms } => {
                let secs = retry_ms.div_ceil(1000);
                self.show_toast(ToastKind::Warning, &t!("chat-rate-limited", "secs" => secs));
            }
            NetworkMessage::ProgressUpdate { xp, level } => {
                if let Some(user) = self
                    .session
                    .our_client_id
                    .and_then(|id| self.session.users.get_mut(&id))
                {
                    user.xp = Some(xp);
                    user.level = level;
                }
                self.update_user_list();
                let line = t!("chat-level-up", "level" => level, "xp" => xp);
                self.push_activity(&line);
                self.show_toast(ToastKind::Success, &line);
            }
            NetworkMessage::UserProgress {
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
            NetworkMessage::RoleList { roles } => {
                self.session.roles = roles.into_iter().map(|r| (r.id, r)).collect();
                // Custom names on the cards, and in the roster's menu.
                self.update_user_list();
            }
            // The log lives in the admin panel's Audit tab (1.5).
            NetworkMessage::AuditLine { entry } => crate::adminui::audit_line(self, &entry),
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
                    // its page, and it used to be fetched twice (review
                    // 2026-10, P2-5).
                    client::ConvRef::Dm(_) => {
                        self.take_direct(from, &username, id, ts, Incoming::File(file));
                    }
                }
            }
            NetworkMessage::HistoryAttachments { conv, items } => {
                let key = match conv {
                    client::ConvRef::General => None,
                    client::ConvRef::Dm(user) => Some(user),
                };
                let files: Vec<(u64, app_core::chat::FileMeta)> = items
                    .into_iter()
                    .map(|(msg_id, a)| {
                        let file = app_core::chat::FileMeta {
                            blob: a.blob_id,
                            name: a.name,
                            mime: a.mime,
                            size: a.size,
                        };
                        (msg_id, file)
                    })
                    .collect();
                for (msg_id, file) in &files {
                    self.want_picture(file, key, *msg_id);
                }
                self.with_conversation(key, |app| {
                    for (msg_id, file) in files {
                        if let Some(i) = app.history.attach_file(msg_id, file) {
                            let row = app.chat_row_at(i);
                            app.chat_model.set_row_data(i, row);
                        }
                    }
                    // Cards are taller than the empty rows they replace.
                    app.main.invoke_chat_follow_appended();
                });
                if key.is_none() {
                    self.nudge_chat_settling();
                }
            }
            NetworkMessage::ChannelDetails {
                channel_id,
                stable_id,
                owner,
                min_role,
                permanent,
                afk_after_min,
                is_afk,
            } => {
                self.session.channel_details.insert(
                    channel_id,
                    ChannelFacts {
                        stable_id,
                        owner,
                        min_role,
                        permanent,
                        afk_after_min,
                        is_afk,
                    },
                );
                // One per channel after every list: cheap to re-derive
                // the sidebar each time, and the gates are right the
                // moment the last one lands.
                self.rebuild_channels();
                self.update_user_list();
            }
            NetworkMessage::ChannelDenied { reason } => {
                let what = t!(channel_denied_key(reason));
                if let Some(dialog) = self.session.chat.channel_dialog.as_mut()
                    && dialog.pending
                {
                    dialog.pending = false;
                    self.main
                        .global::<State>()
                        .set_channel_dialog_error(what.into());
                } else {
                    self.show_error(&what);
                    self.push_chat_system(&what);
                }
            }
            NetworkMessage::MovedIdle { after_min } => {
                let line = t!("chat-moved-idle", "min" => after_min);
                self.push_activity(&line);
                self.show_toast(ToastKind::Info, &line);
            }
            NetworkMessage::UserDetails {
                client_id,
                user_id,
                roles,
                level,
            } => {
                let before = self
                    .session
                    .details
                    .insert(client_id, (user_id, roles.clone()));
                self.session.account_sessions.insert(user_id, client_id);
                if let Some(user) = self.session.users.get_mut(&client_id) {
                    user.role = role_of(&roles);
                    user.level = level;
                }
                self.apply_saved_peer_audio(client_id, &user_id);
                if self.session.chat.dm_meta.contains_key(&user_id) {
                    self.rebuild_dms_model();
                }
                if Some(client_id) == self.session.our_client_id {
                    // Our own rank decides which gated channels we see
                    // and which roles the menu may hand out.
                    self.rebuild_channels();
                    self.push_permissions();
                }
                self.update_user_list();
                if Some(client_id) == self.session.our_client_id
                    && let Some((_, old)) = before
                    && old != roles
                {
                    let names: Vec<String> = roles.iter().map(|r| self.role_name_of(*r)).collect();
                    let now = if names.is_empty() {
                        t!("roles-none")
                    } else {
                        names.join(", ")
                    };
                    let what = t!("chat-your-roles-changed", "roles" => now.as_str());
                    self.push_activity(&what);
                    self.show_toast(ToastKind::Info, &what);
                }
            }
            NetworkMessage::Restricted {
                kind,
                until,
                reason,
            } => {
                let until_ms = until;
                // "… for 2 h: spam" / "… indefinitely: spam" / a role gap
                // has neither: "… — not allowed by your role".
                let by_role = reason.is_empty() && until.is_none();
                let until = if by_role {
                    String::new()
                } else {
                    format!(" {}", describe_until(until))
                };
                let reason = if by_role {
                    format!(" — {}", t!("restricted-by-role"))
                } else if reason.is_empty() {
                    String::new()
                } else {
                    format!(": {reason}")
                };
                let what = t!(
                    restricted_key(kind),
                    "until" => until.as_str(),
                    "reason" => reason.as_str()
                );
                self.push_chat_system(&what);
                self.show_toast(ToastKind::Warning, &what);
                match kind {
                    // A server mute: stop sending (spec §4.2), and keep
                    // the button locked until it lifts.
                    client::RestrictionKind::Voice => {
                        if self.session.server_muted.is_none() {
                            self.session.server_muted = Some(self.session.is_muted);
                        }
                        if !self.session.is_muted {
                            self.set_muted(true);
                        }
                    }
                    client::RestrictionKind::GeneralText => {
                        self.session.text_muted = Some(TextMute { until: until_ms });
                    }
                    _ => {}
                }
            }
            NetworkMessage::RestrictionLifted { kind } => {
                self.push_chat_system(&t!(lifted_key(kind)));
                match kind {
                    client::RestrictionKind::Voice => {
                        if let Some(was_muted) = self.session.server_muted.take()
                            && !was_muted
                        {
                            self.set_muted(false);
                        }
                    }
                    client::RestrictionKind::GeneralText => self.session.text_muted = None,
                    _ => {}
                }
            }
            NetworkMessage::AdminResult { request_id, result } => {
                self.handle_admin_result(request_id, result);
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
                    LossKind::Full => "error-lost-full",
                });
                // Where to go back to, if the reconnect is automatic.
                // Only a live session knows: a retry that failed in turn
                // is not in any room, and used to overwrite the room
                // saved when the session was lost (review P2-14).
                if self.connected {
                    self.rejoin_channel = if self.lobby && !self.in_lobby() {
                        self.our_channel().map(|c| self.channel_name(c))
                    } else {
                        None
                    };
                }
                // In a room the host was holding the device awake.
                let was_in_room = self.kept_alive == Some(true);
                // A retry that failed never had a session: the last
                // teardown already cleared everything this one would
                // (P3-27).
                if self.connected || self.session.our_client_id.is_some() {
                    self.teardown_connection();
                }
                // Retrying: the host keeps the process alive meanwhile
                // (on a phone in the background, the retry could not run
                // otherwise).
                self.reconnect_hold = self.reconnect_attempts < MAX_AUTO_RECONNECTS;
                if self.reconnect_hold && was_in_room {
                    // Said again, as it was: Android's wake lock for a
                    // room runs out by itself (review P2-28) and the
                    // audio streams that kept the device awake after
                    // that are closed now, so the retries get a new one.
                    crate::host::keep_alive(Some(&self.server_name), true);
                }
                self.show_connect_phase();
                if self.reconnect_attempts >= MAX_AUTO_RECONNECTS {
                    // On the card until the next try: no retry follows,
                    // so the 5 s toast left nothing to explain why
                    // (P2-42).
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
                // take longer than 5 s to compare (P2-42).
                self.main.global::<State>().set_connect_notice(text.into());
            }
            NetworkMessage::Disconnected { kind, detail } => {
                log::info!("disconnected ({kind:?}): {detail}");
                let what = match &kind {
                    // Said nowhere: the user knows.
                    DisconnectKind::UserRequested => String::new(),
                    DisconnectKind::Refused(client::RefusedReason::ServerFull) => {
                        t!("error-refused-full")
                    }
                    DisconnectKind::Refused(client::RefusedReason::RateLimited) => {
                        t!("error-refused-rate-limited")
                    }
                    DisconnectKind::Refused(client::RefusedReason::Banned { until, reason }) => {
                        // "…from this server{ $until }{ $reason }": the
                        // separators are ours, as for a restriction.
                        let until = format!(" {}", describe_until(*until));
                        let reason = if reason.is_empty() {
                            format!(": {}", t!("reason-none"))
                        } else {
                            format!(": {reason}")
                        };
                        t!(
                            "error-banned",
                            "reason" => reason.as_str(),
                            "until" => until.as_str()
                        )
                    }
                    DisconnectKind::Refused(_) | DisconnectKind::Outdated => {
                        t!("error-outdated")
                    }
                    DisconnectKind::Removed { kind, reason, by } => {
                        let reason = if reason.is_empty() {
                            t!("reason-none")
                        } else {
                            reason.clone()
                        };
                        let key = match kind {
                            client::RemovedKind::Disconnected => "removed-disconnected",
                            client::RemovedKind::Kicked => "removed-kicked",
                            client::RemovedKind::Banned { .. } => "removed-banned",
                            client::RemovedKind::Replaced => "removed-replaced",
                        };
                        // "Banned by { $by }{ $until }{ $reason }" carries
                        // no separators; the other kinds say ": " in the
                        // catalog.
                        let (until, reason) = match kind {
                            client::RemovedKind::Banned { until } => (
                                format!(" {}", describe_until(*until)),
                                format!(": {reason}"),
                            ),
                            _ => (String::new(), reason),
                        };
                        t!(
                            key,
                            "by" => by.as_str(),
                            "reason" => reason.as_str(),
                            "until" => until.as_str()
                        )
                    }
                    DisconnectKind::LocalError => {
                        t!("error-local", "detail" => detail.as_str())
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
                    // Android's "Connected" notification stayed up
                    // (review P2-14).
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
            NetworkMessage::InitClient {
                users,
                client_id,
                server_name,
                greeting,
                channels,
                memberships,
            } => {
                self.handle_init_client(
                    client_id,
                    &users,
                    &server_name,
                    &greeting,
                    &channels,
                    &memberships,
                );
                self.open_pending_notice();
            }
            NetworkMessage::UserJoined {
                client_id,
                username,
                channel_id,
            } => self.handle_user_joined(client_id, username, channel_id),
            NetworkMessage::UserMovedChannel {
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
            NetworkMessage::ChannelJoinDenied { channel_id, reason } => {
                self.handle_channel_join_denied(channel_id, reason);
            }
            NetworkMessage::ChannelListUpdated {
                channels,
                memberships,
            } => {
                // A channel's menu holds its wire id, which a reload on
                // the server can give to another channel: close it
                // rather than act on the wrong one (review 2026-10,
                // P1-8).
                if matches!(self.menu_target, Some(MenuTarget::Channel(_))) {
                    self.close_menu();
                }
                // Ids renumbered: the server sends the timers and the
                // recordings again, by their new ids (1.5).
                self.session.live.clocks.clear();
                self.session.live.recording.clear();
                self.handle_channels_updated(&channels, &memberships);
                crate::adminui::channels_changed(self);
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
                // image's (review P1-17). One that has no card (the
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
            // Speaking and audio state touch one row, never the whole
            // roster (review P1-9).
            NetworkMessage::UserSpeaking {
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
            NetworkMessage::UserAudioState {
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
                    self.update_latency(rtt_ms, loss_pct, Some(audio_ms), kbps_up, kbps_down);
                    // The resource line beside them, on the same 2 s:
                    // it kept a timer of its own (P2-60).
                    self.sample_resources();
                }
            }
            NetworkMessage::ShareDenied { reason } => {
                // The screen thread starts capturing optimistically
                // before the server answers — stop it so local state
                // matches the server's.
                if self.screen.shared.is_sharing.load(Ordering::Relaxed) {
                    self.screen.tx.send(ScreenControl::StopSharing).ok();
                }
                let why = describe_deny(reason);
                self.show_error(&t!("share-denied", "why" => why.as_str()));
            }
            NetworkMessage::SubscribeDenied { target_id, reason } => {
                // Close the viewer window WatchPeer opened optimistically.
                self.close_viewer(target_id);
                let username = self.username_of(target_id);
                let why = describe_deny(reason);
                self.push_chat_system(
                    &t!("watch-denied", "name" => username.as_str(), "why" => why.as_str()),
                );
            }
            NetworkMessage::ScreenShareStarted {
                client_id,
                width,
                height,
                scope: _,
            } => {
                self.session
                    .active_sharers
                    .insert(client_id, (width, height));
                self.update_user_list();
                // The screen thread hears it from here, reliably
                // (review 2026-10, P2-13).
                self.screen
                    .tx
                    .send(ScreenControl::PeerStartedSharing { client_id })
                    .ok();
                let username = self.username_of(client_id);
                info!("{username} started sharing ({width}x{height})");
                if !self.client_blocked(client_id) {
                    self.push_activity(&t!("chat-peer-sharing", "name" => username.as_str()));
                }
                // A stream going up in our channel — ours included: the
                // sharer hears that they are live, the same as the room.
                if self.in_our_channel(client_id) && self.settings.sounds.share_started_on() {
                    self.voice
                        .tx
                        .send(VoiceControl::PlaySound(SoundType::ShareStarted))
                        .ok();
                }
            }
            NetworkMessage::ScreenShareStopped { client_id } => {
                // Ours, ended by the server (a share restriction): the
                // capture stops too, or it went on for nobody.
                if Some(client_id) == self.session.our_client_id
                    && self.screen.shared.is_sharing.load(Ordering::Relaxed)
                {
                    self.screen.tx.send(ScreenControl::StopSharing).ok();
                }
                self.session.active_sharers.remove(&client_id);
                self.update_user_list();
                // Its decoder, buffer and sound go on the screen thread;
                // the viewer closes here.
                self.screen
                    .tx
                    .send(ScreenControl::PeerStoppedSharing { client_id })
                    .ok();
                let username = self.username_of(client_id);
                info!("{username} stopped sharing");
                if !self.client_blocked(client_id) {
                    self.push_activity(
                        &t!("chat-peer-stopped-sharing", "name" => username.as_str()),
                    );
                }
                self.close_viewer(client_id);
                // And coming down, ours included, under the same switch.
                // A beat later and only if the sharer is still with us: a
                // sharer who quits or leaves for the lobby sends the stop
                // and the leave together, the leave chime says it, and a
                // sound started under it would be cut off at once (one
                // plays at a time).
                if self.in_our_channel(client_id) && self.settings.sounds.share_started_on() {
                    Self::play_share_stopped(client_id);
                }
            }
            // ── 1.1.2: profiles and blobs (spec §7, §7.1) ────────────
            NetworkMessage::UserProfile { client_id, profile } => {
                self.take_profile(client_id, profile);
            }
            NetworkMessage::ProfileUpdated { user_id, profile } => {
                if let Some(client_id) = self.session_of(&user_id) {
                    self.take_profile(client_id, profile);
                } else if let Some(name) = self
                    .session
                    .author_looks
                    .get(&user_id)
                    .map(|l| l.name.clone())
                {
                    // Someone not in the roster whose rows are on screen.
                    self.take_author_look(user_id, name, profile);
                }
            }
            NetworkMessage::Authors { authors } => self.take_authors(authors),
            // ── 1.5: timers, recordings, large files, cameras ────────
            NetworkMessage::ChannelClock {
                channel_id,
                running_ms,
            } => self.take_channel_clock(channel_id, running_ms),
            NetworkMessage::RecordingStarted {
                channel_id,
                elapsed_ms,
                by_name,
                ..
            } => self.take_recording_started(channel_id, elapsed_ms, &by_name),
            NetworkMessage::RecordingStopped {
                channel_id,
                duration_ms,
                reason,
                by_name,
                ..
            } => self.take_recording_stopped(channel_id, duration_ms, reason, by_name),
            NetworkMessage::RecordingDenied { reason, .. } => self.take_recording_denied(reason),
            NetworkMessage::RecordingReady { item } => self.take_recording_ready(&item),
            NetworkMessage::Recordings { items, more } => self.take_recordings(&items, more),
            NetworkMessage::RecordingTranscript { rec_id, files } => {
                self.take_recording_transcript(rec_id, files);
            }
            NetworkMessage::DownloadProgress { blob_id, pct } => {
                self.download_progress(blob_id, pct);
            }
            NetworkMessage::DownloadDone { blob_id, path } => self.download_done(blob_id, path),
            NetworkMessage::DownloadFailed { blob_id } => self.download_failed(blob_id),
            NetworkMessage::CameraStarted {
                client_id,
                width,
                height,
            } => self.take_camera_started(client_id, width, height),
            NetworkMessage::CameraStopped { client_id } => self.take_camera_stopped(client_id),
            NetworkMessage::CameraDenied { target_id, reason } => {
                self.take_camera_denied(target_id, reason);
            }
            NetworkMessage::CameraKeyframeRequested => self.camera_keyframe_requested(),
            NetworkMessage::CameraHealth {
                worst_loss,
                viewers,
            } => self.camera_health(worst_loss, viewers),
            NetworkMessage::ProfileDenied { reason } => {
                self.show_toast(ToastKind::Warning, &t!(profile_denied_key(reason)));
            }
            NetworkMessage::UserRenamed { client_id, name } => {
                let old = self.username_of(client_id);
                if let Some(user) = self.session.users.get_mut(&client_id) {
                    user.username.clone_from(&name);
                }
                // The Messages list and an open DM header follow a
                // partner's rename.
                let renamed_partner = self
                    .session
                    .details
                    .get(&client_id)
                    .map(|(u, _)| *u)
                    .filter(|u| self.session.chat.dm_meta.contains_key(u));
                if let Some(user_id) = renamed_partner {
                    if let Some(meta) = self.session.chat.dm_meta.get_mut(&user_id) {
                        meta.name.clone_from(&name);
                    }
                    self.rebuild_dms_model();
                    if self.session.chat.active_dm == Some(user_id) {
                        self.main
                            .global::<State>()
                            .set_conv_name(name.as_str().into());
                    }
                }
                // Every row they authored, in every conversation, takes
                // the new name (their look follows: profiles are keyed
                // by session, and the roster row now carries the name).
                self.rename_author(&old, &name);
                self.push_activity(&t!(
                    "chat-user-renamed",
                    "old" => old.as_str(),
                    "new" => name.as_str()
                ));
                self.update_user_list();
            }
            NetworkMessage::RenameDenied { reason } => {
                self.show_toast(ToastKind::Warning, &t!(rename_denied_key(reason)));
            }
            NetworkMessage::UploadDone { upload_id, blob_id } => {
                if let Some(upload) = self.session.transfers.pending_uploads.remove(&upload_id) {
                    self.file_uploaded(upload_id, upload, blob_id);
                } else if upload_id == AVATAR_UPLOAD_ID {
                    // The picture is on the server: now the profile
                    // can point at it.
                    self.session.own_avatar_blob = Some(blob_id);
                    self.avatar_images
                        .entry(blob_id)
                        .or_insert_with(|| self.own_avatar.clone().unwrap_or_default());
                    self.send_own_profile();
                }
            }
            NetworkMessage::UploadRejected { upload_id, reason } => {
                if let Some(upload) = self.session.transfers.pending_uploads.remove(&upload_id) {
                    self.session
                        .transfers
                        .pending_picture_uploads
                        .remove(&upload_id);
                    self.session
                        .transfers
                        .shown
                        .remove(&(upload.conv, upload.placeholder));
                    self.with_conversation(upload.conv, |app| {
                        if let Some(delta) = app.history.discard_message(upload.placeholder) {
                            app.sync_range(&delta);
                        }
                    });
                    let why = describe_upload_deny(reason, false);
                    let line = t!(
                        "file-upload-failed",
                        "name" => upload.name.as_str(),
                        "why" => why.as_str()
                    );
                    self.show_toast(ToastKind::Warning, &line);
                } else if upload_id == AVATAR_UPLOAD_ID {
                    let why = describe_upload_deny(reason, true);
                    self.show_toast(
                        ToastKind::Warning,
                        &t!("profile-avatar-refused", "why" => why.as_str()),
                    );
                    // The rest of the look still goes out.
                    self.session.own_avatar_blob = None;
                    self.send_own_profile();
                }
            }
            NetworkMessage::BlobProgress { blob_id, pct } => {
                if let Some(d) = self.session.transfers.pending_downloads.get(&blob_id) {
                    let (conv, msg_id) = (d.conv, d.msg_id);
                    self.set_transfer(conv, msg_id, Some((2, i32::from(pct))));
                }
            }
            NetworkMessage::BlobFailed { blob_id } => {
                // Asked again the next time it is wanted: a failure
                // used to keep it pending, never fetched again this
                // session (review 2026-10, P2-5).
                self.session.transfers.pending_pictures.remove(&blob_id);
                self.session.avatar_fetches.remove(&blob_id);
                if let Some(PendingDownload { name, conv, msg_id }) =
                    self.session.transfers.pending_downloads.remove(&blob_id)
                {
                    self.set_transfer(conv, msg_id, None);
                    self.show_toast(
                        ToastKind::Warning,
                        &t!("file-download-broken", "name" => name.as_str()),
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
                // the avatar cache for good (review 2026-10, P0-1).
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
            NetworkMessage::BlobMissing { blob_id } => {
                self.session.transfers.pending_pictures.remove(&blob_id);
                if let Some(PendingDownload { name, conv, msg_id }) =
                    self.session.transfers.pending_downloads.remove(&blob_id)
                {
                    self.set_transfer(conv, msg_id, None);
                    self.show_toast(
                        ToastKind::Warning,
                        &t!("file-download-failed", "name" => name.as_str()),
                    );
                } else {
                    self.session.avatar_fetches.remove(&blob_id);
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
            NetworkMessage::MessageAck { client_ref, msg_id } => {
                if let Some((key, placeholder)) = self
                    .session
                    .chat
                    .pending_dm_sends
                    .remove(&client_ref)
                    .or_else(|| self.session.transfers.pending_files.remove(&client_ref))
                {
                    self.session.transfers.shown.remove(&(key, placeholder));
                    let picture = self.session.transfers.picture_acks.remove(&client_ref);
                    self.with_conversation(key, |app| {
                        // Confirm first: the rebuild that follows keeps a
                        // picture only when the row's id stays the same,
                        // so the picture goes in under the final id.
                        if let Some(delta) = app.history.confirm_message(placeholder, msg_id) {
                            app.sync_range(&delta);
                        }
                        app.session.oldest_history_id.get_or_insert(msg_id);
                        if let Some(png) = picture {
                            media::picture_from_file(app, msg_id, png.into());
                        }
                    });
                    if let Some(user) = key
                        && let Some(meta) = self.session.chat.dm_meta.get_mut(&user)
                    {
                        meta.last_msg_id = meta.last_msg_id.max(msg_id);
                    }
                }
            }
            NetworkMessage::MessageFailed { client_ref, reason } => {
                if let Some((key, placeholder)) = self
                    .session
                    .chat
                    .pending_dm_sends
                    .remove(&client_ref)
                    .or_else(|| self.session.transfers.pending_files.remove(&client_ref))
                {
                    self.with_conversation(key, |app| {
                        if let Some(delta) = app.history.discard_message(placeholder) {
                            app.sync_range(&delta);
                        }
                    });
                }
                self.show_toast(ToastKind::Warning, &t!(dm_failed_key(reason)));
            }
            NetworkMessage::Conversations { dms } => {
                // The list from the store: names, unread counts, the
                // newest id per partner. Histories load when opened.
                self.session.chat.dm_order.clear();
                for dm in dms {
                    // Closed by its ✕ and nothing new since: stays out.
                    if dm.unread == 0 && self.dm_hidden(&dm.user_id) {
                        continue;
                    }
                    // Someone we blocked: out of the list until unblocked
                    // (`Blocks` came before this, on join).
                    let blocked = self.is_blocked(&dm.user_id);
                    if dm.unread > 0 {
                        self.set_dm_hidden(dm.user_id, false);
                    }
                    let meta = self
                        .session
                        .chat
                        .dm_meta
                        .entry(dm.user_id)
                        .or_insert_with(|| DmMeta {
                            name: dm.name.clone(),
                            unread: 0,
                            last_ts: 0,
                            last_msg_id: 0,
                            fetched: false,
                            ..Default::default()
                        });
                    meta.name = dm.name;
                    meta.unread = if blocked { 0 } else { dm.unread };
                    meta.last_ts = dm.last_ts;
                    meta.last_msg_id = dm.last_msg_id;
                    if !blocked {
                        self.session.chat.dm_order.push(dm.user_id);
                    }
                }
                // The Server conversation is ours, not the store's: it
                // keeps its place at the top.
                if self.session.chat.dm_meta.contains_key(&SERVER_CONV_KEY) {
                    self.session.chat.dm_order.insert(0, SERVER_CONV_KEY);
                }
                self.rebuild_dms_model();
            }
            NetworkMessage::ConversationPreviews { previews } => self.take_dm_previews(previews),
            // ── 1.2: blocks, reports, deleting the account ──────────
            NetworkMessage::Blocks { users } => self.take_blocks(users),
            NetworkMessage::ReportAck { result } => self.take_report_ack(result),
            NetworkMessage::AccountDeleted => self.take_account_deleted(),
            NetworkMessage::AccountDeleteRefused { reason } => {
                self.take_account_delete_refused(reason);
            }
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
/// the server's waiting room at once, where a refusal was final (review
/// 2026-10, P2-16).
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
