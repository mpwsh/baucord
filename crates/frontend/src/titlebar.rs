//! The window's title bar, drawn by the app.
//!
//! - macOS: the system's title bar goes clear and its title away, and the
//!   window's content runs under it. Close, minimize and zoom stay the
//!   system's, over the app's strip and at its middle.
//! - Windows and Linux: no system frame. The strip draws the three
//!   buttons, and the edges hand a press to the system's own resize. On
//!   Windows the window keeps its shadow and its rounded corners.
//!   `BAUCORD_SYSTEM_TITLEBAR=1` brings the system's frame back, for a
//!   compositor that disagrees with windows that draw their own.

use slint::winit_030::winit::window::ResizeDirection;
use slint::winit_030::{winit, WinitWindowAccessor};
use slint::ComponentHandle;
use i18n::t;
use ui::{Chrome, Theme, WindowEdge, WindowLogic};

/// The environment variable that keeps the system's frame.
const SYSTEM_TITLEBAR: &str = "BAUCORD_SYSTEM_TITLEBAR";

fn wants_system_frame() -> bool {
    std::env::var_os(SYSTEM_TITLEBAR).is_some_and(|v| !v.is_empty() && v != "0")
}

/// Who draws the frame here.
#[must_use]
pub fn chrome() -> Chrome {
    if wants_system_frame() {
        Chrome::None
    } else if cfg!(target_os = "macos") {
        Chrome::Macos
    } else {
        Chrome::Own
    }
}

/// What every window is made with.
#[must_use]
pub fn attributes(attributes: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    if wants_system_frame() {
        return attributes;
    }
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowAttributesExtMacOS;
        attributes
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_fullsize_content_view(true)
    }
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
        attributes
            .with_decorations(false)
            // Without these a frameless window is a flat rectangle.
            .with_undecorated_shadow(true)
            .with_corner_preference(CornerPreference::Round)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        use winit::platform::wayland::WindowAttributesExtWayland;
        // Named as `linux/baucord.desktop` is: how a taskbar finds the
        // icon.
        attributes
            .with_decorations(false)
            .with_name("baucord", "baucord")
    }
}

/// The names and the frame of the strip, in the language of now. Every
/// window with a strip needs them, and again after a change of language.
pub fn name(logic: &WindowLogic<'_>) {
    logic.set_chrome(chrome());
    logic.set_minimize_name(t!("window-minimize").into());
    logic.set_maximize_name(t!("window-maximize").into());
    logic.set_restore_name(t!("window-restore").into());
    logic.set_close_name(t!("close").into());
}

/// Connects one window's strip to the system.
pub fn wire<W>(window: &W)
where
    W: ComponentHandle + 'static,
    for<'a> WindowLogic<'a>: slint::Global<'a, W>,
{
    let logic = window.global::<WindowLogic>();
    name(&logic);

    let on = |act: fn(&slint::Window)| {
        let weak = window.as_weak();
        move || {
            if let Some(window) = weak.upgrade() {
                act(window.window());
            }
        }
    };
    logic.on_drag(on(|window| {
        window.with_winit_window(|w| {
            // Should what pinned it have gone without a word.
            #[cfg(target_os = "macos")]
            pin(w, false);
            if let Err(e) = w.drag_window() {
                log::debug!("window drag: {e}");
            }
        });
    }));
    #[cfg(target_os = "macos")]
    {
        let weak = window.as_weak();
        logic.on_pin(move |on| {
            if let Some(window) = weak.upgrade() {
                window.window().with_winit_window(|w| pin(w, on));
            }
        });
    }
    logic.on_zoom(on(|window| window.set_maximized(!window.is_maximized())));
    logic.on_minimize(on(|window| window.set_minimized(true)));
    // As the system's own button: the window's close handler decides
    // between hiding to the tray and quitting.
    logic.on_close(on(|window| {
        window.dispatch_event(slint::platform::WindowEvent::CloseRequested);
    }));
    let weak = window.as_weak();
    logic.on_resize(move |edge| {
        if let Some(window) = weak.upgrade() {
            window.window().with_winit_window(|w| {
                if let Err(e) = w.drag_resize_window(direction(edge)) {
                    log::debug!("window resize: {e}");
                }
            });
        }
    });
}

/// The window came up, moved or changed its size, by us or by the
/// system: the strip's middle button follows, and on macOS the system's
/// three go back to the strip's middle.
pub fn follow<W>(window: &W)
where
    W: ComponentHandle + 'static,
    for<'a> WindowLogic<'a>: slint::Global<'a, W>,
    for<'a> Theme<'a>: slint::Global<'a, W>,
{
    window
        .global::<WindowLogic>()
        .set_maximized(window.window().is_maximized());
    #[cfg(target_os = "macos")]
    if !wants_system_frame() {
        let strip = f64::from(window.global::<Theme>().get_header_h());
        window
            .window()
            .with_winit_window(|w| center_buttons(w, strip));
    }
}

/// The window as AppKit knows it.
#[cfg(target_os = "macos")]
fn system_window(
    window: &winit::window::Window,
) -> Option<impl std::ops::Deref<Target = objc2_app_kit::NSWindow>> {
    use objc2_app_kit::NSView;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: winit's own view, alive as long as `window` is, and this
    // is the main thread, where winit hands its windows out.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.window()
}

/// While `on`, the system does not move the window by its title bar. It
/// otherwise takes a drag that starts there for its own, and the channel
/// list's edge, which goes up through the strip, moved the window.
#[cfg(target_os = "macos")]
fn pin(window: &winit::window::Window, on: bool) {
    if let Some(window) = system_window(window) {
        window.setMovable(!on);
    }
}

/// Close, minimize and zoom at the middle of a strip `strip` points
/// high. The system keeps them in the middle of a title bar of its own
/// height, and puts them back there whenever it lays that out. Nothing
/// says when it did, so this runs at every event that makes it.
#[cfg(target_os = "macos")]
fn center_buttons(window: &winit::window::Window, strip: f64) {
    use objc2_app_kit::{NSWindowButton, NSWindowStyleMask};

    // Full screen, they are in the bar that slides down.
    let Some(frame) = system_window(window)
        .filter(|w| !w.styleMask().contains(NSWindowStyleMask::FullScreen))
    else {
        return;
    };
    let top = frame.frame().size.height;
    for (i, button) in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ]
    .into_iter()
    .filter_map(|which| frame.standardWindowButton(which))
    .enumerate()
    {
        // SAFETY: on the main thread, where views are not freed under us.
        let Some(bar) = (unsafe { button.superview() }) else {
            return;
        };
        // The bar's own holder grows to the strip: it cuts off what is
        // outside of it.
        // SAFETY: as above.
        if i == 0
            && let Some(holder) = unsafe { bar.superview() }
        {
            let mut place = holder.frame();
            if (place.size.height - strip).abs() > 0.5 || (place.origin.y - top + strip).abs() > 0.5
            {
                place.origin.y = top - strip;
                place.size.height = strip;
                holder.setFrame(place);
            }
        }
        let mut place = button.frame();
        let mut middle = place.origin;
        middle.y = top - strip / 2.0;
        // From the window's coordinates to the bar's.
        place.origin.y = bar.convertPoint_fromView(middle, None).y - place.size.height / 2.0;
        if (place.origin.y - button.frame().origin.y).abs() > 0.5 {
            button.setFrameOrigin(place.origin);
        }
    }
}

fn direction(edge: WindowEdge) -> ResizeDirection {
    match edge {
        WindowEdge::North => ResizeDirection::North,
        WindowEdge::NorthEast => ResizeDirection::NorthEast,
        WindowEdge::East => ResizeDirection::East,
        WindowEdge::SouthEast => ResizeDirection::SouthEast,
        WindowEdge::South => ResizeDirection::South,
        WindowEdge::SouthWest => ResizeDirection::SouthWest,
        WindowEdge::West => ResizeDirection::West,
        WindowEdge::NorthWest => ResizeDirection::NorthWest,
    }
}
