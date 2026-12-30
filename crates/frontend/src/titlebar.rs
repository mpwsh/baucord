//! The window's title bar, drawn by the app.
//!
//! - macOS: the system's title bar goes clear and its title away, and the
//!   window's content runs under it. Close, minimize and zoom stay the
//!   system's, over the app's strip.
//! - Windows and Linux: no system frame. The strip draws the three
//!   buttons, and the edges hand a press to the system's own resize. On
//!   Windows the window keeps its shadow and its rounded corners.
//!   `BAUCORD_SYSTEM_TITLEBAR=1` brings the system's frame back, for a
//!   compositor that disagrees with windows that draw their own.

use i18n::t;
use slint::winit_030::winit::window::ResizeDirection;
use slint::winit_030::{winit, WinitWindowAccessor};
use slint::ComponentHandle;
use ui::{Chrome, WindowEdge, WindowLogic};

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
            if let Err(e) = w.drag_window() {
                log::debug!("window drag: {e}");
            }
        });
    }));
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

/// The window was maximized or restored, by us or by the system: the
/// strip's middle button follows.
pub fn follow<W>(window: &W)
where
    W: ComponentHandle + 'static,
    for<'a> WindowLogic<'a>: slint::Global<'a, W>,
{
    window
        .global::<WindowLogic>()
        .set_maximized(window.window().is_maximized());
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
