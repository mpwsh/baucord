//! Latency and stream stats, memory and resource sampling, toasts, the update flags, saving settings and geometry, shutdown.
//!
//! A child of `app`: everything private to `AppState` is in reach
//! through `super::*`, so these are the same methods, only filed.

// A child module of `app`: its parent's private items and imports are
// its own, which is the whole point of the file split.
#[allow(clippy::wildcard_imports)]
use super::*;

/// The connection's last health report.
#[derive(Debug, Clone, Copy)]
pub(super) struct LinkSample {
    pub rtt_ms: f64,
    pub loss_pct: f64,
    /// How far behind the sound plays.
    pub audio_ms: u32,
    pub kbps_up: f64,
    pub kbps_down: f64,
}

/// "38 kb/s", or "4.2 Mb/s" from a megabit on: a voice call alone is
/// 0.0 of those.
fn rate(kbps: f64) -> String {
    if kbps.round() < 1000.0 {
        format!("{kbps:.0} kb/s")
    } else {
        format!("{:.1} Mb/s", kbps / 1000.0)
    }
}

/// Whether anyone can see the main window at all: not in the tray,
/// minimized, wholly covered, nor a phone app in the background.
pub(crate) fn window_on_screen(main: &MainWindow) -> bool {
    // `State.app-shown` follows the window's events. X11 sends none for
    // a minimize, and one from before a close can arrive after it: the
    // window itself is asked too.
    let window = main.window();
    main.global::<State>().get_app_shown() && window.is_visible() && !window.is_minimized()
}

/// How long a toast stays: 5 s, and 0.4 s more for each word past the
/// eighth, so a problem and its fix can be read to the end.
fn toast_time(text: &str) -> Duration {
    let words = text.split_whitespace().count().min(60);
    Duration::from_secs(5) + Duration::from_millis(400) * words.saturating_sub(8) as u32
}

impl AppState {
    /// The connection's line under our name, and the numbers behind it
    /// while someone reads them.
    pub(super) fn update_link(&mut self, link: LinkSample) {
        use app_core::stats::{latency_grade, rtt_ms, LatencyGrade};
        let ms = rtt_ms(link.rtt_ms);
        let s = self.main.global::<State>();
        s.set_link_grade(match latency_grade(link.rtt_ms) {
            LatencyGrade::Good => Grade::Good,
            LatencyGrade::Fair => Grade::Fair,
            LatencyGrade::Bad => Grade::Bad,
        });
        // Loss shows the moment there is any: a lossy link is the first
        // cause of bad streams.
        s.set_link_line(if link.loss_pct >= 0.05 {
            t!("link-line-loss", "ms" => ms.as_str(), "loss" => format!("{:.1}", link.loss_pct))
                .into()
        } else {
            t!("link-line", "ms" => ms.as_str()).into()
        });
        s.set_link_rtt(format!("{ms} ms").into());
        s.set_link_audio(format!("{} ms", link.audio_ms).into());
        self.link = Some(link);
        if self.link_details {
            self.show_link_details();
        }
    }

    /// The panel with the numbers opened, or closed. Our own CPU and
    /// memory are measured only while it is open.
    pub(super) fn link_details_shown(&mut self, shown: bool) {
        self.link_details = shown;
        if shown {
            // CPU is measured between two looks: the first starts it.
            let _ = self.usage.percent_of_one_core();
            self.show_link_details();
        }
    }

    fn show_link_details(&mut self) {
        if let Some(link) = self.link {
            let s = self.main.global::<State>();
            s.set_link_up(rate(link.kbps_up).into());
            s.set_link_down(rate(link.kbps_down).into());
        }
        self.sample_resources();
    }

    /// No connection, so nothing to say about it.
    pub(super) fn clear_link(&mut self) {
        self.link = None;
        let s = self.main.global::<State>();
        s.set_link_line("".into());
        s.set_link_grade(Grade::Good);
        s.set_link_rtt("".into());
        s.set_link_audio("".into());
        s.set_link_up("".into());
        s.set_link_down("".into());
        s.set_link_cpu("".into());
        s.set_link_memory("".into());
    }

    /// The share is over: stop its timer and clear the stats line (it
    /// kept showing the last sample).
    pub(super) fn stop_stream_stats(&mut self) {
        self.stream_stats_timer.stop();
        self.stream_viewers_seen = 0;
        let s = self.main.global::<State>();
        s.set_stream_stats("".into());
        s.set_stream_watching("".into());
    }

    pub(super) fn update_stream_stats(&mut self) {
        if !self.screen.shared.is_sharing.load(Ordering::Relaxed) {
            // The share ended without its event reaching us.
            self.stop_stream_stats();
            return;
        }
        let sh = &self.screen.shared;
        let frame_bytes = sh.last_frame_bytes.load(Ordering::Relaxed);
        let encode_us = sh.last_encode_us.load(Ordering::Relaxed);
        let viewers = sh.stream_viewers.load(Ordering::Relaxed);
        // Someone new is watching (the count only reaches us through
        // the screen thread's health sample, once a second).
        if viewers > self.stream_viewers_seen && self.settings.sounds.viewer_joined_on() {
            self.voice
                .tx
                .send(VoiceControl::PlaySound(SoundType::ViewerJoined))
                .ok();
        }
        self.stream_viewers_seen = viewers;
        let fps_scale_pct = sh.fps_scale_pct.load(Ordering::Relaxed);
        let loss_pct = f32::from_bits(sh.stream_loss_pct.load(Ordering::Relaxed));
        let quality_str = sh
            .current_quality
            .lock()
            .ok()
            .and_then(|q| *q)
            .map_or_else(|| t!("unknown"), |q| q.to_string());
        if !self.main_on_screen() {
            return;
        }
        let line1 = t!("stream-stats-quality",
            "quality" => quality_str.as_str(), "viewers" => viewers);
        let mut line2 = t!("stream-stats-frame",
            "kb" => format!("{:.0}", frame_bytes as f32 / 1024.0),
            "ms" => format!("{:.1}", encode_us as f32 / 1000.0));
        // Below 100 the sender is shedding fps for lossy viewers: the
        // block turns warning-colored, so the sharer notices without
        // reading numbers.
        let degraded = fps_scale_pct < 100;
        if degraded {
            line2.push_str(" · ");
            line2.push_str(&t!("stream-stats-degraded",
                "fps" => fps_scale_pct,
                "loss" => format!("{loss_pct:.1}")));
        }
        let s = self.main.global::<State>();
        s.set_stream_stats(format!("{line1}\n{line2}").into());
        s.set_stream_degraded(degraded);
        // Channel view's usage isle: how many watch, without the rest.
        s.set_stream_watching(t!("stream-watching", "count" => viewers).into());
    }

    /// Whether the main screen is actually being rendered: the window is
    /// on screen, and no page is over it (main.slint's
    /// `main-on-screen`). Stats updates, resource sampling, roster
    /// rebuilds and chat GIFs wait while this is false; `came_into_view` and `Logic.main-screen-shown` catch them
    /// up.
    pub(super) fn main_on_screen(&self) -> bool {
        self.main.get_main_on_screen() && window_on_screen(&self.main)
    }

    /// The main window is back in view, whichever way it left (the tray,
    /// minimized, covered, a phone's background): what waited for that
    /// happens now.
    pub(crate) fn came_into_view(&mut self) {
        self.set_app_shown(true);
        // Settings, if that is what is back: its timer and meters, and
        // the microphone behind them.
        crate::settingsui::sync_audio_tab(self);
        self.catch_up_drawing();
    }

    /// What waits while the main screen is not drawn: the roster with the channel timers, and playing GIFs.
    pub(super) fn catch_up_drawing(&mut self) {
        self.flush_roster();
        self.resume_gifs();
    }

    /// A phone app is back on screen (`set_host_visible`): restart what
    /// the background paused. The stats lines come back with the next
    /// 2-second sample by themselves.
    pub(super) fn host_shown(&mut self) {
        self.set_app_shown(true);
        self.sync_waiting();
        // The stream left in the background: asked for again; the
        // server starts it with a keyframe.
        // The sharer's camera on the page, asked for again.
        self.sync_camera_watch();
        self.resume_camera();
        if let Some(id) = self.paused_watch.take()
            && self.viewers.contains_key(&id)
            && self.session.active_sharers.contains_key(&id)
        {
            self.screen
                .tx
                .send(ScreenControl::Watch { client_id: id })
                .ok();
            self.network
                .tx
                .send(NetworkControl::Send(ClientMessage::SubscribeScreen {
                    target_id: id,
                }))
                .ok();
        }
        self.clear_seen_notices();
        // Android: a room entered while off screen could not have its
        // microphone type (a background start); on screen it can.
        if cfg!(target_os = "android") {
            self.sync_keep_alive(true);
        }
        self.came_into_view();
    }

    /// A phone app left the screen (`set_host_visible`). The Audio
    /// tab's microphone goes with it, at once: out of a room nothing
    /// may record behind the user's back, and an open microphone would
    /// keep iOS from suspending an app that is not even connected.
    pub(super) fn host_hidden(&mut self) {
        self.set_app_shown(false);
        self.sync_waiting();
        // A phone in the background stops watching: nothing of the
        // stream comes any more, its sound included — about 3.6 GB an
        // hour came down for a page nobody saw (review 2026-10, P1-2;
        // ANDROID-SPEC.md D74). The page stays, and asks again on
        // return.
        if let Some(id) = self.page_viewer_id() {
            self.paused_watch = Some(id);
            self.screen
                .tx
                .send(ScreenControl::StopWatching { client_id: id })
                .ok();
            self.network
                .tx
                .send(NetworkControl::UnsubscribeScreen { target_id: id })
                .ok();
        }
        // And its sharer's camera.
        self.sync_camera_watch();
        // Ours: neither system lets an app use it from here.
        self.pause_camera();
        self.set_audio_tab_open(false);
        // A microphone test ends with the screen too: it went on
        // playing the room back to a phone in a pocket.
        if self.is_testing_mic {
            self.handle_test_microphone(false);
            crate::settingsui::test_ended(self);
        }
    }

    /// Whether anything of ours is on screen, for what only draws
    /// (`State.app-shown`: the chat's follow). Off in the tray,
    /// minimized, wholly covered, or a phone app in the background.
    pub(crate) fn set_app_shown(&mut self, shown: bool) {
        let s = self.main.global::<State>();
        if s.get_app_shown() == shown {
            return;
        }
        s.set_app_shown(shown);
        self.sync_device_timer();
        // The link stats feed only the screen: the network thread stops
        // handing them over (P2-48, already so on the phones). The
        // resource line rides on them.
        client::network::set_ui_visible(shown);
    }

    /// `/mem`: where the client's memory goes, from what it holds. The
    /// process figure the task monitor shows, beside every pixel
    /// buffer and row the app retains — so a "the RAM tripled" report
    /// becomes a number per bucket instead of a guess. Texture bytes
    /// are `width × height × 4` of each `slint::Image` held; the
    /// renderer's own caches (Skia's glyphs and surfaces) and the
    /// allocator's slack are the remainder.
    pub(super) fn memory_report(&mut self) -> String {
        let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
        let texture = |img: &slint::Image| {
            let size = img.size();
            size.width as usize * size.height as usize * 4
        };
        let rss = app_core::usage::memory()
            .map_or_else(|| "?".to_string(), |b| format!("{:.0} MB", mb(b as usize)));

        // Chat rows over every conversation; their pictures are in the
        // store (wire bytes, and previews of those recently on screen)
        // but for a playing GIF's frame, which its row holds.
        let parked_rows: usize = self
            .session
            .chat
            .parked
            .values()
            .map(|conv| conv.model.row_count())
            .sum();
        let rows = self.chat_model.row_count() + parked_rows;
        let frame_bytes: usize = self
            .chat_model
            .iter()
            .filter(|row| row.kind == 2)
            .map(|row| texture(&row.image))
            .sum();
        let (picture_count, compressed, preview_count, preview_bytes) = crate::pictures::stats();
        let preview_bytes = preview_bytes + frame_bytes;
        let gifs_playing = self.gifs.values().filter(|g| g.playing()).count();
        let avatars: usize = self.avatar_images.values().map(texture).sum();
        let own_avatar = self.own_avatar.as_ref().map_or(0, texture);
        let viewers = self.viewers.len();

        format!(
            "Memory — process {rss}\n\
             chat: {rows} rows ({parked_rows} parked in {} conversations), \
             {picture_count} pictures: {preview_count} decoded, {:.1} MB, \
             {:.1} MB compressed, \
             {} GIF players ({gifs_playing} playing)\n\
             avatars: {} decoded, {:.1} MB (+{:.1} MB ours)\n\
             roster: {} users, {} profiles; {viewers} stream viewers open",
            self.session.chat.parked.len(),
            mb(preview_bytes),
            mb(compressed),
            self.gifs.len(),
            self.avatar_images.len(),
            mb(avatars),
            mb(own_avatar),
            self.session.users.len(),
            self.session.profiles.len(),
        )
    }

    pub(super) fn sample_resources(&mut self) {
        // Sample only when someone can actually see the result. The
        // check comes first so a hidden/minimized app pays nothing —
        // not even the look at the process.
        if !self.main_on_screen() {
            return;
        }
        // % of one core (0 the first time, with nothing to measure
        // from); the memory as the user's own task monitor shows it.
        let cpu_one_core = self.usage.percent_of_one_core().unwrap_or(0.0);
        if let Some(mem_bytes) = app_core::usage::memory() {
            // Normalize to % of the whole machine (task-manager style).
            let cores =
                std::thread::available_parallelism().map_or(1, std::num::NonZero::get) as f32;
            let cpu_pct = cpu_one_core / cores;
            let mem_mb = mem_bytes as f64 / (1024.0 * 1024.0);
            let s = self.main.global::<State>();
            s.set_link_cpu(format!("{cpu_pct:.1} %").into());
            s.set_link_memory(format!("{mem_mb:.0} MB").into());
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  MISC
    // ════════════════════════════════════════════════════════════════

    /// Write the settings file now.
    pub(crate) fn save_settings(&self) {
        self.save_timer.stop();
        self.settings.save();
    }

    /// A setting changed: write the file once the changes pause. A
    /// slider moves many times a second, and each write is synced to the
    /// disk. What ends the app or may ([`Self::save_settings_now`]) does
    /// not wait for it.
    pub(crate) fn save_soon(&self) {
        self.save_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(500),
            || with_current(|app| app.save_settings()),
        );
    }

    /// Write geometry and settings, with the text still in a field of the
    /// Settings page: a quit, and a host going into the background, where
    /// the process may end with no further word.
    pub fn save_settings_now(&mut self) {
        crate::settingsui::take_fields(self);
        self.save_window_geometry();
        self.save_settings();
    }

    /// Leave the app as `how` says. Every quit the user starts comes here.
    pub(crate) fn leave_app(&mut self, how: Leaving) {
        self.save_settings_now();
        match how {
            Leaving::Quit => {
                let _ = slint::quit_event_loop();
            }
            Leaving::InstallUpdate(path) => {
                // Off the UI thread: it ends the process when it is done.
                let spawned = std::thread::Builder::new()
                    .name("update-install".into())
                    .spawn(move || {
                        if let Err(e) = crate::updater::extract_and_install(&path) {
                            let _ = slint::invoke_from_event_loop(move || {
                                log::error!("installing the update: {e}");
                                with_current(|app| app.show_error(&t!("update-install-failed")));
                            });
                        }
                    });
                if let Err(e) = spawned {
                    log::error!("installing the update: no thread: {e}");
                    self.show_error(&t!("update-install-failed"));
                }
            }
        }
    }

    pub fn show_error(&mut self, error: &str) {
        self.show_toast(ToastKind::Error, error);
    }

    /// An error whose fix is in Settings: a click on it opens `section`
    /// (`settingsui::TAB_*`).
    pub(crate) fn show_settings_error(&mut self, error: &str, section: i32) {
        self.show_settings_toast(ToastKind::Error, error, section);
    }

    pub(crate) fn show_settings_toast(&mut self, kind: ToastKind, text: &str, section: i32) {
        self.show_toast(kind, text);
        self.toast_section = Some(section);
    }

    /// A transient notice in the toast's register: info for what just
    /// happened, success for good news, warning for something to act
    /// on, error for what failed.
    pub fn show_toast(&mut self, kind: ToastKind, text: &str) {
        // What to act on is still there once the toast is gone, or once
        // the next one took its place.
        if self.connected && matches!(kind, ToastKind::Error | ToastKind::Warning) {
            self.push_activity(text);
        }
        self.toast_section = None;
        let s = self.main.global::<State>();
        s.set_toast_kind(kind);
        s.set_error_text(text.into());
        self.error_timer
            .start(slint::TimerMode::SingleShot, toast_time(text), move || {
                with_current(|app| {
                    app.toast_section = None;
                    app.main.global::<State>().set_error_text("".into());
                });
            });
    }

    /// Update-flow state transitions (called from `updater.rs`).
    pub fn set_update_available(&mut self, remote_version: String) {
        let s = self.main.global::<State>();
        s.set_update_heading(t!("update-available-heading").into());
        s.set_update_body(
            t!("update-version-info",
                "current" => CURRENT_VERSION,
                "latest" => remote_version.as_str())
            .into(),
        );
        s.set_phase(Phase::UpdatePrompt);
        self.update_version = Some(remote_version);
    }

    pub fn update_version(&self) -> Option<&str> {
        self.update_version.as_deref()
    }

    pub fn download_cancel_flag(&self) -> Arc<AtomicBool> {
        self.download_cancelled.clone()
    }

    pub fn set_download_done(&mut self, path: String) {
        let s = self.main.global::<State>();
        s.set_update_heading(t!("update-downloaded-heading").into());
        s.set_update_body(t!("update-ready-info").into());
        s.set_update_progress(1.0);
        s.set_update_progress_text("".into());
        s.set_phase(Phase::DownloadDone);
        self.update_zip_path = Some(path);
    }

    pub fn set_download_failed(&mut self, error: &str) {
        // The updater's own words go to the log; the page says what to do.
        log::warn!("update: {error}");
        let s = self.main.global::<State>();
        s.set_update_heading(t!("update-failed-heading").into());
        s.set_update_body(t!("update-failed-body").into());
        s.set_phase(Phase::DownloadFailed);
    }

    // Window px values fit comfortably in every one of these casts.
    pub(super) fn save_window_geometry(&mut self) {
        let size = self.main.window().size();
        let scale = self.main.window().scale_factor();
        self.settings.window.width = (size.width as f32 / scale) as i32;
        self.settings.window.height = (size.height as f32 / scale) as i32;
    }

    /// Push every localized static label into the Tr global (called at
    /// startup and on language change — this is live language
    /// switching, no rebuilds).
    pub fn push_tr(&self) {
        // Settings and the admin panel are pages of the main window:
        // its Tr is theirs. (A stream viewer window fills its own when
        // it opens.)
        fill_tr(&self.main.global::<Tr>());
        #[cfg(feature = "desktop")]
        crate::titlebar::name(&self.main.global::<ui::WindowLogic>());
    }

    pub(super) fn push_connect_fields(&self) {
        let s = self.main.global::<State>();
        s.set_nickname(self.settings.user.nickname.as_str().into());
        s.set_invite_prompt(false);
        s.set_invite_prompt_text("".into());
        s.set_invite_code("".into());
        s.set_connect_notice("".into());
        self.push_connect_servers();
    }

    /// Refresh the connect view's server dropdown (names + which entry
    /// is selected). Called whenever the Servers tab mutates the list.
    pub fn push_connect_servers(&self) {
        let s = self.main.global::<State>();
        let names: Vec<slint::SharedString> = self
            .settings
            .servers
            .iter()
            .map(|e| e.name.as_str().into())
            .collect();
        let default_pos = self
            .settings
            .servers
            .iter()
            .position(|e| e.name == self.settings.server)
            .unwrap_or(0);
        s.set_server_names(ModelRc::new(VecModel::from(names)));
        s.set_server_index(i32::try_from(default_pos).unwrap_or(0));
    }

    /// Clean shutdown: signal threads, join with timeout, save settings.
    ///
    /// Order matters:
    /// 1. Save settings (while the window still exists for geometry)
    /// 2. Stop voice engine (drops audio devices, closes threads)
    /// 3. Disconnect network (sends goodbye to server)
    /// 4. Signal all worker threads to exit
    /// 5. Join with hard timeout — never hang forever
    pub(super) fn shutdown(&mut self) {
        info!("Shutting down");

        self.save_settings_now();

        self.voice.tx.send(VoiceControl::Stop).ok();

        // No delay needed: the control channel is FIFO, so the network
        // thread flushes the disconnect packet before it ever sees the
        // Shutdown queued below — and step 5 joins the thread regardless.
        self.network.tx.send(NetworkControl::Disconnect).ok();

        self.voice.tx.send(VoiceControl::Shutdown).ok();
        self.network.tx.send(NetworkControl::Shutdown).ok();
        self.screen.tx.send(ScreenControl::Shutdown).ok();
        self.camera
            .tx
            .send(client::camera::CameraControl::Shutdown)
            .ok();

        let voice_handle = self.voice.join_handle.take();
        let network_handle = self.network.join_handle.take();
        let screen_handle = self.screen.join_handle.take();

        let (done_tx, done_rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            if let Some(h) = voice_handle {
                let _ = h.join();
            }
            if let Some(h) = network_handle {
                let _ = h.join();
            }
            if let Some(h) = screen_handle {
                let _ = h.join();
            }
            let _ = done_tx.send(());
        });

        match done_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(()) => info!("Shutdown complete"),
            Err(_) => warn!("Shutdown timed out — threads still running, exiting anyway"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_longer_toast_stays_longer() {
        let words = |n: usize| vec!["word"; n].join(" ");
        assert_eq!(toast_time("Saved"), Duration::from_secs(5));
        assert_eq!(toast_time(&words(8)), Duration::from_secs(5));
        assert_eq!(toast_time(&words(15)), Duration::from_millis(7800));
        // A server's own sentence can be any length.
        assert_eq!(toast_time(&words(5000)), toast_time(&words(60)));
    }

    #[test]
    fn a_voice_call_is_not_zero_megabits() {
        assert_eq!(rate(0.0), "0 kb/s");
        assert_eq!(rate(38.2), "38 kb/s");
        assert_eq!(rate(999.7), "1.0 Mb/s");
        assert_eq!(rate(4230.0), "4.2 Mb/s");
    }
}
