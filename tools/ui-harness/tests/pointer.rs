//! What a mouse and a finger do that no key does: the stream's bar comes
//! and goes with them, and a person is dragged to another room.

mod common;

use common::{heard, state, words};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};
use ui_harness::{screens::screen, Harness, Logic, DESKTOP, PHONE};

/// Frames until `ms` have passed on the harness's clock.
fn wait(h: &Harness, ms: u64) {
    for _ in 0..=ms / 16 {
        h.frame();
    }
}

/// Whether the stream's bar is there to press.
fn bar_shown(h: &Harness) -> bool {
    let name = words("@stop-watching");
    h.controls().iter().any(|c| c.name == name)
}

fn window(h: &Harness) -> &slint::Window {
    h.viewer
        .get()
        .map_or(h.ui.window(), ComponentHandle::window)
}

fn move_to(h: &Harness, x: f32, y: f32) {
    window(h).dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(x, y),
    });
    h.settle();
}

#[test]
fn a_streams_bar_goes_with_the_pointer_and_comes_back_with_it() {
    let h = Harness::on(screen("stream-window"), DESKTOP);
    move_to(&h, 300.0, 300.0);
    assert!(bar_shown(&h), "a pointer that moves");
    window(&h).dispatch_event(WindowEvent::PointerExited);
    wait(&h, 900);
    assert!(!bar_shown(&h), "out of the window");

    move_to(&h, 320.0, 300.0);
    assert!(bar_shown(&h), "back in it");
    wait(&h, 2000);
    move_to(&h, 340.0, 300.0);
    wait(&h, 2000);
    assert!(bar_shown(&h), "it moved in between");
    wait(&h, 2000);
    assert!(!bar_shown(&h), "at rest");

    move_to(&h, 360.0, 300.0);
    let stop = h.middle_of("StreamViewerPanel::bar");
    move_to(&h, stop.x, stop.y);
    wait(&h, 6000);
    assert!(bar_shown(&h), "at rest on the bar itself");
}

#[test]
fn a_tap_puts_a_phones_stream_controls_away_and_the_next_brings_them() {
    let h = Harness::on(screen("stream"), PHONE);
    let tap = || {
        h.click(190.0, 400.0);
        wait(&h, 600);
    };
    assert!(bar_shown(&h));
    tap();
    assert!(!bar_shown(&h), "the first tap");
    tap();
    assert!(bar_shown(&h), "the second");
    wait(&h, 6000);
    assert!(!bar_shown(&h), "by themselves");
    // Two at once are for the picture.
    h.click(190.0, 400.0);
    h.click(190.0, 400.0);
    wait(&h, 600);
    assert!(!bar_shown(&h), "a double tap leaves them as they were");
}

#[test]
fn dragging_someone_closes_the_menu_the_finger_opened() {
    let h = Harness::on(screen("channels"), PHONE);
    state(&h).set_perm_move(true);
    let logic = h.ui.global::<Logic>();
    logic.on_user_drag_data(|_, _| {
        let mut data = slint::DataTransfer::default();
        data.set_user_data(std::rc::Rc::new(2u64));
        data
    });
    h.settle();
    let _ = h.heard();
    let ana = h
        .controls()
        .into_iter()
        .find(|c| c.name == "Ana")
        .expect("Ana's row")
        .area;
    let at = |dy: f32| LogicalPosition::new(ana.x + 60.0, ana.y + ana.height / 2.0 + dy);
    let button = PointerEventButton::Left;
    window(&h).dispatch_event(WindowEvent::PointerPressed {
        position: at(0.0),
        button,
    });
    wait(&h, 700);
    assert_eq!(heard(&h, &["user-context"]).len(), 1, "held still");
    state(&h).set_menu_open(true);
    h.settle();
    for step in 1..=6 {
        window(&h).dispatch_event(WindowEvent::PointerMoved {
            position: at(20.0 * step as f32),
        });
        h.frame();
    }
    h.settle();
    assert_eq!(
        heard(&h, &["menu-closed"]),
        ["menu-closed()"],
        "it moved on"
    );
}
