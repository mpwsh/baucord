//! The keyboard goes back to what it opened something from: the button,
//! the row, the person. The host asks for it the same way whatever
//! closed (`MainWindow.focus-composer`), so where it goes is the
//! interface's to know.

mod common;

use common::{host, move_to, on, state, tab_to, words};
use slint::ComponentHandle;
use ui_harness::{screens::screen, Harness, Key, State, DESKTOP, PHONE, SIZES};

/// How the thing opened is seen to be open.
type Open = fn(&State<'_>) -> bool;

/// Opens it from `opener` with Enter, leaves with Escape, and looks
/// where the keyboard is.
fn there_and_back(start: &str, size: (u32, u32), opener: &str, key: Key, is_open: Open) {
    let h = Harness::on(screen(start), size);
    host(&h);
    if start.starts_with("settings-") || start.starts_with("admin-") {
        // As when it was opened from the keyboard.
        h.key(Key::Tab);
    }
    tab_to(&h, opener);
    h.key(key);
    h.settle();
    assert!(is_open(&state(&h)), "{start} {size:?}: {opener} opened it");
    let inside = on(&h);
    // Moving about in it changes nothing.
    h.key(Key::Tab);
    h.settle();
    h.key(if size == PHONE {
        Key::Back
    } else {
        Key::Escape
    });
    h.settle();
    assert!(!is_open(&state(&h)), "{start} {size:?}: {opener} closed it");
    assert_eq!(
        on(&h),
        words(opener),
        "{start} {size:?}: from {inside:?} back to {opener}"
    );
}

#[test]
fn from_a_dialog_to_its_button() {
    for size in SIZES {
        there_and_back("channels", size, "@channel-new", Key::Return, |s| {
            s.get_channel_dialog_open()
        });
        there_and_back("channels", size, "@invite-people", Key::Return, |s| {
            s.get_invite_dialog_open()
        });
        there_and_back("chat", size, "@chat-clear", Key::Return, |s| {
            s.get_confirm_open()
        });
        there_and_back("chat", size, "@chat-attach-tooltip", Key::Return, |s| {
            s.get_preview_open()
        });
    }
    there_and_back("chat", DESKTOP, "@share-screen", Key::Return, |s| {
        s.get_share_open()
    });
}

#[test]
fn from_a_question_over_a_page_to_its_button() {
    for size in SIZES {
        there_and_back(
            "settings-profile",
            size,
            "@identity-regenerate",
            Key::Return,
            |s| s.get_confirm_open(),
        );
        there_and_back("admin-users", size, "Actions for Maru", Key::Return, |s| {
            s.get_menu_open()
        });
    }
}

#[test]
fn from_a_menu_to_its_row() {
    for size in SIZES {
        // The Menu key opens what a right click does.
        there_and_back("channels", size, "Lounge", Key::Menu, |s| s.get_menu_open());
        there_and_back("channel-view", size, "Maru", Key::Menu, |s| {
            s.get_menu_open()
        });
        there_and_back("chat", size, "@messages", Key::Return, |s| {
            s.get_menu_open()
        });
    }
}

#[test]
fn from_a_page_to_the_rail_and_on_a_phone_to_its_button() {
    let h = Harness::on(screen("chat"), DESKTOP);
    host(&h);
    for (place, id) in [("@settings", 5), ("@admin-title", 4)] {
        h.ui.invoke_focus_composer();
        h.key(Key::F6);
        h.key(Key::End);
        move_to(&h, Key::UpArrow, place);
        h.key(Key::Return);
        h.settle();
        assert!(
            state(&h).get_settings_open() || state(&h).get_admin_open(),
            "{id}"
        );
        // A page, and a question over it, and both closed.
        h.key(Key::Escape);
        h.settle();
        assert_eq!(on(&h), words(place));
    }
    for button in ["@settings", "@admin-title"] {
        there_and_back("channels", PHONE, button, Key::Return, |s| {
            s.get_settings_open() || s.get_admin_open()
        });
    }
}

/// A menu's entry that opens a dialog: when that closes, there is no
/// menu to go back to, only its row.
#[test]
fn from_what_a_menu_led_to_back_to_the_row() {
    for size in SIZES {
        for (entry, is_open) in [
            (
                "Show profile",
                (|s: &State<'_>| s.get_profile_open()) as Open,
            ),
            ("Moderate…", |s| s.get_staff_open()),
        ] {
            let h = Harness::on(screen("channels"), size);
            host(&h);
            tab_to(&h, "Lounge");
            move_to(&h, Key::DownArrow, "Ana");
            h.key(Key::Return);
            h.settle();
            move_to(&h, Key::DownArrow, entry);
            h.key(Key::Return);
            h.settle();
            assert!(is_open(&state(&h)), "{entry}");
            h.key(Key::Escape);
            h.settle();
            assert!(!is_open(&state(&h)), "{entry}");
            assert_eq!(on(&h), "Ana", "{size:?} {entry}");
        }

        // Three deep: the menu, the staff dialog, the question.
        let h = Harness::on(screen("channels"), size);
        host(&h);
        tab_to(&h, "Lounge");
        move_to(&h, Key::DownArrow, "Ana");
        h.key(Key::Return);
        h.settle();
        h.key(Key::End);
        h.key(Key::Return);
        h.settle();
        tab_to(&h, "Kick…");
        h.key(Key::Return);
        h.settle();
        assert!(state(&h).get_moderation_open());
        h.key(Key::Escape);
        h.settle();
        assert_eq!(on(&h), "Ana", "{size:?}");
    }
}

/// An entry that goes somewhere takes the keyboard along.
#[test]
fn message_leads_to_the_conversation() {
    let h = Harness::on(screen("channels"), DESKTOP);
    host(&h);
    tab_to(&h, "Lounge");
    move_to(&h, Key::DownArrow, "Ana");
    h.key(Key::Return);
    h.settle();
    move_to(&h, Key::DownArrow, "Message");
    h.key(Key::Return);
    h.settle();
    assert_eq!(h.focus().expect("the field").id, "ComposerField::input");
}

/// The way it always was with a pointer: the caret stays with the
/// message, whatever is clicked.
#[test]
fn a_click_leaves_the_caret_in_the_message() {
    let h = Harness::on(screen("chat"), DESKTOP);
    host(&h);
    h.ui.invoke_focus_composer();
    let button = h
        .controls()
        .into_iter()
        .find(|c| c.name == words("@channel-new"))
        .expect("the button");
    h.click(button.area.x + 4.0, button.area.y + 4.0);
    h.settle();
    assert!(state(&h).get_channel_dialog_open());
    h.key(Key::Escape);
    h.settle();
    assert_eq!(on(&h), words("@chat-placeholder"));
}

/// Gone with what it did, the opener cannot have the keyboard back: it
/// goes where it went before, not to nobody.
#[test]
fn an_opener_that_is_gone_leaves_it_to_the_composer() {
    let h = Harness::on(screen("chat"), DESKTOP);
    host(&h);
    tab_to(&h, "@channel-new");
    h.key(Key::Return);
    h.settle();
    state(&h).set_perm_create_channels(false);
    h.settle();
    h.key(Key::Escape);
    h.settle();
    assert_eq!(on(&h), words("@chat-placeholder"));
}

/// Enter that opened a question, still held down, does not answer it.
#[test]
fn a_held_enter_does_not_answer_what_it_opened() {
    use slint::platform::WindowEvent;
    let h = Harness::on(screen("dialog-confirm"), DESKTOP);
    let _ = h.heard();
    let text = slint::SharedString::from(Key::Return);
    for _ in 0..3 {
        h.ui.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
    }
    h.ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    h.settle();
    assert_eq!(h.heard(), [""; 0]);
}

/// The toast's dismissal, and its own end after a few seconds.
#[test]
fn a_toast_that_goes_does_not_take_the_keyboard_with_it() {
    let h = Harness::on(screen("toast"), DESKTOP);
    let said = state(&h).get_error_text();
    tab_to(&h, &said);
    state(&h).set_error_text("".into());
    h.settle();
    assert_eq!(on(&h), words("@chat-placeholder"));
}

/// The connection's numbers on a phone: a tap on the header opens them,
/// a tap anywhere, Back or another page closes them, and the host works
/// them out only in between.
#[test]
fn a_tap_opens_a_phones_connection_numbers_and_the_next_closes_them() {
    let shown = |h: &Harness| common::heard(h, &["link-details-shown"]);
    let (yes, no) = (["link-details-shown(true)"], ["link-details-shown(false)"]);
    let h = Harness::on(screen("channels"), PHONE);
    let _ = h.heard();

    h.click_on("PhoneLinkTap::root");
    h.settle();
    assert_eq!(shown(&h), yes, "a tap on the header");
    h.click(195.0, 500.0);
    h.settle();
    assert_eq!(shown(&h), no, "a tap on the list");

    h.click_on("PhoneLinkTap::root");
    h.settle();
    assert_eq!(shown(&h), yes, "again");
    h.key(Key::Back);
    h.settle();
    assert_eq!(shown(&h), no, "Back");

    h.click_on("PhoneLinkTap::root");
    h.settle();
    assert_eq!(shown(&h), yes, "a third time");
    state(&h).set_pane_open(true);
    h.settle();
    assert_eq!(shown(&h), no, "another page");
}
