//! Ten things people do, from the keyboard alone: no test here sends a
//! pointer event. Each one looks at what reached the host, and with
//! which arguments. At a phone's density too, for a keyboard attached to
//! one; a phone cannot share its screen.

mod common;

use common::{heard, host, move_to, on, state, tab_to, words};
use slint::ComponentHandle;
use ui_harness::{screens::screen, Harness, Key, Logic, DESKTOP, PHONE, SIZES};

const ENTER: Key = Key::Return;

/// The keyboard in the composer, as it is after connecting.
fn at_the_composer(size: (u32, u32)) -> Harness {
    let h = Harness::on(screen("chat"), size);
    host(&h);
    h.ui.invoke_focus_composer();
    if size == PHONE {
        // A phone's own keyboard stays away until the field is wanted.
        tab_to(&h, "@chat-placeholder");
    }
    assert_eq!(on(&h), words("@chat-placeholder"));
    h
}

#[test]
fn connect() {
    for size in SIZES {
        let h = Harness::on(screen("connect"), size);
        state(&h).set_nickname("".into());
        tab_to(&h, "@nickname");
        h.type_text("ana");
        assert_eq!(state(&h).get_nickname(), "ana");
        h.key(ENTER);
        assert_eq!(h.heard(), ["connect-clicked()"], "{size:?}");
        // The button does the same.
        tab_to(&h, "@connect");
        h.key(' ');
        assert_eq!(h.heard(), ["connect-clicked()"], "{size:?}");
    }
}

#[test]
fn join_a_channel() {
    for size in SIZES {
        let h = Harness::on(screen("channels"), size);
        // The list starts on the room we are in.
        tab_to(&h, "Lounge");
        move_to(&h, Key::DownArrow, "Studio");
        h.key(ENTER);
        let calls = heard(&h, &["roster-activated"]);
        assert_eq!(calls.len(), 1, "{calls:?}");
        // Its row in the roster; the rest is where a menu would open.
        assert!(calls[0].starts_with("roster-activated(4, "), "{calls:?}");
    }
}

#[test]
fn f6_leads_from_the_composer_to_the_channels_and_the_call() {
    let h = at_the_composer(DESKTOP);
    h.key(Key::F6);
    assert_eq!(on(&h), words("@chat"), "the rail, on where we are");
    h.key(Key::F6);
    assert_eq!(on(&h), "Lounge");
    h.key(Key::F6);
    assert_eq!(on(&h), words("@mute"));
    h.key(Key::F6);
    assert_eq!(on(&h), words("@messages"));
    h.key(Key::F6);
    assert_eq!(on(&h), words("@chat-placeholder"));
    h.chord(Key::Shift, Key::F6);
    assert_eq!(on(&h), words("@messages"));
}

#[test]
fn f6_goes_round_what_there_is() {
    // A page is one part, beside the rail.
    let h = Harness::on(screen("settings-general"), DESKTOP);
    for part in ["@settings", "@tab-general", "@settings"] {
        h.key(Key::F6);
        h.settle();
        assert_eq!(on(&h), words(part));
    }
    // A phone: the list and the tabs, or the pane and the tabs.
    for (name, parts) in [
        ("channels", &["Lounge", "@channels", "Lounge"] as &[&str]),
        ("chat", &["@chat", "@messages", "@chat-placeholder"]),
        ("channel-view", &["Maru", "@view-call", "Maru"]),
    ] {
        let h = Harness::on(screen(name), PHONE);
        if name != "chat" {
            tab_to(&h, parts[1]);
        }
        for part in parts {
            h.key(Key::F6);
            h.settle();
            assert_eq!(on(&h), words(part), "{name}");
        }
    }
}

#[test]
fn mute() {
    let h = at_the_composer(DESKTOP);
    for _ in 0..3 {
        h.key(Key::F6);
    }
    assert_eq!(on(&h), words("@mute"));
    h.key(' ');
    assert_eq!(heard(&h, &["toggle-mute"]), ["toggle-mute()"]);
    // The same button says the other thing now, and still has the
    // keyboard.
    state(&h).set_muted(true);
    h.frame();
    assert_eq!(on(&h), words("@unmute"));

    let h = Harness::on(screen("channels"), PHONE);
    tab_to(&h, "@mute");
    h.key(' ');
    assert_eq!(heard(&h, &["toggle-mute"]), ["toggle-mute()"]);
}

#[test]
fn send_a_message() {
    for size in SIZES {
        let h = at_the_composer(size);
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (ui, seen) = (h.ui.as_weak(), std::rc::Rc::clone(&sent));
        h.ui.global::<Logic>().on_send_message(move || {
            let s = ui.unwrap();
            let s = s.global::<ui_harness::State>();
            seen.borrow_mut().push(s.get_draft().to_string());
            s.set_draft("".into());
        });
        h.type_text("On my way");
        h.key(ENTER);
        // A line of its own is Shift+Enter's.
        h.type_text("a");
        h.chord(Key::Shift, ENTER);
        assert_eq!(
            heard(&h, &["composer-newline"]),
            ["composer-newline(1, 1)"],
            "{size:?}"
        );
        assert_eq!(*sent.borrow(), ["On my way"], "{size:?}");
    }
}

#[test]
fn edit_a_message() {
    for size in SIZES {
        // Up in an empty composer asks for the last one.
        let h = at_the_composer(size);
        h.key(Key::UpArrow);
        assert_eq!(heard(&h, &["edit-last"]), ["edit-last()"], "{size:?}");

        // Any other, from its menu.
        let h = at_the_composer(size);
        tab_to(&h, "@messages");
        h.key(Key::UpArrow);
        h.key(ENTER);
        h.settle();
        assert_eq!(on(&h), "Copy", "the message's menu, on its first entry");
        h.key(Key::DownArrow);
        h.key(ENTER);
        h.settle();
        if size == PHONE {
            tab_to(&h, "@chat-placeholder");
        }
        assert_eq!(on(&h), words("@chat-placeholder"));
        assert_eq!(state(&h).get_draft(), "Starting the room now.");
        h.key(Key::End);
        h.type_text("!");
        h.key(ENTER);
        assert_eq!(heard(&h, &["send-message"]), ["send-message()"]);
        assert_eq!(state(&h).get_draft(), "Starting the room now.!");
        // Thought better of it.
        h.key(Key::Escape);
        h.settle();
        assert!(!state(&h).get_editing());
    }
}

#[test]
fn change_a_setting() {
    for size in SIZES {
        let h = at_the_composer(size);
        if size == DESKTOP {
            h.key(Key::F6);
            h.key(Key::End);
        } else {
            // From the list: a phone's Settings is in its header.
            state(&h).set_pane_open(false);
            tab_to(&h, "@settings");
        }
        assert_eq!(on(&h), words("@settings"));
        h.key(ENTER);
        h.settle();
        assert!(state(&h).get_settings_open());
        move_to(&h, Key::DownArrow, "@tab-general");
        h.key(ENTER);
        h.settle();
        tab_to(&h, "@chat-compact-rows");
        h.key(' ');
        assert_eq!(
            heard(&h, &["compact-rows-changed"]),
            ["compact-rows-changed(true)"],
            "{size:?}"
        );
        h.key(ENTER);
        assert_eq!(
            heard(&h, &["compact-rows-changed"]),
            ["compact-rows-changed(false)"]
        );
    }
}

/// The arrow of a licence, and Enter on its row.
#[test]
fn open_a_license() {
    for size in SIZES {
        let h = Harness::on(screen("settings-licenses"), size);
        h.click_on("LicenseEntry::name-text");
        let asked = || heard(&h, &["license-toggled"]);
        assert_eq!(asked(), ["license-toggled(1)"], "{size:?}, the pointer");
        tab_to(&h, "log 0.4");
        h.key(ENTER);
        assert_eq!(asked(), ["license-toggled(1)"], "{size:?}, the keyboard");
    }
}

#[test]
fn record_the_channel() {
    for size in SIZES {
        let h = Harness::on(screen("channels"), size);
        tab_to(&h, "@recording-start");
        h.key(ENTER);
        assert_eq!(
            heard(&h, &["channel-start-recording"]),
            ["channel-start-recording(1)"],
            "{size:?}"
        );
    }
}

/// The person's menu, opened from their row in the list.
fn at_their_menu(size: (u32, u32)) -> Harness {
    let h = Harness::on(screen("channels"), size);
    host(&h);
    tab_to(&h, "Lounge");
    move_to(&h, Key::DownArrow, "Ana");
    h.key(ENTER);
    h.settle();
    assert!(state(&h).get_menu_open());
    h
}

#[test]
fn change_someones_volume() {
    for size in SIZES {
        let h = at_their_menu(size);
        assert_eq!(on(&h), "Volume");
        h.key(Key::LeftArrow);
        h.key(Key::LeftArrow);
        h.key(Key::RightArrow);
        assert_eq!(
            heard(&h, &["menu-volume-released"]),
            [
                "menu-volume-released(0.95)",
                "menu-volume-released(0.90)",
                "menu-volume-released(0.95)"
            ],
            "{size:?}"
        );
        h.key(Key::Escape);
        h.settle();
        assert!(!state(&h).get_menu_open());
        assert_eq!(on(&h), "Ana", "back on their row");
    }
}

#[test]
fn moderate_someone() {
    for size in SIZES {
        let h = at_their_menu(size);
        h.key(Key::End);
        assert_eq!(on(&h), "Moderate…");
        h.key(ENTER);
        h.settle();
        tab_to(&h, "Kick…");
        h.key(ENTER);
        h.settle();
        assert_eq!(on(&h), words("@reason"));
        h.type_text("spam");
        assert_eq!(state(&h).get_moderation_reason(), "spam");
        h.key(ENTER);
        assert_eq!(
            heard(&h, &["moderation-confirm"]),
            ["moderation-confirm()"],
            "{size:?}"
        );
        // Or not.
        h.key(Key::Escape);
        h.settle();
        assert_eq!(on(&h), "Ana", "{size:?}: back on their row");
    }
}

#[test]
fn share_a_screen() {
    let h = at_the_composer(DESKTOP);
    for _ in 0..3 {
        h.key(Key::F6);
    }
    tab_to(&h, "@share-screen");
    h.key(ENTER);
    h.settle();
    assert_eq!(on(&h), words("@share-screen-source"));
    // The second screen, at the second quality, for everyone.
    h.key(Key::DownArrow);
    tab_to(&h, "@quality");
    h.key(ENTER);
    h.settle();
    h.key(Key::DownArrow);
    h.key(ENTER);
    h.settle();
    assert_eq!(on(&h), words("@quality"), "the list gave the keyboard back");
    tab_to(&h, "@share-visibility");
    h.key(Key::DownArrow);
    tab_to(&h, "@start-sharing");
    h.key(ENTER);
    assert_eq!(heard(&h, &["start-share"]), ["start-share(1, 1, true)"]);
    h.settle();
    assert_eq!(on(&h), words("@share-screen"), "back on the button");
}

#[test]
fn quit() {
    // Before connecting there is a button for it.
    for size in SIZES {
        let h = Harness::on(screen("connect"), size);
        state(&h).set_can_quit(true);
        tab_to(&h, "@quit");
        h.key(ENTER);
        assert_eq!(h.heard(), ["quit()"], "{size:?}");
    }
    // In a call the window's own close asks first.
    let h = Harness::on(screen("dialog-quit"), DESKTOP);
    assert_eq!(on(&h), "Quit");
    h.key(ENTER);
    assert_eq!(heard(&h, &["confirm-accept"]), ["confirm-accept()"]);
}

/// By its end in the title strip, which moves the window everywhere
/// else.
#[test]
fn widen_the_channel_list_from_the_title_strip() {
    use slint::platform::{PointerEventButton, WindowEvent};

    let h = Harness::on(screen("chat"), DESKTOP);
    let edge = h.middle_of("ColumnEdge::root").x;
    let at = |x: f32| slint::LogicalPosition::new(x, 12.0);
    let button = PointerEventButton::Left;
    let events = [
        WindowEvent::PointerMoved { position: at(edge) },
        WindowEvent::PointerPressed {
            position: at(edge),
            button,
        },
        WindowEvent::PointerMoved {
            position: at(edge + 40.0),
        },
        WindowEvent::PointerReleased {
            position: at(edge + 40.0),
            button,
        },
        WindowEvent::PointerMoved {
            position: at(edge + 200.0),
        },
    ];
    let before = state(&h).get_sidebar_width();
    let _ = h.heard();
    for event in events {
        h.ui.window().dispatch_event(event);
        h.settle();
    }
    assert!((state(&h).get_sidebar_width() - before - 40.0).abs() < 1.0);
    assert_eq!(heard(&h, &["drag", "pin"]), ["pin(true)", "pin(false)"]);
}
