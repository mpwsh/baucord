//! What the tests share: getting to a control with keys alone, and a
//! stand-in for the host.

#![allow(dead_code, reason = "each test file is a crate and uses its part")]

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use ui_harness::{
    screens::{entry, person, picture, strings},
    AdminLogic, Focus, Harness, Key, Logic, MainWindow, MenuEntry, Pane, SettingsLogic, State,
};

pub fn state(h: &Harness) -> State<'_> {
    h.ui.global::<State>()
}

/// A message of the catalogs by its id (`@mute`; several, one after the
/// other), or the words as they are: a name the data brought. A test
/// that says "the Mute button" by its id does not break when somebody
/// rewords it.
pub fn words(spec: &str) -> String {
    if !spec.starts_with('@') {
        return spec.to_string();
    }
    let said: Vec<String> = spec
        .split_whitespace()
        .map(|part| {
            let id = part.trim_start_matches('@');
            let said = i18n::translate(id, None);
            assert_ne!(said, id, "no message is called {id}");
            said
        })
        .collect();
    said.join(" ")
}

/// Tab until the keyboard is on the control called `name`.
///
/// # Panics
/// When Tab does not lead there.
pub fn tab_to(h: &Harness, name: &str) -> Focus {
    let wanted = words(name);
    let mut met = Vec::new();
    for _ in 0..80 {
        h.key(Key::Tab);
        let Some(focus) = h.focus() else {
            panic!("Tab lost the keyboard on the way to {wanted}, after {met:?}");
        };
        if focus.name == wanted {
            return focus;
        }
        met.push(focus.name);
    }
    panic!("Tab does not lead to {wanted}: {met:?}");
}

/// The arrow `key` until the list's current row is `name`.
///
/// # Panics
/// When the list has none.
pub fn move_to(h: &Harness, key: Key, name: &str) {
    let wanted = words(name);
    for _ in 0..40 {
        if h.focus().is_some_and(|f| f.name == wanted) {
            return;
        }
        h.key(key);
    }
    panic!("no row {wanted}; the keyboard is on {:?}", h.focus());
}

pub fn on(h: &Harness) -> String {
    h.focus().map_or_else(|| "nothing".into(), |f| f.name)
}

/// The calls whose names are in `names`, of what the interface asked.
pub fn heard(h: &Harness, names: &[&str]) -> Vec<String> {
    h.heard()
        .into_iter()
        .filter(|call| {
            names
                .iter()
                .any(|n| call.strip_prefix(n).is_some_and(|r| r.starts_with('(')))
        })
        .collect()
}

pub fn menu(entries: &[MenuEntry]) -> ModelRc<MenuEntry> {
    ModelRc::new(VecModel::from(entries.to_vec()))
}

/// What a person's menu holds (`app_core::menu::user_menu`).
pub fn person_menu() -> ModelRc<MenuEntry> {
    menu(&[
        MenuEntry {
            slider: true,
            ..entry(0, "Volume")
        },
        entry(1, "Message"),
        entry(2, "Mute for me"),
        entry(3, "Show profile"),
        entry(4, "Moderate…"),
    ])
}

/// What a message of ours has.
pub fn message_menu() -> ModelRc<MenuEntry> {
    menu(&[entry(10, "Copy"), entry(11, "Edit"), entry(12, "Delete")])
}

/// Opens and closes what `crates/frontend` opens and closes when it is
/// asked, and gives the keyboard back as it does
/// (`MainWindow.focus-composer`). The calls it takes are not in
/// `Harness::heard`.
pub fn host(h: &Harness) {
    let logic = h.ui.global::<Logic>();
    // The window, and what to do with it when it calls.
    let with = |act: fn(&MainWindow)| {
        let ui = h.ui.as_weak();
        move || act(&ui.unwrap())
    };
    fn s(ui: &MainWindow) -> State<'_> {
        ui.global::<State>()
    }
    fn open_person_menu(ui: &MainWindow) {
        s(ui).set_menu_entries(person_menu());
        s(ui).set_menu_has_person(true);
        s(ui).set_menu_person(person(2, "Ana", 1));
        s(ui).set_menu_open(true);
    }
    fn close_menu(ui: &MainWindow) {
        s(ui).set_menu_open(false);
        ui.invoke_focus_composer();
    }

    logic.on_open_settings(with(|ui| s(ui).set_settings_open(true)));
    h.ui.global::<SettingsLogic>().on_close(with(|ui| {
        s(ui).set_settings_open(false);
        ui.invoke_focus_composer();
    }));
    logic.on_admin_open(with(|ui| s(ui).set_admin_open(true)));
    h.ui.global::<AdminLogic>().on_close(with(|ui| {
        s(ui).set_admin_open(false);
        ui.invoke_focus_composer();
    }));

    let ui = h.ui.as_weak();
    logic.on_roster_activated(move |i, _, _| {
        let ui = ui.unwrap();
        let row = s(&ui).get_users().row_data(i as usize).expect("a row");
        if !row.is_channel && !row.is_us {
            open_person_menu(&ui);
        }
    });
    let open = with(open_person_menu);
    logic.on_user_context(move |_, _, _| open());
    let open = with(open_person_menu);
    logic.on_tile_context(move |_, _, _| open());
    let open = with(open_person_menu);
    h.ui.global::<AdminLogic>()
        .on_user_actions(move |_, _, _, _| open());
    let open = with(|ui| {
        s(ui).set_menu_entries(message_menu());
        s(ui).set_menu_has_person(false);
        s(ui).set_menu_open(true);
    });
    logic.on_row_context(move |_, _, _, _, _| open());

    logic.on_menu_closed(with(close_menu));
    let ui = h.ui.as_weak();
    logic.on_menu_activated(move |id| {
        let ui = ui.unwrap();
        close_menu(&ui);
        match id {
            // Message: to the conversation.
            1 => {
                s(&ui).set_pane(Pane::Messages);
                s(&ui).set_active_dm(0);
                s(&ui).set_narrow_chat_open(true);
                ui.invoke_focus_composer();
            }
            3 => {
                s(&ui).set_profile_who(person(2, "Ana", 1));
                s(&ui).set_profile_entries(menu(&[entry(0, "Block"), entry(1, "Report")]));
                s(&ui).set_profile_open(true);
            }
            4 => {
                s(&ui).set_staff_title("Ana".into());
                s(&ui).set_staff_who(person(2, "Ana", 1));
                s(&ui).set_staff_entries(menu(&[entry(0, "Mute voice"), entry(1, "Kick…")]));
                s(&ui).set_staff_open(true);
            }
            11 => {
                s(&ui).set_editing(true);
                s(&ui).set_draft("Starting the room now.".into());
                ui.invoke_focus_composer();
            }
            12 => {
                s(&ui).set_confirm_title("Delete this message?".into());
                s(&ui).set_confirm_label("Delete message".into());
                s(&ui).set_confirm_grave(true);
                s(&ui).set_confirm_open(true);
            }
            _ => {}
        }
    });
    logic.on_edit_cancel(with(|ui| {
        s(ui).set_editing(false);
        s(ui).set_draft("".into());
        ui.invoke_focus_composer();
    }));

    logic.on_profile_closed(with(|ui| {
        s(ui).set_profile_open(false);
        ui.invoke_focus_composer();
    }));
    logic.on_staff_closed(with(|ui| {
        s(ui).set_staff_open(false);
        ui.invoke_focus_composer();
    }));
    let ui = h.ui.as_weak();
    logic.on_staff_picked(move |_| {
        let ui = ui.unwrap();
        s(&ui).set_staff_open(false);
        ui.invoke_focus_composer();
        s(&ui).set_moderation_title("Kick Ana?".into());
        s(&ui).set_moderation_confirm_label("Kick Ana".into());
        s(&ui).set_moderation_open(true);
    });
    logic.on_moderation_cancel(with(|ui| {
        s(ui).set_moderation_open(false);
        ui.invoke_focus_composer();
    }));

    logic.on_clear_chat(with(|ui| {
        s(ui).set_confirm_title("Clear the chat?".into());
        s(ui).set_confirm_label("Clear".into());
        s(ui).set_confirm_open(true);
    }));
    h.ui.global::<SettingsLogic>()
        .on_identity_regenerate(with(|ui| {
            s(ui).set_confirm_title("Make a new key?".into());
            s(ui).set_confirm_label("Make a new key".into());
            s(ui).set_confirm_open(true);
        }));
    logic.on_confirm_cancel(with(|ui| {
        s(ui).set_confirm_open(false);
        ui.invoke_focus_composer();
    }));

    logic.on_channel_create(with(|ui| {
        s(ui).set_channel_dialog_title("New channel".into());
        s(ui).set_channel_dialog_open(true);
    }));
    logic.on_channel_dialog_cancel(with(|ui| {
        s(ui).set_channel_dialog_open(false);
        ui.invoke_focus_composer();
    }));
    logic.on_invite_create(with(|ui| {
        s(ui).set_invite_role_options(strings(&["Guest", "Member"]));
        s(ui).set_invite_expiry_options(strings(&["1 hour", "1 day"]));
        s(ui).set_invite_uses_options(strings(&["1 use", "Unlimited"]));
        s(ui).set_invite_dialog_open(true);
    }));
    logic.on_invite_dialog_cancel(with(|ui| {
        s(ui).set_invite_dialog_open(false);
        ui.invoke_focus_composer();
    }));

    logic.on_attach_image(with(|ui| {
        s(ui).set_preview_image(picture());
        s(ui).set_preview_open(true);
    }));
    logic.on_preview_cancel(with(|ui| {
        s(ui).set_preview_open(false);
        ui.invoke_focus_composer();
    }));
    let ui = h.ui.as_weak();
    logic.on_row_open_image(move |_| {
        let ui = ui.unwrap();
        s(&ui).set_viewer_image(picture());
        s(&ui).set_viewer_open(true);
    });
    logic.on_viewer_close(with(|ui| s(ui).set_viewer_open(false)));

    logic.on_toggle_share(with(|ui| {
        s(ui).set_monitors(strings(&["Built-in", "Beside it"]));
        s(ui).set_qualities(strings(&["1080p, 30 fps", "1080p, 60 fps"]));
        ui.invoke_open_share_dialog();
    }));
    logic.on_dialog_closed(with(|ui| ui.invoke_focus_composer()));
}
