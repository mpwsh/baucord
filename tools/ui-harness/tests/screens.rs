//! What holds on every screen, at a desktop's size and at a phone's:
//! where Tab goes, that everything it stops at can be used, seen and
//! named, that Escape (a phone's Back) steps out, and that nothing to
//! press is too small.
//!
//! `cargo run --manifest-path tools/ui-harness/Cargo.toml -- list` prints
//! what these tests look at.

mod common;
mod orders;

use common::{state, words};
use orders::order;
use slint::ComponentHandle;
use ui_harness::{
    screens::{screen, Screen, SCREENS},
    AccessibleRole, Focus, Harness, Key, Theme, DESKTOP, PHONE,
};

fn everywhere() -> impl Iterator<Item = (&'static Screen, (u32, u32))> {
    SCREENS
        .iter()
        .flat_map(|s| s.sizes().map(move |size| (s, size)))
}

/// What Tab stops at, in its order, once round.
fn stops(h: &Harness) -> Vec<Focus> {
    h.tab_order().into_iter().flatten().collect()
}

#[test]
fn tab_goes_in_the_written_order() {
    let mut wrong = String::new();
    for (s, size) in everywhere() {
        let h = Harness::on(s, size);
        let there: Vec<String> = h
            .tab_order()
            .into_iter()
            .map(|stop| stop.map_or_else(|| "nobody".into(), |f| f.name))
            .collect();
        let wanted: Vec<String> = order(s.name, size == PHONE)
            .iter()
            .map(|w| words(w))
            .collect();
        if there != wanted {
            wrong += &format!(
                "{} {size:?}\n  is     {there:?}\n  wanted {wanted:?}\n",
                s.name
            );
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn shift_tab_stays_among_the_same_stops() {
    // A menu is one list: there it goes to the entry before.
    for (s, size) in everywhere().filter(|(s, _)| s.name != "menu") {
        let forwards: Vec<String> = stops(&Harness::on(s, size))
            .into_iter()
            .map(|f| f.name)
            .collect();
        if forwards.is_empty() {
            continue;
        }
        let back = Harness::on(s, size).back_tab_order();
        for stop in back {
            let name = stop.map(|f| f.name);
            assert!(
                name.as_ref().is_some_and(|n| forwards.contains(n)),
                "{} {size:?}: Shift+Tab stops at {name:?}, not one of {forwards:?}",
                s.name
            );
        }
    }
}

#[test]
fn everything_a_person_acts_on_has_a_name() {
    let mut nameless = Vec::new();
    for (s, size) in everywhere() {
        let h = Harness::on(s, size);
        nameless.extend(
            h.controls()
                .into_iter()
                .filter(|c| c.name.trim().is_empty())
                .map(|c| format!("{} {size:?}: {:?} {}", s.name, c.role, c.id)),
        );
        // A stop that is no control at all: a key scope with nothing to
        // show for it.
        nameless.extend(
            stops(&h)
                .into_iter()
                .filter(|f| f.name.trim().is_empty() || f.role == AccessibleRole::None)
                .map(|f| format!("{} {size:?}: Tab stops at {}", s.name, f.id)),
        );
    }
    assert!(nameless.is_empty(), "\n{}", nameless.join("\n"));
}

/// The emoji are one list, over the composer.
#[test]
fn an_open_list_has_names_too() {
    for (name, opener) in [("chat", "@chat-emoji"), ("settings-appearance", "@theme")] {
        let h = Harness::on(screen(name), DESKTOP);
        common::tab_to(&h, opener);
        h.key(Key::Return);
        h.settle();
        assert_eq!(h.popups(), 1);
        let on = h.focus().expect("the list takes the keyboard");
        assert!(!on.name.is_empty(), "{opener}: {on:?}");
        for c in h.controls() {
            assert!(!c.name.is_empty(), "{opener}: {c:?}");
        }
        // Escape closes the list alone, and the keyboard is back.
        h.key(Key::Escape);
        h.settle();
        assert_eq!(h.popups(), 0, "{opener}");
        assert!(h.focus().is_some(), "{opener}");
    }
}

/// A colour nothing else is drawn in, for the ring.
fn paint_the_ring(h: &Harness) -> [u8; 3] {
    let theme = |t: &Theme<'_>| t.set_highlight_name(ui_harness::HighlightName::Violet);
    theme(&h.ui.global::<Theme>());
    if let Some(viewer) = h.viewer.get() {
        theme(&viewer.global::<Theme>());
    }
    let color = h.ui.global::<Theme>().get_highlight_text();
    [color.red(), color.green(), color.blue()]
}

#[test]
fn the_keyboard_can_be_seen_wherever_it_stops() {
    let mut unseen = Vec::new();
    for (s, size) in everywhere() {
        // The pointer rests on the link's line there, and what that shows
        // is over the buttons beside it.
        if s.name == "link-details" {
            continue;
        }
        let h = Harness::on(s, size);
        let ring = paint_the_ring(&h);
        h.settle();
        let mut before = h.shot();
        // Round once, and to the first stop again: a screen may open on
        // the only one it has.
        let round = stops(&Harness::on(s, size)).len();
        for _ in 0..round {
            h.key(Key::Tab);
            h.settle();
            let stop = h.focus().expect("a stop");
            let after = h.shot();
            // The ring is outside its control, by its gap and its width; a
            // field's is its frame, with room between that and the text.
            let margin = if stop.role == AccessibleRole::TextInput {
                16.0
            } else {
                5.0
            };
            let drawn = after.pixels_of(ring, stop.area, margin);
            let was = before.pixels_of(ring, stop.area, margin);
            // A phone's toast stands over the header for its few seconds.
            if s.name == "toast" && size == PHONE && drawn == 0 && stop.area.y < 60.0 {
                before = after;
                continue;
            }
            // At least the length of the smallest control's sides.
            if drawn < was + 40 && round > 1 || drawn < 40 {
                unseen.push(format!(
                    "{} {size:?}: {:?} {} ({was} to {drawn})",
                    s.name, stop.name, stop.id
                ));
            }
            before = after;
        }
    }
    assert!(unseen.is_empty(), "\n{}", unseen.join("\n"));
}

/// What a key did, seen from outside: a call to the host, or anything a
/// screen reader would tell of.
fn does(h: &Harness, key: impl Into<slint::SharedString>) -> bool {
    let look = |h: &Harness| {
        let focus = h.focus().map(|f| (f.id, f.name, f.value));
        (h.controls(), focus, h.popups())
    };
    let before = look(h);
    let _ = h.heard();
    h.key(key);
    h.settle();
    !h.heard().is_empty() || look(h) != before
}

const LEFT: &str = "\u{f702}";

fn moved_with_arrows(name: &str) -> bool {
    [words("@viewer-camera-move"), words("@viewer-camera-resize")]
        .iter()
        .any(|w| w == name)
}

fn every_stop_answers(screens: impl Iterator<Item = (&'static Screen, (u32, u32))>) {
    let mut dead = Vec::new();
    for (s, size) in screens {
        let there = stops(&Harness::on(s, size));
        for (nth, stop) in there.iter().enumerate() {
            let keys: &[&str] = match (stop.role, &*stop.id) {
                // A field takes what is typed.
                (AccessibleRole::TextInput, _) => &["7"],
                (AccessibleRole::Slider, _) => &[LEFT],
                // Only to read: the log's last lines, who did what, who
                // came and went.
                (_, "LogView::keys" | "AuditSection::list") => &[],
                (_, "ChatPane::history") if s.name == "activity" => &[],
                // The history types a space, as any letter.
                (_, "ChatPane::history") => &["\n"],
                // Moved about and sized with the arrows.
                _ if moved_with_arrows(&stop.name) => &[LEFT],
                _ => &["\n", " "],
            };
            for &key in keys {
                let h = Harness::on(s, size);
                for _ in 0..=nth {
                    h.key(Key::Tab);
                }
                h.settle();
                assert_eq!(h.focus().map(|f| f.name).as_deref(), Some(&*stop.name));
                // The row a list starts on may be the one that is open,
                // or a heading: the next one, then.
                let works = does(&h, key)
                    || (stop.role == AccessibleRole::List && {
                        h.key(Key::DownArrow);
                        if h.focus().map(|f| f.name).as_deref() == Some(&*stop.name) {
                            h.key(Key::RightArrow);
                        }
                        h.settle();
                        does(&h, key)
                    });
                if !works {
                    dead.push(format!("{} {size:?}: {:?} on {:?}", s.name, key, stop.name));
                }
            }
        }
    }
    assert!(dead.is_empty(), "\n{}", dead.join("\n"));
}

#[test]
fn enter_and_space_work_at_every_stop_of_the_pages() {
    every_stop_answers(everywhere().filter(|(s, _)| is_page(s)));
}

#[test]
fn enter_and_space_work_at_every_stop_of_the_rest() {
    every_stop_answers(everywhere().filter(|(s, _)| !is_page(s)));
}

fn is_page(s: &Screen) -> bool {
    s.name.starts_with("settings-") || (s.name.starts_with("admin-") && s.name != "admin-confirm")
}

/// How each thing over the main screen says that it was left.
fn way_out(name: &str) -> Option<&'static str> {
    Some(match name {
        "menu" => "menu-closed()",
        "profile" => "profile-closed()",
        "dialog-staff" => "staff-closed()",
        "dialog-share" => "dialog-closed()",
        "dialog-channel-password" => "channel-password-cancel()",
        "dialog-invite" | "dialog-invite-code" => "invite-dialog-cancel()",
        "dialog-channel" => "channel-dialog-cancel()",
        "dialog-confirm" | "dialog-quit" => "confirm-cancel()",
        "dialog-moderation" | "admin-confirm" => "moderation-cancel()",
        "dialog-report" => "report-cancel()",
        "dialog-picture" => "preview-cancel()",
        "picture-viewer" => "viewer-close()",
        "admin-role-editor" => "role-edit-cancel()",
        _ => return None,
    })
}

#[test]
fn escape_and_back_close_the_topmost_thing() {
    for (s, size) in everywhere() {
        let page = is_page(s);
        let Some(wanted) = way_out(s.name).or_else(|| page.then_some("close()")) else {
            continue;
        };
        // From wherever inside it the keyboard is.
        let round = stops(&Harness::on(s, size)).len();
        for presses in 0..=round {
            let h = Harness::on(s, size);
            for _ in 0..presses {
                h.key(Key::Tab);
            }
            h.settle();
            let _ = h.heard();
            let leave = if size == PHONE {
                Key::Back
            } else {
                Key::Escape
            };
            h.key(leave);
            h.settle();
            // On a phone a page's section steps back to its list first.
            if size == PHONE && page && !s.name.ends_with("-list") && s.name != "admin-role-editor"
            {
                assert_eq!(common::heard(&h, &["close"]), [""; 0], "{}", s.name);
                assert!(h.focus().is_some(), "{}: the list has it", s.name);
                h.key(leave);
            }
            let calls = h.heard();
            assert!(
                calls.iter().any(|c| c == wanted),
                "{} {size:?}, after Tab x{presses}: {leave:?} gave {calls:?}, not {wanted}",
                s.name
            );
        }
    }
}

#[test]
fn back_steps_out_of_a_phones_pane() {
    for name in ["chat", "activity", "channel-view", "messages"] {
        let h = Harness::on(screen(name), PHONE);
        h.key(Key::Back);
        assert_eq!(common::heard(&h, &["pane-back"]), ["pane-back()"], "{name}");
    }
    let h = Harness::on(screen("direct-message"), PHONE);
    h.key(Key::Back);
    h.settle();
    assert!(!state(&h).get_narrow_chat_open(), "back to the inbox");
    let h = Harness::on(screen("stream"), PHONE);
    h.key(Key::Back);
    assert_eq!(common::heard(&h, &["watch-stop"]), ["watch-stop()"]);
}

/// What is not a button however thin it is: it is dragged, by a pointer
/// alone, and there is a wheel or a key for the same.
fn is_dragged(id: &str) -> bool {
    matches!(
        id,
        // The window's own frame, and the border between two columns.
        "Edge" | "ColumnEdge"
        // A list's scroll bar.
        | "ChatPane::bar-touch"
        | "ScrollBar::touch-area"
        | "ScrollBar::up-scroll-button"
        | "ScrollBar::down-scroll-button"
    )
}

/// A line of the conversation: as tall as its words, one under the
/// other with nothing between. Holding a finger on it opens its menu.
fn is_a_line_of_chat(id: &str) -> bool {
    id == "RowFrame::ctx"
}

#[test]
fn nothing_to_press_is_too_small() {
    let mut small = Vec::new();
    for (s, size) in everywhere() {
        let least = if size == PHONE { 44.0 } else { 24.0 };
        let h = Harness::on(s, size);
        let mut look = |h: &Harness, what: &str| {
            for t in h.targets() {
                if (t.area.width < least || t.area.height < least)
                    && !is_dragged(&t.id)
                    && !is_a_line_of_chat(&t.id)
                {
                    small.push(format!(
                        "{} {size:?}{what}: {} {:?} is {}x{}",
                        s.name, t.id, t.name, t.area.width, t.area.height
                    ));
                }
            }
        };
        look(&h, "");
        // The lists that open over a control have rows of their own.
        if ["chat", "settings-appearance"].contains(&s.name) {
            common::tab_to(
                &h,
                if s.name == "chat" {
                    "@chat-emoji"
                } else {
                    "@theme"
                },
            );
            h.key(Key::Return);
            h.settle();
            assert_eq!(h.popups(), 1);
            look(&h, " (open)");
        }
    }
    small.dedup();
    assert!(small.is_empty(), "\n{}", small.join("\n"));
}

#[test]
fn the_larger_text_keeps_the_same_stops() {
    // Text at its largest moves things under each other; none may go.
    for (s, size) in everywhere().filter(|(s, _)| is_page(s)) {
        let h = Harness::on(s, size);
        h.ui.global::<Theme>().set_scale(1.3);
        h.settle();
        let there: Vec<String> = stops(&h).into_iter().map(|f| f.name).collect();
        let wanted: Vec<String> = order(s.name, size == PHONE)
            .iter()
            .map(|w| words(w))
            .collect();
        assert_eq!(there, wanted, "{} {size:?}", s.name);
    }
}
