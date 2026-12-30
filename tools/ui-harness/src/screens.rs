//! Every screen of the app, with the data to fill it: what the host
//! would have pushed. Names are the PNGs' names.

use slint::{ComponentHandle, Global, Image, ModelRc, SharedString, VecModel};

use crate::{
    AdminAuditRow, AdminBlobRow, AdminChannelRow, AdminInviteRow, AdminReportRow,
    AdminRestrictionRow, AdminRoleRow, AdminState, AdminUserRow, BlockedRow, ChatRow, DmRow,
    EmojiRow, Grade, Harness, KeybindRow, LicenseRow, MainWindow, MenuEntry, ModAction, Pane,
    Phase, ServerRow, SettingsState, StageTile, State, ToastKind, UserRow, DESKTOP, PHONE,
};

/// Where a screen exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hosts {
    Every,
    /// A window of its own, or a thing a phone cannot do.
    Desktop,
    /// A page over the window: the desktop opens a second window.
    Phone,
}

/// One screen: its name, and how to get a fresh window onto it.
pub struct Screen {
    pub name: &'static str,
    pub hosts: Hosts,
    pub open: fn(&Harness),
}

impl Screen {
    /// The entries of [`crate::SIZES`] it exists at.
    pub fn sizes(&self) -> impl Iterator<Item = (u32, u32)> + use<> {
        let hosts = self.hosts;
        [
            (DESKTOP, hosts != Hosts::Phone),
            (PHONE, hosts != Hosts::Desktop),
        ]
        .into_iter()
        .filter_map(|(size, there)| there.then_some(size))
    }
}

macro_rules! screens {
    ($($name:literal $(in $hosts:ident)? => $open:expr,)*) => {
        /// Every screen, in the order a person meets them.
        pub const SCREENS: &[Screen] = &[$(Screen {
            name: $name,
            hosts: screens!(@hosts $($hosts)?),
            open: $open,
        },)*];
    };
    (@hosts) => { Hosts::Every };
    (@hosts $hosts:ident) => { Hosts::$hosts };
}

screens! {
    "splash" => |h| state(h).set_phase(Phase::Splash),
    "update-prompt" => |h| {
        let s = state(h);
        s.set_phase(Phase::UpdatePrompt);
        s.set_update_heading("Baucord 2.0.1 is available".into());
        s.set_update_body("You have 2.0.0.".into());
    },
    "connect" => connect,
    "connect-invite" => |h| {
        connect(h);
        let s = state(h);
        s.set_invite_prompt(true);
        s.set_invite_prompt_text("This server needs an invite.".into());
        s.set_device_warning("Not connected: USB microphone".into());
    },
    "channels" => connected,
    // While the pointer is on the line that says how the link is.
    "link-details" in Desktop => |h| {
        connected(h);
        h.settle();
        h.ui.window().dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: h.middle_of("LinkLine::root"),
        });
    },
    "chat" => chat,
    "activity" => |h| {
        chat(h);
        let s = state(h);
        s.set_activity_open(true);
        s.set_chat(model(vec![system(1, "20:58  Ana joined Lounge"), system(2, "21:03  Leo started sharing")]));
    },
    "channel-view" => |h| {
        connected(h);
        let s = state(h);
        s.set_pane(Pane::Call);
        s.set_pane_open(true);
    },
    "messages" => |h| {
        connected(h);
        let s = state(h);
        s.set_pane(Pane::Messages);
        s.set_pane_open(true);
    },
    "direct-message" => |h| {
        connected(h);
        let s = state(h);
        s.set_pane(Pane::Messages);
        s.set_pane_open(true);
        s.set_active_dm(0);
        s.set_conv_name("Ana".into());
        s.set_narrow_chat_open(true);
    },
    "toast" => |h| {
        chat(h);
        let s = state(h);
        s.set_toast_kind(ToastKind::Warning);
        s.set_error_text("Slow down. Try again in 4 seconds.".into());
    },
    "menu" => |h| {
        connected(h);
        let s = state(h);
        s.set_menu_has_person(true);
        s.set_menu_person(person(2, "Ana", 1));
        s.set_menu_entries(model(vec![
            entry(0, "Message"),
            MenuEntry { slider: true, ..entry(1, "Volume") },
            MenuEntry { separator: true, ..entry(2, "Mute for me") },
            MenuEntry { separator: true, danger: true, ..entry(3, "Kick…") },
        ]));
        s.set_menu_x(120.0);
        s.set_menu_y(160.0);
        s.set_menu_open(true);
    },
    "profile" => |h| {
        connected(h);
        let s = state(h);
        s.set_profile_who(person(2, "Ana", 1));
        s.set_profile_entries(model(vec![entry(0, "Message"), entry(1, "Block")]));
        s.set_card_x(400.0);
        s.set_card_y(160.0);
        s.set_profile_open(true);
    },
    "dialog-staff" => |h| {
        connected(h);
        let s = state(h);
        s.set_staff_who(person(3, "Leo", 1));
        s.set_staff_title("Leo".into());
        s.set_staff_entries(model(vec![entry(0, "Mute voice"), MenuEntry { danger: true, ..entry(1, "Ban…") }]));
        s.set_staff_channels(strings(&["Lounge", "Studio"]));
        s.set_staff_channel(0);
        s.set_staff_roles(strings(&["guest", "member"]));
        s.set_staff_role(1);
        s.set_staff_open(true);
    },
    "dialog-share" in Desktop => |h| {
        connected(h);
        state(h).set_monitors(strings(&["Built-in: 2560×1440 (primary)"]));
        state(h).set_qualities(strings(&["1080p, 30 fps"]));
        h.ui.invoke_open_share_dialog();
    },
    "dialog-channel-password" => |h| {
        connected(h);
        let s = state(h);
        s.set_channel_prompt_title("Join Studio".into());
        s.set_channel_prompt_open(true);
    },
    "dialog-invite" => invite,
    "dialog-invite-code" => |h| {
        invite(h);
        state(h).set_invite_dialog_code("K7Q4-MX2P".into());
        state(h).set_invite_dialog_summary("Guest, expires in 1 day, unlimited uses".into());
    },
    "dialog-channel" => |h| {
        connected(h);
        let s = state(h);
        s.set_channel_dialog_title("New channel".into());
        s.set_channel_dialog_open(true);
    },
    "dialog-confirm" => |h| {
        connected(h);
        let s = state(h);
        s.set_confirm_title("Delete this message?".into());
        s.set_confirm_body("It goes for everyone.".into());
        s.set_confirm_label("Delete message".into());
        s.set_confirm_cancel("Keep it".into());
        s.set_confirm_grave(true);
        s.set_confirm_open(true);
    },
    "dialog-quit" in Desktop => |h| {
        connected(h);
        let s = state(h);
        s.set_confirm_title("Quit Baucord?".into());
        s.set_confirm_body("You leave the call in Lounge.".into());
        s.set_confirm_label("Quit".into());
        s.set_confirm_cancel("Stay".into());
        s.set_confirm_open(true);
    },
    "dialog-moderation" => |h| {
        connected(h);
        let s = state(h);
        s.set_moderation_action(ModAction::Ban);
        s.set_moderation_title("Ban Leo?".into());
        s.set_moderation_hint("Leo is removed and cannot come back until then.".into());
        s.set_moderation_confirm_label("Ban Leo".into());
        s.set_moderation_durations(strings(&["1 hour", "1 day", "Forever"]));
        s.set_moderation_open(true);
    },
    "dialog-report" => |h| {
        connected(h);
        let s = state(h);
        s.set_report_title("Report this message".into());
        s.set_report_excerpt("The reported words, quoted.".into());
        s.set_report_reasons(strings(&["Spam", "Harassment", "Something else"]));
        s.set_report_open(true);
    },
    "dialog-picture" => |h| {
        connected(h);
        let s = state(h);
        s.set_preview_image(picture());
        s.set_preview_caption("320×200 — 12 KB".into());
        s.set_preview_open(true);
    },
    "picture-viewer" => |h| {
        connected(h);
        let s = state(h);
        s.set_viewer_image(picture());
        s.set_viewer_heading("Ana, 21:04".into());
        s.set_viewer_has_prev(true);
        s.set_viewer_open(true);
    },
    "stream-window" in Desktop => |h| {
        let viewer = h.open_viewer();
        viewer.set_peer_name("Leo".into());
        viewer.set_window_title("Leo's screen".into());
        viewer.set_frame(picture());
        viewer.set_camera_frame(picture());
        viewer.set_camera_on(true);
        viewer.set_self_camera_available(true);
    },
    "stream" in Phone => |h| {
        connected(h);
        let s = state(h);
        s.set_watch_peer_name("Leo".into());
        s.set_watch_frame(picture());
        s.set_watch_camera_frame(picture());
        s.set_watch_camera_on(true);
        s.set_watch_open(true);
    },
    "settings-list" => |h| {
        connected(h);
        settings_data(h);
        state(h).set_settings_open(true);
    },
    "settings-profile" => |h| settings(h, 0),
    "settings-general" => |h| settings(h, 1),
    "settings-audio" => |h| settings(h, 2),
    "settings-sounds" => |h| settings(h, 3),
    // A phone has no shortcuts and no screen to share.
    "settings-keyboard" in Desktop => |h| settings(h, 4),
    "settings-servers" => |h| settings(h, 5),
    "settings-credits" => |h| settings(h, 6),
    "settings-about" => |h| settings(h, 7),
    "settings-debug" => |h| settings(h, 8),
    "settings-licenses" => |h| settings(h, 9),
    "settings-stream" in Desktop => |h| settings(h, 10),
    "settings-camera" => |h| settings(h, 11),
    "settings-appearance" => |h| settings(h, 12),
    // Before there is a server, with the first view behind it.
    "settings-from-connect" => |h| {
        connect(h);
        settings_data(h);
        let s = state(h);
        s.set_settings_section_open(true);
        s.set_settings_open(true);
    },
    "admin-list" => |h| {
        connected(h);
        admin_data(h);
        state(h).set_admin_open(true);
    },
    "admin-users" => |h| admin(h, 0),
    "admin-roles" => |h| admin(h, 1),
    "admin-role-editor" => |h| {
        admin(h, 1);
        let a = h.ui.global::<AdminState>();
        a.set_role_edit_id(2);
        a.set_role_edit_name("member".into());
        a.set_role_edit_open(true);
    },
    "admin-restrictions" => |h| admin(h, 2),
    "admin-invites" => |h| admin(h, 3),
    "admin-channels" => |h| admin(h, 4),
    "admin-files" => |h| admin(h, 5),
    "admin-audit" => |h| admin(h, 6),
    "admin-server" => |h| admin(h, 7),
    "admin-reports" => |h| admin(h, 8),
    "admin-confirm" => |h| {
        admin(h, 0);
        let s = state(h);
        s.set_moderation_action(ModAction::Kick);
        s.set_moderation_title("Kick Leo?".into());
        s.set_moderation_hint("They can connect again at once.".into());
        s.set_moderation_confirm_label("Kick Leo".into());
        s.set_moderation_open(true);
    },
}

/// The screen called `name`.
///
/// # Panics
/// When there is none.
#[must_use]
pub fn screen(name: &str) -> &'static Screen {
    SCREENS
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no screen is called {name}"))
}

fn state(h: &Harness) -> State<'_> {
    h.ui.global::<State>()
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

#[must_use]
pub fn strings(items: &[&str]) -> ModelRc<SharedString> {
    model(items.iter().map(|&s| s.into()).collect())
}

/// A gradient: something to see where a picture goes.
#[must_use]
pub fn picture() -> Image {
    let (width, height) = (320u16, 200u16);
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(width.into(), height.into());
    for (i, p) in pixels.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i % usize::from(width), i / usize::from(width));
        *p = slint::Rgb8Pixel::new((x * 255 / 320) as u8, (y * 255 / 200) as u8, 140);
    }
    Image::from_rgb8(pixels)
}

fn connect(h: &Harness) {
    let s = state(h);
    s.set_phase(Phase::Connect);
    s.set_nickname("maru".into());
    s.set_server_names(strings(&["Home"]));
}

fn channel(id: i32, name: &str, members: &str) -> UserRow {
    UserRow {
        is_channel: true,
        channel_id: id,
        name: name.into(),
        member_label: members.into(),
        ..Default::default()
    }
}

#[must_use]
pub fn person(id: i32, name: &str, channel_id: i32) -> UserRow {
    UserRow {
        client_id_lo: id,
        name: name.into(),
        initial: name[..1].into(),
        channel_id,
        volume_pct: 100,
        role: 2,
        role_label: "Member".into(),
        level_label: "Level 3".into(),
        xp_pct: 40,
        tile_tint: slint::Color::from_rgb_u8(0x3B, 0x6E, 0x8F),
        ..Default::default()
    }
}

fn message(id: i32, user: &str, body: &str) -> ChatRow {
    ChatRow {
        row_id: id,
        msg_id_lo: id,
        ts: "21:04".into(),
        user: user.into(),
        initial: user[..1].into(),
        body: body.into(),
        tile_tint: slint::Color::from_rgb_u8(0x3B, 0x6E, 0x8F),
        ..Default::default()
    }
}

fn system(id: i32, body: &str) -> ChatRow {
    ChatRow {
        kind: 1,
        row_id: id,
        body: body.into(),
        ..Default::default()
    }
}

#[must_use]
pub fn entry(id: i32, label: &str) -> MenuEntry {
    MenuEntry {
        id,
        label: label.into(),
        enabled: true,
        ..Default::default()
    }
}

/// The chat at every width: a phone shows it alone.
fn chat(h: &Harness) {
    connected(h);
    state(h).set_pane_open(true);
}

/// In a room with two others, a conversation behind.
fn connected(h: &Harness) {
    let s = state(h);
    s.set_phase(Phase::Main);
    s.set_server_name("Home".into());
    s.set_greeting("Welcome home.".into());
    s.set_users_count_label("3 online".into());
    s.set_link_line("Good, 18 ms".into());
    s.set_link_grade(Grade::Good);
    s.set_link_rtt("18 ms".into());
    s.set_link_audio("42 ms".into());
    s.set_link_rates("Down 38, up 36 kbit/s".into());
    s.set_link_cpu("1.2%".into());
    s.set_link_memory("84 MB".into());
    s.set_perm_panel(true);
    s.set_perm_create_channels(true);
    s.set_perm_create_invites(true);
    s.set_in_call(true);
    s.set_users(model(vec![
        UserRow {
            is_our_channel: true,
            timer_label: "00:12:31".into(),
            ..channel(1, "Lounge", "3")
        },
        UserRow {
            is_us: true,
            role: 4,
            role_label: "Admin".into(),
            ..person(1, "Maru", 1)
        },
        UserRow {
            speaking: true,
            ..person(2, "Ana", 1)
        },
        UserRow {
            self_muted: true,
            sharing: true,
            ..person(3, "Leo", 1)
        },
        UserRow {
            locked: true,
            ..channel(2, "Studio", "0/8")
        },
    ]));
    s.set_chat(model(vec![
        ChatRow {
            kind: 4,
            row_id: 1,
            body: "Today".into(),
            ..Default::default()
        },
        message(2, "Ana", "Anyone up for a game tonight?"),
        ChatRow {
            own: true,
            ..message(3, "Maru", "In ten minutes, yes.")
        },
        ChatRow {
            continuation: true,
            own: true,
            ..message(4, "Maru", "Starting the room now.")
        },
        ChatRow {
            kind: 3,
            ..message(5, "Leo", "cargo run --release")
        },
        ChatRow {
            kind: 5,
            file_kind: "PDF".into(),
            file_meta: "1.2 MB".into(),
            ..message(6, "Ana", "notes.pdf")
        },
        ChatRow {
            kind: 5,
            file_kind: "PDF".into(),
            file_meta: "1.2 MB".into(),
            file_saved: true,
            ..message(7, "Leo", "map.pdf")
        },
        ChatRow {
            kind: 2,
            img_w: 120.0,
            img_h: 60.0,
            ..message(8, "Ana", "Picture")
        },
        message(9, "Leo", &"A line of a long message.\n".repeat(16)),
    ]));
    let dm = |name: &str, preview: &str, unread: i32| DmRow {
        name: name.into(),
        initial: name[..1].into(),
        preview: preview.into(),
        when: "21:02".into(),
        unread,
        online: true,
        tile_tint: slint::Color::from_rgb_u8(0x3B, 0x6E, 0x8F),
        ..Default::default()
    };
    s.set_dms(model(vec![
        dm("Ana", "See you there", 0),
        dm("Leo", "You: thanks", 2),
    ]));
    s.set_inbox(model(vec![0, 1]));
    s.set_dm_unread_total(2);
    s.set_emoji(model(vec![
        EmojiRow {
            glyph: ":)".into(),
            code: ":smile:".into(),
        },
        EmojiRow {
            glyph: ":(".into(),
            code: ":sad:".into(),
        },
    ]));
    s.set_stage_name("Lounge".into());
    s.set_stage_timer("00:12:31".into());
    s.set_stage_channel(1);
    let tile = |index: i32, name: &str| StageTile {
        index,
        name: name.into(),
        initial: name[..1].into(),
        xp_pct: 40,
        level_short: "Lv 3".into(),
        role: 2,
        tile_tint: slint::Color::from_rgb_u8(0x3B, 0x6E, 0x8F),
        ..Default::default()
    };
    s.set_stage_tiles(model(vec![tile(1, "Maru"), tile(2, "Ana"), tile(3, "Leo")]));
    s.set_stage_frames(model(vec![Image::default(); 3]));
}

fn invite(h: &Harness) {
    connected(h);
    let s = state(h);
    s.set_invite_role_options(strings(&["Guest", "Member"]));
    s.set_invite_expiry_options(strings(&["1 hour", "1 day"]));
    s.set_invite_uses_options(strings(&["1 use", "Unlimited"]));
    s.set_invite_dialog_uses(1);
    s.set_invite_dialog_open(true);
}

/// Settings on section `tab` (`settingsui::TAB_*`).
pub fn settings(h: &Harness, tab: i32) {
    connected(h);
    settings_data(h);
    let s = state(h);
    s.set_settings_tab(tab);
    s.set_settings_section_open(true);
    s.set_settings_open(true);
}

/// The admin panel on `tab` (`adminui::TAB_*`).
pub fn admin(h: &Harness, tab: i32) {
    connected(h);
    admin_data(h);
    let s = state(h);
    s.set_admin_tab(tab);
    s.set_admin_section_open(true);
    s.set_admin_open(true);
}

fn settings_data(h: &Harness) {
    let s = global::<SettingsState>(h);
    s.set_nickname("maru".into());
    s.set_initial("M".into());
    s.set_connected(true);
    s.set_role_line("On Home: Admin, level 3".into());
    s.set_name_styles(strings(&["Normal", "Bold", "Italic"]));
    s.set_languages(strings(&["System", "English"]));
    s.set_text_sizes(strings(&["Small", "Default"]));
    s.set_themes(strings(&["Graphite", "Black"]));
    s.set_highlights(strings(&["Graphite", "Cobalt", "Violet", "Cyan"]));
    s.set_config_line("Settings file: settings.json".into());
    s.set_name_colors(model(vec![
        slint::Color::from_rgb_u8(0xE0, 0x6C, 0x75),
        slint::Color::from_rgb_u8(0x61, 0xAF, 0xEF),
    ]));
    s.set_name_color_names(strings(&["Red", "Blue"]));
    s.set_safety(true);
    s.set_blocked(model(vec![BlockedRow {
        user_id: "09".into(),
        name: "Pat".into(),
    }]));
    s.set_account_server("Home".into());
    s.set_log_levels(strings(&["Errors only", "Warnings", "Info"]));
    s.set_image_sizes(strings(&["512 KB"]));
    s.set_servers(model(vec![ServerRow {
        name: "Home".into(),
        address: "203.0.113.7:5000".into(),
        is_default: true,
    }]));
    s.set_server_name("Home".into());
    s.set_server_ip("203.0.113.7".into());
    s.set_server_port("5000".into());
    s.set_input_devices(strings(&["System default"]));
    s.set_output_devices(strings(&["System default"]));
    s.set_sensitivity_line("Sensitivity: 2%".into());
    s.set_test_hint("Hear yourself for a few seconds.".into());
    s.set_transmission_modes(strings(&["Voice activity", "Push to talk"]));
    s.set_aec_modes(strings(&["Automatic", "Always", "Off"]));
    s.set_stream_resolutions(strings(&["720p", "1080p"]));
    s.set_stream_frame_rates(strings(&["30", "60"]));
    s.set_stream_encoders(strings(&["Automatic"]));
    s.set_camera_supported(true);
    s.set_cameras(strings(&["First camera"]));
    s.set_camera_qualities(strings(&["720p (default)"]));
    s.set_keybinds(model(vec![KeybindRow {
        action_label: "Mute".into(),
        bind: "Ctrl+Shift+M".into(),
        recording: false,
    }]));
    s.set_log_file_available(true);
    s.set_log_file_line("Log file: baucord.log (12 KB)".into());
    s.set_log_tail("21:04 INFO connected".into());
    s.set_about_head("baucord 2.0.0".into());
    s.set_licenses(model(vec![
        LicenseRow {
            kind: 0,
            text: "Rust crates".into(),
            ..Default::default()
        },
        LicenseRow {
            kind: 1,
            text: "log 0.4".into(),
            detail: "MIT".into(),
            entry: 1,
            open: false,
        },
    ]));
}

fn admin_data(h: &Harness) {
    let a = global::<AdminState>(h);
    let user = |id: &str, name: &str, role_index: i32, online: bool| AdminUserRow {
        user_id: id.into(),
        name: name.into(),
        roles: "member".into(),
        online,
        last_seen: if online { "now" } else { "2 days ago" }.into(),
        role_index,
        actions_name: format!("Actions for {name}").into(),
        role_name: format!("Role of {name}").into(),
    };
    a.set_role_names(strings(&["guest", "member", "admin"]));
    a.set_users(model(vec![
        user("01", "Maru", 2, true),
        user("02", "Leo", 1, false),
    ]));
    let role = |id: i32, name: &str| AdminRoleRow {
        id,
        name: name.into(),
        standing: "above guests".into(),
        builtin: true,
        permissions: "join, speak, text".into(),
        holders: "2 people".into(),
        ..Default::default()
    };
    a.set_roles(model(vec![
        role(1, "guest"),
        AdminRoleRow {
            builtin: false,
            ..role(2, "member")
        },
    ]));
    a.set_role_icons(strings(&["star", "wrench"]));
    a.set_role_icon_names(strings(&["Star", "Wrench"]));
    a.set_role_colors(model(vec![slint::Color::from_rgb_u8(0xE0, 0x6C, 0x75)]));
    a.set_role_color_names(strings(&["Red"]));
    a.set_perm_names(strings(&["join", "speak", "text"]));
    a.set_perm_on(model(vec![true, true, false]));
    a.set_restrictions(model(vec![AdminRestrictionRow {
        id: 4,
        kind: "ban".into(),
        who: "Pat".into(),
        until: "forever".into(),
        note: "Spam · by Maru".into(),
        can_lift: true,
    }]));
    a.set_invites(model(vec![AdminInviteRow {
        code: "K7Q4-MX2P".into(),
        role: "guest".into(),
        expiry: "in 1 day".into(),
        uses: "0 / 5".into(),
        revoked: false,
    }]));
    a.set_channels(model(vec![
        AdminChannelRow {
            id: 2,
            name: "Studio".into(),
            members: "nobody".into(),
            owner: "Ana".into(),
            config_owned: false,
        },
        AdminChannelRow {
            id: 1,
            name: "Lounge".into(),
            members: "3 people".into(),
            owner: "".into(),
            config_owned: true,
        },
    ]));
    a.set_blobs(model(vec![AdminBlobRow {
        blob_hex: "00".into(),
        name: "notes.pdf".into(),
        kind: "PDF".into(),
        size: "1.2 MB".into(),
        by: "Ana".into(),
        when: "2 days ago".into(),
        refs: "in 1 message".into(),
    }]));
    a.set_storage_line("1.2 MB of 20 GB stored".into());
    a.set_storage_frac(0.1);
    a.set_audit(model(vec![AdminAuditRow {
        when: "21:04".into(),
        actor: "Maru".into(),
        action: "kicked".into(),
        target: "Leo".into(),
        detail: "".into(),
    }]));
    a.set_reports(model(vec![AdminReportRow {
        id: 1,
        when: "21:04".into(),
        by: "Reported by Ana".into(),
        target_id: "05".into(),
        target: "Pat".into(),
        what: "A message in General".into(),
        reason: "Spam".into(),
        excerpt: "Buy now".into(),
        msg_deletable: true,
        ..Default::default()
    }]));
    a.set_stat_version("baucord 2.0.0".into());
    a.set_stat_uptime("3 days".into());
    a.set_stat_online("3".into());
}

fn global<'a, G: Global<'a, MainWindow>>(h: &'a Harness) -> G {
    h.ui.global::<G>()
}
