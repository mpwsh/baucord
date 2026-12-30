//! Tab never leaves the keyboard with nobody in the chat, and what is
//! typed there is a message wherever the ring is.

mod common;

use common::{on, state, tab_to, words};
use slint::ComponentHandle;
use ui_harness::{screens::screen, Harness, Logic, State, DESKTOP};

#[test]
fn tab_in_the_composer_comes_back_to_it() {
    let h = Harness::on(screen("chat"), DESKTOP);
    h.ui.invoke_focus_composer();
    let composer = h.focus().expect("the composer takes the keyboard");
    assert_eq!(composer.id, "ComposerField::input");
    let stops = h.tab_order();
    assert!(
        stops
            .iter()
            .any(|s| s.as_ref().is_some_and(|s| s.id == composer.id)),
        "{stops:#?}"
    );
}

/// The host's half: what can be written goes to the draft, and the
/// keyboard with it.
fn type_through(h: &Harness) {
    let ui = h.ui.as_weak();
    h.ui.global::<Logic>().on_type_through(move |text| {
        if text.chars().any(|c| c.is_control() || c >= '\u{e000}') {
            return false;
        }
        let ui = ui.unwrap();
        let s = ui.global::<State>();
        s.set_draft(format!("{}{text}", s.get_draft()).into());
        ui.invoke_focus_composer();
        let end = s.get_draft().len() as i32;
        ui.invoke_composer_set_cursor(end);
        true
    });
}

#[test]
fn a_letter_typed_anywhere_is_the_next_messages() {
    for stop in [
        "@chat",
        "Lounge",
        "@mute",
        "@messages",
        "@send",
    ] {
        let h = Harness::on(screen("chat"), DESKTOP);
        type_through(&h);
        tab_to(&h, stop);
        h.type_text("hi");
        assert_eq!(state(&h).get_draft(), "hi", "{stop}");
        assert_eq!(on(&h), words("@chat-placeholder"), "{stop}");
    }
}

#[test]
fn a_letter_on_a_page_is_nobodys_message() {
    let h = Harness::on(screen("settings-general"), DESKTOP);
    type_through(&h);
    for name in ["@settings", "@chat-compact-rows"] {
        tab_to(&h, name);
        h.type_text("hi");
        assert_eq!(state(&h).get_draft(), "", "{name}");
    }
}
