// viewers.rs — per-peer stream viewers (a window each on the desktop,
// one page inside the main window on single-window hosts), plus the
// in-window image viewer overlay (chat image tapped → darkened scrim,
// ◀ ▶ stepping, save).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use app_core::fps::FpsCounter;
use app_core::stats::FrameRing;
use i18n::t;
use slint::{ComponentHandle, Model};
use ui::{MainWindow, State, StreamViewerWindow};

use crate::app::{self, AppState};
use crate::look::Look;

// ── Stream viewer ───────────────────────────────────────────────────────

/// Where a viewer draws (ANDROID-SPEC.md D23). The desktop gives every
/// watched peer a `StreamViewerWindow`; Android has one window per
/// process, so the same `StreamViewerPanel` sits in `MainWindow` as a
/// page bound to `State.watch-*`, and one stream shows at a time.
enum Surface {
    Window(StreamViewerWindow),
    Page(MainWindow),
}

pub struct Viewer {
    surface: Surface,
    fps: FpsCounter,
    ring: FrameRing,
    total_bytes: u64,
    /// Whether the window can be seen, as last told to the screen thread
    /// (the page has the host's visibility instead).
    sight: Rc<Sight>,
    /// The sharer's camera box is wanted: hidden, their camera is not
    /// subscribed for this viewer.
    pub camera_shown: bool,
}

/// Whether anyone can see a viewer's window, shared with its reveal
/// hook: minimized, or wholly covered where the system says so. An
/// unseen viewer's frames are not decoded at all; seen again, the stream
/// asks for a keyframe.
struct Sight {
    client_id: u64,
    known: Cell<Known>,
}

/// What the network and screen threads were last told of a viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Known {
    Seen,
    Unseen,
    /// The viewer is gone. A hidden window still says that nobody sees
    /// it, and the next viewer of the same stream is not that window.
    Closed,
}

impl Known {
    /// The window says it is `unseen`: what that makes this, if there
    /// is anything to tell.
    fn hears(self, unseen: bool) -> Option<Self> {
        let next = if unseen { Self::Unseen } else { Self::Seen };
        (self != Self::Closed && self != next).then_some(next)
    }
}

/// A sharer's camera stream: their id with the camera bit.
fn camera_of(client_id: u64) -> u64 {
    client_id | client::protocol::recording::CAMERA_TRACK_BIT
}

/// A second look after a reveal: an X11 window manager may report the
/// restore a little after the focus or redraw that announces it.
const RECHECK_AFTER: Duration = Duration::from_millis(250);

impl Sight {
    fn update(&self, unseen: bool) {
        if let Some(next) = self.known.get().hears(unseen) {
            self.known.set(next);
            log::debug!("viewer of {}: {next:?}", self.client_id);
            crate::present::set_stream_visible(Some(self.client_id), !unseen);
            // The sharer's camera shows in this window too (1.5.2).
            crate::present::set_stream_visible(Some(camera_of(self.client_id)), !unseen);
        }
    }

    /// Look again once the window may have been restored: after the
    /// event that revealed it has been applied, and a little later.
    fn recheck(self: &Rc<Self>, win: &slint::Weak<StreamViewerWindow>) {
        if self.known.get() != Known::Unseen {
            return;
        }
        for delay in [Duration::ZERO, RECHECK_AFTER] {
            let this = Rc::clone(self);
            let win = win.clone();
            slint::Timer::single_shot(delay, move || {
                if let Some(w) = win.upgrade() {
                    this.update(window_minimized(w.window()));
                }
            });
        }
    }
}

/// Whether a window is minimized, asked of the OS window itself when
/// there is one: Slint's own flag follows only resize and occlusion
/// events, and an X11 restore need not send either.
#[cfg(feature = "desktop")]
fn window_minimized(win: &slint::Window) -> bool {
    use slint::winit_030::winit::window::Window;
    use slint::winit_030::WinitWindowAccessor;
    win.with_winit_window(Window::is_minimized)
        .flatten()
        .unwrap_or_else(|| win.is_minimized())
}

#[cfg(not(feature = "desktop"))]
fn window_minimized(win: &slint::Window) -> bool {
    win.is_minimized()
}

impl Viewer {
    /// Open a viewer for `client_id`, sized to the sharer's announced
    /// dimensions (the window; the page fills `main`).
    // Pixel dimensions (≤ 8K) fit losslessly in f32.
    pub fn open(
        client_id: u64,
        peer_name: &str,
        width: u32,
        height: u32,
        look: Look,
        main: &MainWindow,
    ) -> Result<Self, slint::PlatformError> {
        let sight = Rc::new(Sight {
            client_id,
            known: Cell::new(Known::Seen),
        });
        // A new viewer starts seen, whatever was last said of an old one.
        client::network::set_stream_hidden(client_id, false);
        let surface = if app::SINGLE_WINDOW_HOST {
            let s = main.global::<State>();
            s.set_watch_peer_name(peer_name.into());
            s.set_watch_stats("--".into());
            s.set_watch_frame(slint::Image::default());
            s.set_watch_camera_on(false);
            s.set_watch_camera_frame(slint::Image::default());
            s.set_watch_muted(false);
            s.set_watch_volume(1.0);
            s.set_watch_open(true);
            // A phone watching a stream keeps its screen on (IOS-SPEC.md
            // D45); `close` lets it sleep again.
            crate::host::keep_screen_on(true);
            Surface::Page(main.clone_strong())
        } else {
            let win = StreamViewerWindow::new()?;
            app::fill_tr(&win.global::<ui::Tr>());
            look.push(&win.global::<ui::Theme>());
            #[cfg(feature = "desktop")]
            crate::titlebar::wire(&win);
            win.set_peer_name(peer_name.into());
            win.set_window_title(t!("viewer-title", "name" => peer_name).into());
            win.window().set_size(slint::LogicalSize::new(
                width.clamp(320, 1920) as f32,
                (height.clamp(180, 1080) + 44) as f32, // + the title strip
            ));

            // Controls → app actions. (The page's go through
            // Logic.watch-*, wired once in `wire_page`.)
            let id = client_id;
            win.on_volume_changed(move |v| {
                app::with_current(move |app| app.set_stream_volume(id, v));
            });
            win.on_mute_toggled(move |muted| {
                app::with_current(move |app| app.set_stream_muted(id, muted));
            });
            win.on_stop_watching(move || {
                app::with_current(move |app| app.handle_unwatch_peer(id));
            });
            win.on_camera_shown_changed(move |shown| {
                app::with_current(move |app| app.viewer_camera_shown(id, shown));
            });
            // Your own mic and headphones, from the stream (IOS-SPEC.md
            // D43): the main window's toggles; the new state comes
            // back through `set_self_audio`.
            win.on_self_mute_toggled(|| app::with_current(AppState::handle_toggle_mute));
            win.on_self_deafen_toggled(|| app::with_current(AppState::handle_toggle_deafen));
            win.window().on_close_requested(move || {
                // Unwatch tears the viewer down (including hiding this
                // window); returning HideWindow avoids a flash.
                app::with_current(move |app| app.handle_unwatch_peer(id));
                slint::CloseRequestResponse::HideWindow
            });

            win.set_stats("--".into());
            let weak = win.as_weak();
            let armed = std::rc::Rc::new(std::cell::Cell::new(false));
            let seen = Rc::clone(&sight);
            let covered = Rc::clone(&sight);
            crate::app::repaint_on_reveal(
                win.window(),
                false,
                armed,
                move || {
                    if let Some(w) = weak.upgrade() {
                        w.set_repaint_flip(!w.get_repaint_flip());
                        #[cfg(feature = "desktop")]
                        crate::titlebar::follow(&w);
                    }
                    // Revealed (focused, resized, uncovered): restored, if
                    // it was minimized. The hook runs before the event is
                    // applied, so the look comes after.
                    seen.recheck(&weak);
                },
                // Wholly covered (where the system says so: macOS,
                // X11/Wayland compositors) is as unseen as minimized:
                // nothing decoded or presented until it shows.
                move |hidden| covered.update(hidden),
            );
            win.show()?;
            Surface::Window(win)
        };

        Ok(Self {
            surface,
            fps: FpsCounter::new(),
            ring: FrameRing::default(),
            total_bytes: 0,
            sight,
            camera_shown: true,
        })
    }

    /// Bring an already-open viewer forward (the window) / back on
    /// screen (the page, if something hid it).
    pub fn raise(&self) {
        match &self.surface {
            Surface::Window(win) => {
                let _ = win.show();
                // `show()` does nothing for a window that is behind
                // others or minimized.
                app::raise_window(win.window());
                // On its way to being seen: the picture starts over now,
                // and if it stays covered the system says so.
                self.sight.update(false);
            }
            Surface::Page(main) => main.global::<State>().set_watch_open(true),
        }
    }

    /// The look, pushed to a viewer window; the page has the main
    /// window's.
    pub fn apply_look(&self, look: Look) {
        if let Surface::Window(win) = &self.surface {
            look.push(&win.global::<ui::Theme>());
        }
    }

    /// The session's mute and deafen, for a window's own buttons. The
    /// page binds `State.muted` / `State.deafened` itself.
    pub fn set_self_audio(&self, muted: bool, deafened: bool) {
        if let Surface::Window(win) = &self.surface {
            win.set_self_muted(muted);
            win.set_self_deafened(deafened);
        }
    }

    /// True for the viewer drawn as the main window's page.
    #[must_use]
    pub fn is_page(&self) -> bool {
        matches!(self.surface, Surface::Page(_))
    }

    fn set_frame(&self, image: slint::Image) {
        match &self.surface {
            Surface::Window(win) => win.set_frame(image),
            Surface::Page(main) => main.global::<State>().set_watch_frame(image),
        }
    }

    /// Whether the sharer's camera is on (the bar's camera button), and
    /// its picture for the box over the stream: `None` while it is not
    /// watched (1.5.2). A box the viewer hid keeps the button, so it
    /// can be shown again.
    pub fn set_camera(&self, on: bool, frame: Option<slint::Image>) {
        let frame = frame.unwrap_or_default();
        match &self.surface {
            Surface::Window(win) => {
                win.set_camera_on(on);
                win.set_camera_frame(frame);
            }
            Surface::Page(main) => {
                let s = main.global::<State>();
                s.set_watch_camera_on(on);
                s.set_watch_camera_frame(frame);
            }
        }
    }

    fn set_stats(&self, stats: slint::SharedString) {
        match &self.surface {
            Surface::Window(win) => win.set_stats(stats),
            Surface::Page(main) => main.global::<State>().set_watch_stats(stats),
        }
    }

    /// Blit a decoded frame and refresh the once-per-second stats line.
    pub fn update_frame(
        &mut self,
        buffer: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
        meta: &client::screen::FrameMeta,
    ) {
        let client::screen::FrameMeta {
            width,
            height,
            frame_bytes,
            buffer_depth_ms,
            buffer_target_ms,
            buffer_jitter_ms,
            ..
        } = *meta;
        // A minimized window: stop the stream's decoding until it is
        // restored. X11 alone needs asking, since macOS and Windows say
        // so by themselves (`Occluded`, a resize to nothing). Asked there
        // too, a window on its way back from the Dock is still minimized
        // while its first frames arrive: the stream stopped again, with
        // no event left to come, and the picture stood still.
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        if let Surface::Window(win) = &self.surface
            // Slint's flag costs nothing; the system is asked only once
            // it is up.
            && win.window().is_minimized()
            && window_minimized(win.window())
        {
            self.sight.update(true);
        }
        // The pixel copy already happened on the present-prep thread;
        // this is a cheap handle wrap + property set.
        self.set_frame(slint::Image::from_rgba8(buffer));

        self.total_bytes += frame_bytes as u64;
        self.ring.push(frame_bytes as u64);
        let fps = self.fps.tick();

        if self.fps.second_started() {
            let avg_kb = self.ring.avg_kb();
            let throughput_kb_s = avg_kb * fps as f32;
            let total_mb = self.total_bytes as f64 / (1024.0 * 1024.0);
            self.set_stats(
                t!("viewer-stats",
                    "res" => format!("{width}×{height}"),
                    "fps" => fps,
                    "kbps" => format!("{throughput_kb_s:.0}"),
                    "mb" => format!("{total_mb:.1}"),
                    "depth" => format!("{buffer_depth_ms:.0}"),
                    "target" => format!("{buffer_target_ms:.0}"),
                    "jitter" => format!("{buffer_jitter_ms:.0}"))
                .into(),
            );
        }
    }

    pub fn close(&self) {
        match &self.surface {
            Surface::Window(win) => {
                // Before it hides, which is an event of its own.
                let was_unseen = self.sight.known.replace(Known::Closed) == Known::Unseen;
                let _ = win.hide();
                // A window closed while minimized: the stream is not
                // hidden any more, it is gone. Told to the network
                // thread alone (the screen thread forgets on its own
                // when the watch or the share ends); its reveal hook
                // may still fire and finds nothing to do.
                client::network::set_stream_hidden(self.sight.client_id, false);
                // Their camera goes on: back to its tile, seen again.
                if was_unseen {
                    crate::present::set_stream_visible(Some(camera_of(self.sight.client_id)), true);
                }
            }
            Surface::Page(main) => {
                let s = main.global::<State>();
                s.set_watch_open(false);
                crate::host::keep_screen_on(false);
                // The last frame's texture goes with the page.
                s.set_watch_frame(slint::Image::default());
                s.set_watch_camera_on(false);
                s.set_watch_camera_frame(slint::Image::default());
                // The page held the keyboard focus: hand it back, or
                // the next Back finds no handler and closes the app.
                main.invoke_focus_composer();
            }
        }
    }
}

/// The page's controls → app actions, once per process (single-window
/// hosts only; the desktop wires each window in `Viewer::open`). The
/// page shows one stream, so the target is whichever viewer is a page.
pub(crate) fn wire_page(main: &MainWindow) {
    let logic = main.global::<ui::Logic>();
    logic.on_watch_volume_changed(|v| {
        app::with_current(move |app| {
            if let Some(id) = app.page_viewer_id() {
                app.set_stream_volume(id, v);
            }
        });
    });
    logic.on_watch_mute_toggled(|muted| {
        app::with_current(move |app| {
            if let Some(id) = app.page_viewer_id() {
                app.set_stream_muted(id, muted);
            }
        });
    });
    logic.on_watch_camera_shown(|shown| {
        app::with_current(move |app| {
            if let Some(id) = app.page_viewer_id() {
                app.viewer_camera_shown(id, shown);
            }
        });
    });
    logic.on_watch_stop(|| {
        app::with_current(|app| {
            if let Some(id) = app.page_viewer_id() {
                app.handle_unwatch_peer(id);
            } else {
                // No viewer behind the page (it was torn down by a
                // disconnect, say): just close it.
                app.main.global::<State>().set_watch_open(false);
                crate::host::keep_screen_on(false);
            }
        });
    });
}

// ── Image viewer overlay ────────────────────────────────────────────────

/// Every image row-id in chat order (stepping order).
fn image_row_ids(app: &AppState) -> Vec<i32> {
    let model = app.chat_model();
    (0..model.row_count())
        .filter_map(|i| model.row_data(i))
        .filter(|r| r.kind == 2)
        .map(|r| r.row_id)
        .collect()
}

/// Open (or retarget) the overlay at `row_id`.
pub fn open_gallery(app: &mut AppState, row_id: i32) {
    let model = app.chat_model().clone();
    let row = (0..model.row_count())
        .filter_map(|i| model.row_data(i))
        .find(|r| r.row_id == row_id);
    let Some(row) = row else { return };
    let Some((bytes, is_gif)) = crate::pictures::bytes(row_id) else {
        return;
    };

    let ids = image_row_ids(app);
    let pos = ids.iter().position(|&id| id == row_id).unwrap_or(0);

    app.gallery_row = Some(row_id);
    app.gallery_gif = None;

    let s = app.main.global::<State>();
    s.set_viewer_heading(format!("[{}] {}", row.ts, row.user).into());
    s.set_viewer_has_prev(pos > 0);
    s.set_viewer_has_next(pos + 1 < ids.len());

    // The row's preview at once, then the picture (a GIF's first frame)
    // at full size, decoded on a thread of its own — up to 4096², it was
    // a long stall on the UI thread (review 2026-10, CLI-1). An
    // animation then loops for as long as the overlay shows it, frame
    // by frame like a chat row's (no autoplay budget here).
    s.set_viewer_image(crate::pictures::preview(row_id));
    // Each step takes a number; a decode whose number is no longer the
    // newest is not started — stepping fast through a gallery of large
    // pictures decoded every one of them at full size.
    let generation = GALLERY_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let spawned = std::thread::Builder::new()
        .name("gallery-decode".into())
        .spawn(move || {
            if GALLERY_GENERATION.load(std::sync::atomic::Ordering::Relaxed) != generation {
                return;
            }
            let decoded = ui::convert::decode_preview_pixels(&bytes, u32::MAX);
            let _ = slint::invoke_from_event_loop(move || {
                crate::app::with_current(|app| {
                    let Ok((pixels, _, _)) = decoded else {
                        return;
                    };
                    if app.gallery_row != Some(row_id) {
                        return;
                    }
                    let img = slint::Image::from_rgba8(pixels);
                    app.main.global::<State>().set_viewer_image(img.clone());
                    if is_gif {
                        app.gallery_gif = Some(crate::media::GifPlayer::looping(bytes, img));
                        app.ensure_gif_ticker();
                    }
                });
            });
        });
    if let Err(e) = spawned {
        log::warn!("gallery: no decoder thread: {e}");
    }

    app.main.global::<State>().set_viewer_open(true);
}

/// The newest gallery decode asked for (`open_gallery`).
static GALLERY_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Move to the previous/next image row.
pub fn step_gallery(app: &mut AppState, dir: i32) {
    let ids = image_row_ids(app);
    let Some(current) = app.gallery_row else {
        return;
    };
    let Some(pos) = ids.iter().position(|&id| id == current) else {
        return;
    };
    let next = if dir < 0 {
        pos.checked_sub(1)
    } else {
        (pos + 1 < ids.len()).then_some(pos + 1)
    };
    if let Some(next) = next {
        open_gallery(app, ids[next]);
    }
}

/// Close the overlay and drop any GIF playback state.
pub fn close_gallery(app: &mut AppState) {
    app.gallery_row = None;
    app.gallery_gif = None;
    let s = app.main.global::<State>();
    s.set_viewer_open(false);
    // The full-resolution decode goes with the overlay; the row keeps
    // only its preview-sized texture.
    s.set_viewer_image(slint::Image::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_viewer_says_only_what_changes() {
        assert_eq!(Known::Seen.hears(false), None);
        assert_eq!(Known::Seen.hears(true), Some(Known::Unseen));
        assert_eq!(Known::Unseen.hears(true), None);
        assert_eq!(Known::Unseen.hears(false), Some(Known::Seen));
    }

    /// Watching again a moment after closing: the old window's last word
    /// hid the new one's stream.
    #[test]
    fn a_closed_viewer_has_nothing_more_to_say() {
        assert_eq!(Known::Closed.hears(true), None);
        assert_eq!(Known::Closed.hears(false), None);
    }
}
