//! A screen nobody touches is not drawn again: on a phone each draw is
//! the whole screen, and what repaints for nothing is battery.

use ui_harness::{screens::SCREENS, Harness, PHONE};

#[test]
fn a_phones_screen_at_rest_draws_a_caret_at_most() {
    let mut busy = String::new();
    for screen in SCREENS {
        if !screen.sizes().any(|size| size == PHONE) {
            continue;
        }
        let h = Harness::on(screen, PHONE);
        for _ in 0..500 {
            h.frame();
        }
        let before = h.drawn();
        // Ten seconds.
        for _ in 0..625 {
            h.frame();
        }
        let drawn = h.drawn() - before;
        // A blinking caret, twice a second, where a field is ready to
        // type in.
        if drawn > 20 {
            busy += &format!("{}: {drawn} draws in 10 s\n", screen.name);
        }
    }
    assert!(busy.is_empty(), "\n{busy}");
}
