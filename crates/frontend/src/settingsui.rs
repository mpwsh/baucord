// settingsui.rs — the Settings page: populate, wire, and the two live
// loops (the level meters, keybind capture).

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use app_core::chat::human_size;
use app_core::logfile;
use app_core::meter::{Meter, Run as MeterRun};
use client::config::{build_bind_string, BindableAction, Highlight, ServerEntry, Settings, Theme};
use client::network::{NetworkControl, LOG_UPLOAD_MIN_INTERVAL};
use client::protocol::MAX_LOG_UPLOAD_BYTES;
use client::voice::VoiceControl;
use i18n::t;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use ui::{
    BlockedRow, KeybindRow, LicenseRow, MainWindow, ServerRow, SettingsField, SettingsLogic,
    SettingsState, State,
};

use crate::app::{self, AppState, Confirm, Question};

/// The Settings page: the main window's `SettingsPanel`, shown while
/// `State.settings-open` on every host (ANDROID-SPEC.md D22, D71).
/// Everything in this module reaches the `SettingsState` /
/// `SettingsLogic` globals through here.
#[derive(Clone, Copy)]
pub(crate) struct SettingsSurface<'a>(&'a MainWindow);

impl<'a> SettingsSurface<'a> {
    fn state(self) -> SettingsState<'a> {
        self.0.global::<SettingsState>()
    }

    fn logic(self) -> SettingsLogic<'a> {
        self.0.global::<SettingsLogic>()
    }

    /// Select a nav tab (`TAB_*`).
    pub(crate) fn set_tab(self, tab: i32) {
        let s = self.0.global::<State>();
        s.set_settings_tab(tab);
        // Asked for a tab (the connect view's pencil): the narrow page
        // goes straight to that section (D28).
        s.set_settings_section_open(true);
    }

    /// Whether anyone can see it: the page open, in a window that is on
    /// screen.
    fn showing(self) -> bool {
        self.0.global::<State>().get_settings_open() && app::window_on_screen(self.0)
    }

    /// The selected nav tab (`TAB_*`).
    fn tab(self) -> i32 {
        self.0.global::<State>().get_settings_tab()
    }

    /// Whether the selected tab's contents are what shows. The narrow
    /// page (D28) is either its section list or one section: the tab
    /// stays selected behind the list.
    fn section_showing(self) -> bool {
        !self.0.get_narrow() || self.0.global::<State>().get_settings_section_open()
    }

    fn show(self) {
        let s = self.0.global::<State>();
        // The narrow page opens on its section list (D28).
        s.set_settings_section_open(false);
        s.set_settings_open(true);
    }

    fn open(self) -> bool {
        self.0.global::<State>().get_settings_open()
    }

    fn hide(self) {
        self.0.global::<State>().set_settings_open(false);
        // The page held the keyboard focus: the composer takes it back
        // on the desktop; on a touch host the main screen's Back
        // handler does, or Android's Back would find none and close
        // the app.
        self.0.invoke_focus_composer();
    }
}

/// The surface to drive: always the main window's page.
pub(crate) fn surface(app: &AppState) -> SettingsSurface<'_> {
    SettingsSurface(&app.main)
}

/// What the page keeps beside the settings themselves.
#[derive(Default)]
pub(crate) struct PageState {
    /// Servers taken off the list since the app started, the last one
    /// last: Undo puts them back one by one.
    removed: Vec<RemovedServer>,
    /// What each text field was filled with, or last taken as. A field
    /// that still says it has nothing to say: what a connection changed
    /// meanwhile (a pin, a spent code) is not written over.
    filled: HashMap<Field, String>,
}

struct RemovedServer {
    index: usize,
    entry: ServerEntry,
    /// It was the default, and this one took its place. Undo gives it
    /// back only while that is still so, not over a later pick.
    stood_in: Option<String>,
}

/// The page's text fields, as Rust can keep them in a map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Nickname,
    ServerName,
    ServerIp,
    ServerPort,
    ServerInvite,
    ServerIdentity,
}

impl Field {
    const ALL: [Self; 6] = [
        Self::Nickname,
        Self::ServerName,
        Self::ServerIp,
        Self::ServerPort,
        Self::ServerInvite,
        Self::ServerIdentity,
    ];

    fn of(field: SettingsField) -> Self {
        match field {
            SettingsField::Nickname => Self::Nickname,
            SettingsField::ServerName => Self::ServerName,
            SettingsField::ServerIp => Self::ServerIp,
            SettingsField::ServerPort => Self::ServerPort,
            SettingsField::ServerInvite => Self::ServerInvite,
            SettingsField::ServerIdentity => Self::ServerIdentity,
        }
    }

    fn text(self, s: &SettingsState) -> String {
        match self {
            Self::Nickname => s.get_nickname(),
            Self::ServerName => s.get_server_name(),
            Self::ServerIp => s.get_server_ip(),
            Self::ServerPort => s.get_server_port(),
            Self::ServerInvite => s.get_server_invite_code(),
            Self::ServerIdentity => s.get_server_fingerprint(),
        }
        .trim()
        .to_string()
    }

    /// Whether a text it was once given is one the app can use. Only an
    /// address is stored when it is not.
    fn usable(self, text: &str) -> bool {
        match self {
            Self::ServerIp => ip_usable(text),
            Self::ServerPort => port_usable(text),
            _ => true,
        }
    }

    fn set_error(self, s: &SettingsState, error: &str) {
        let error = error.into();
        match self {
            Self::Nickname => s.set_nickname_error(error),
            Self::ServerName => s.set_server_name_error(error),
            Self::ServerIp => s.set_server_ip_error(error),
            Self::ServerPort => s.set_server_port_error(error),
            Self::ServerInvite => s.set_server_invite_error(error),
            Self::ServerIdentity => s.set_server_fingerprint_error(error),
        }
    }
}

/// Take what a field says into the settings. What cannot be used is
/// refused with how to fix it, and the setting stays as it was — except
/// an address, which is kept as typed: half of one is still work.
fn take(app: &mut AppState, field: Field) -> Result<(), String> {
    let text = field.text(&surface(app).state());
    if app.settings_page.filled.get(&field) == Some(&text) {
        return Ok(());
    }
    if field == Field::Nickname {
        take_nickname(app, &text)?;
    } else {
        let Some(index) = selected_server(app) else {
            return Ok(());
        };
        match field {
            Field::ServerName => {
                let taken = name_problem(&app.settings.servers, index, &text);
                if let Some(key) = taken {
                    return Err(t!(key));
                }
                // The default follows its entry's rename.
                if app.settings.servers[index].name == app.settings.server {
                    app.settings.server.clone_from(&text);
                }
                app.settings.servers[index].name.clone_from(&text);
            }
            Field::ServerIp | Field::ServerPort => {
                let s = surface(app).state();
                app.settings.servers[index].address =
                    join_address(&s.get_server_ip(), &s.get_server_port());
            }
            Field::ServerInvite => {
                if !app.settings.servers[index].set_invite_input(&text) {
                    return Err(t!("error-invite-code-malformed"));
                }
            }
            Field::ServerIdentity => {
                app.settings.servers[index].fingerprint =
                    pin_in(&text).map_err(|()| t!("server-fingerprint-error"))?;
            }
            Field::Nickname => {}
        }
        push_server_rows(app);
        app.push_connect_servers();
    }
    let usable = field.usable(&text);
    app.settings_page.filled.insert(field, text);
    app.save_soon();
    match field {
        Field::ServerIp if !usable => Err(t!("server-ip-error")),
        Field::ServerPort if !usable => Err(t!("server-port-error")),
        _ => Ok(()),
    }
}

fn take_nickname(app: &mut AppState, text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err(t!("nickname-error"));
    }
    app.settings.user.nickname = text.to_string();
    surface(app)
        .state()
        .set_initial(app_core::roster::initial_of(text).into());
    // The connect screen shows the same name.
    app.main.global::<State>().set_nickname(text.into());
    // Connected, the server renames us for everyone or says why not
    // (`nickname_refused`).
    if app.session_name().is_some_and(|current| current != text) {
        app.request_rename(text.to_string());
    }
    Ok(())
}

/// Why a server cannot be called `name`: the key of what to do instead.
/// Two of one name would not do: the default is found by it.
fn name_problem(servers: &[ServerEntry], index: usize, name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("server-name-error-empty");
    }
    servers
        .iter()
        .enumerate()
        .any(|(i, s)| i != index && s.name == name)
        .then_some("server-name-error-taken")
}

/// An address as the connection reads it: a v6 one in brackets, or not.
fn ip_usable(text: &str) -> bool {
    text.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok()
}

fn port_usable(text: &str) -> bool {
    text.parse::<u16>().is_ok_and(|port| port != 0)
}

/// The identity in a bare fingerprint or a server's whole address line
/// (`host:port#SHA256:…`); `None` for an empty field.
fn pin_in(text: &str) -> Result<Option<String>, ()> {
    let pin = text.rsplit_once('#').map_or(text, |(_, pin)| pin).trim();
    if pin.is_empty() {
        return Ok(None);
    }
    match pin.parse::<transport::Fingerprint>() {
        Ok(_) => Ok(Some(pin.to_string())),
        Err(_) => Err(()),
    }
}

/// Take every field as it stands, saying nothing about what cannot be
/// used: the page, or the app, is going, or another server is about to
/// fill them.
pub(crate) fn take_fields(app: &mut AppState) {
    if surface(app).open() {
        for field in Field::ALL {
            let _ = take(app, field);
        }
    }
}

/// The server would not have the nickname: said where it was typed, if
/// that is still on screen.
pub(crate) fn nickname_refused(app: &AppState, why: &str) {
    if surface(app).open() {
        Field::Nickname.set_error(&surface(app).state(), why);
    }
}

/// A route's name as the picker shows it: the engine's English names
/// for the built-in ones translated, a headset's own name as it is.
fn route_label(name: &str) -> String {
    match name {
        audio::route::SPEAKER => t!("audio-route-speaker"),
        audio::route::EARPIECE => t!("audio-route-earpiece"),
        audio::route::WIRED => t!("audio-route-wired"),
        other => other.to_string(),
    }
}

/// The number of the Servers tab (Profile 0, General 1, Audio 2,
/// Sounds 3, Keyboard 4, Servers 5, Credits 6, About 7, Debug 8,
/// Licenses 9, Stream 10, Camera 11, Appearance 12 — numbered as added,
/// ordered by the list): the connect view's pencil jumps here. Mirrors
/// the entries of `SettingsPanel` in settings.slint.
pub const TAB_SERVERS: i32 = 5;
/// The number of the Audio tab, whose meters the settings timer drives.
pub(crate) const TAB_AUDIO: i32 = 2;
/// The number of the Debug tab, whose log view the settings timer
/// refreshes while it shows.
const TAB_DEBUG: i32 = 8;
const TAB_LICENSES: i32 = 9;
/// The number of the Stream tab, which the encoder's error opens.
pub(crate) const TAB_STREAM: i32 = 10;
/// The number of the Camera tab (1.5), whose preview runs only while it
/// shows.
const TAB_CAMERA: i32 = 11;

/// The Debug tab's log view: this many of the last lines…
const LOG_TAIL_LINES: usize = 100;
/// …read from at most the log's last this many bytes.
const LOG_TAIL_BYTES: usize = 128 * 1024;
/// The settings timer on the Audio tab: the meters' 20 readings a
/// second, held by `app_core::meter` and set only when a bar moved; the
/// bar itself glides to each one (`widgets.slint`). At 8 a second and
/// drawn as read they stepped (first iPhone look, 2026-10-12).
const METER_TICK: Duration = Duration::from_millis(50);
/// The Audio tab's echo-cancellation line, which changes when streams
/// reopen: looked at this often, not with every meter reading.
const AEC_TICK: Duration = Duration::from_millis(250);
/// …and on every other tab, or off screen: the Debug tab's log view
/// reads the file again this often.
const IDLE_TICK: Duration = Duration::from_secs(2);

thread_local! {
    /// The Audio tab's meters are on screen: since when, and what was
    /// seen of them, for the log line when they leave.
    static METER_RUN: Cell<Option<(Instant, MeterRun)>> = const { Cell::new(None) };
    /// When this run last sent its log: the server takes one per
    /// `LOG_UPLOAD_MIN_INTERVAL`, and the network thread drops a second
    /// one silently, so the button says so instead.
    static LOG_SENT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The name-color palette (spec §7.1): sixteen colors that all pass
/// 3:1 on the chat background (#1A1D21, measured 4.9–15.5) and none
/// in the gold band (hue 38°–65°, saturation ≥ 0.35), which the server
/// reserves for admins.
pub const NAME_COLORS: [u32; 16] = [
    0x00E0_6C75, // red
    0x00FF_8A3D, // orange
    0x00F4_845F, // coral
    0x00C3_E88D, // lime
    0x007E_D321, // green
    0x002B_AC76, // emerald
    0x004E_CDC4, // teal
    0x0056_CCF2, // sky
    0x004A_9AE0, // blue
    0x0079_86CB, // indigo
    0x00B3_88FF, // violet
    0x00E0_7BE0, // orchid
    0x00FF_80AB, // pink
    0x00A3_B18A, // sage
    0x00B0_BEC5, // silver
    0x00F5_F5F5, // white
];

/// The theme's gold: on the palette only for admins, since the server
/// refuses the band to anyone else (spec §7.1).
pub const GOLD: u32 = 0x00E5_C158;

/// The Fluent keys of [`NAME_COLORS`] and [`GOLD`], in their order.
const NAME_COLOR_KEYS: [&str; NAME_COLORS.len() + 1] = [
    "color-red",
    "color-orange",
    "color-coral",
    "color-lime",
    "color-green",
    "color-emerald",
    "color-teal",
    "color-sky",
    "color-blue",
    "color-indigo",
    "color-violet",
    "color-orchid",
    "color-pink",
    "color-sage",
    "color-silver",
    "color-white",
    "color-gold",
];

/// The palette this session may pick from.
fn palette(app: &AppState) -> Vec<u32> {
    let mut colors = NAME_COLORS.to_vec();
    // The band follows the permission, not the role: a custom role
    // may hold it, and an "everything but gold" role may not.
    if client::permissions::has(app.session.permissions, client::permissions::GOLD_NAME) {
        colors.push(GOLD);
    }
    colors
}

/// The "Images you send" choices: label and budget in KB; the last
/// entry is the wire cap.
pub const IMAGE_SIZES: [(&str, u32); 5] = [
    ("512 KB", 512),
    ("1 MB", 1024),
    ("2 MB", 2048),
    ("5 MB", 5120),
    ("image-size-max", 10 * 1024),
];

/// The "Text size" choices: label key and the multiplier on every
/// font token.
pub const TEXT_SIZES: [(&str, f32); 4] = [
    ("text-size-small", 0.9),
    ("text-size-default", 1.0),
    ("text-size-large", 1.15),
    ("text-size-larger", 1.3),
];

/// The "Log level" choices: label key and the value stored in
/// `settings.json` (`logging.level`).
pub const LOG_LEVELS: [(&str, &str); 5] = [
    ("log-level-error", "error"),
    ("log-level-warn", "warn"),
    ("log-level-info", "info"),
    ("log-level-debug", "debug"),
    ("log-level-trace", "trace"),
];

/// The Stream tab's resolution choices (1.4.0): the label and the
/// preset height, each height in `Quality::ALL` once, in its order.
fn stream_resolutions() -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    for q in video::Quality::ALL {
        if !out.iter().any(|(_, h)| *h == q.height()) {
            out.push((format!("{}p", q.height()), q.height()));
        }
    }
    out
}

/// The frame rates the presets offer at `height`, in `Quality::ALL`
/// order (1440p has 30 only).
fn stream_frame_rates(height: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for q in video::Quality::ALL.iter().filter(|q| q.height() == height) {
        if !out.contains(&q.fps()) {
            out.push(q.fps());
        }
    }
    out
}

/// The preset at `height` and `fps`; at `height` and the nearest rate
/// when there is none at that pair; the default when the height is
/// not a preset's.
fn stream_quality(height: u32, fps: u32) -> video::Quality {
    let at_height = || {
        video::Quality::ALL
            .iter()
            .copied()
            .filter(|q| q.height() == height)
    };
    at_height()
        .find(|q| q.fps() == fps)
        .or_else(|| at_height().min_by_key(|q| q.fps().abs_diff(fps)))
        .unwrap_or(video::Quality::FHD30)
}

/// The saved preset; the default when the file names one this
/// version does not have.
fn saved_quality(settings: &Settings) -> video::Quality {
    video::Quality::from_key(&settings.share.quality).unwrap_or(video::Quality::FHD30)
}

/// The Stream tab's encoder labels, in `EncoderPreference::ALL` order.
fn encoder_label(preference: video::EncoderPreference) -> String {
    match preference {
        video::EncoderPreference::Auto => t!("automatic"),
        video::EncoderPreference::Hardware => t!("stream-encoder-gpu"),
        video::EncoderPreference::Software => t!("stream-encoder-cpu"),
    }
}

/// `"ip:port"` → (ip, port). Splits on the *last* colon so
/// `[::1]:5000` keeps its bracketed v6 host; no colon → all ip.
fn split_address(address: &str) -> (String, String) {
    match address.rsplit_once(':') {
        Some((ip, port)) => (ip.to_string(), port.to_string()),
        None => (address.to_string(), String::new()),
    }
}

/// (ip, port) → `"ip:port"`, degrading gracefully around blanks.
fn join_address(ip: &str, port: &str) -> String {
    let (ip, port) = (ip.trim(), port.trim());
    if port.is_empty() {
        ip.to_string()
    } else {
        format!("{ip}:{port}")
    }
}

/// The Servers tab's selected row as a usable index, if any.
fn selected_server(app: &AppState) -> Option<usize> {
    let sf = surface(app);
    let index = usize::try_from(sf.state().get_server_index()).ok()?;
    (index < app.settings.servers.len()).then_some(index)
}

/// Rebuild the Servers tab's row model from settings.
fn push_server_rows(app: &AppState) {
    let sf = surface(app);
    let default_pos = app
        .settings
        .servers
        .iter()
        .position(|e| e.name == app.settings.server)
        .unwrap_or(0);
    let rows: Vec<ServerRow> = app
        .settings
        .servers
        .iter()
        .enumerate()
        .map(|(i, e)| ServerRow {
            name: e.name.as_str().into(),
            address: e.address.as_str().into(),
            is_default: i == default_pos,
        })
        .collect();
    let s = sf.state();
    s.set_servers(ModelRc::new(VecModel::from(rows)));
    s.set_server_removed(
        app.settings_page
            .removed
            .last()
            .map(|r| t!("server-removed", "name" => r.entry.name.as_str()))
            .unwrap_or_default()
            .into(),
    );
}

/// `base`, or `base 2`, `base 3`… where a server has that name already.
fn free_name(servers: &[ServerEntry], base: &str) -> String {
    std::iter::once(base.to_string())
        .chain((2u32..).map(|n| format!("{base} {n}")))
        .find(|name| !servers.iter().any(|s| s.name == *name))
        .expect("the numbers do not run out")
}

/// `key`, and where the key before the last one is: Undo reaches one.
fn identity_line(key: &str) -> String {
    match client::config::older_client_key() {
        Some(older) => t!(
            "identity-older-kept",
            "done" => t!(key),
            "file" => older.display().to_string()
        ),
        None => t!(key),
    }
}

/// One line under the identity buttons: what just happened.
fn set_identity_status(app: &AppState, text: &str) {
    let sf = surface(app);
    sf.state().set_identity_status(text.into());
}

/// Load `avatar.png` into the preview, or clear it.
pub fn refresh_avatar(app: &mut AppState) {
    // One decode, shared by the settings preview and the rows.
    app.reload_own_avatar();
    app.update_user_list();
    app.refresh_own_rows();
    let sf = surface(app);
    let s = sf.state();
    s.set_has_avatar(app.own_avatar.is_some());
    s.set_avatar(app.own_avatar.clone().unwrap_or_default());
}

/// "On <server>: Member · Level 3", from what the session knows.
pub fn refresh_role_line(app: &AppState) {
    let sf = surface(app);
    let s = sf.state();
    s.set_connected(app.connected);
    let line = if app.connected {
        let (role, level) = app.our_role_and_level();
        let role = match role {
            app_core::roster::Role::Guest => t!("role-guest"),
            app_core::roster::Role::Member => t!("role-member"),
            app_core::roster::Role::Organizer => t!("role-organizer"),
            app_core::roster::Role::Admin => t!("role-admin"),
            app_core::roster::Role::Unknown => "…".to_string(),
        };
        if level > 0 {
            t!(
                "profile-role-line",
                "server" => app.server_name.as_str(),
                "role" => role.as_str(),
                "level" => u32::from(level)
            )
        } else {
            t!(
                "profile-role-line-no-level",
                "server" => app.server_name.as_str(),
                "role" => role.as_str()
            )
        }
    } else {
        t!("profile-not-connected")
    };
    s.set_role_line(line.into());
}

/// The Profile tab's server sections (1.2): who this account blocked
/// on the connected server, and deleting the account there. Shown only
/// while connected.
pub fn refresh_safety(app: &AppState) {
    let sf = surface(app);
    let s = sf.state();
    s.set_safety(app.connected);
    let mut rows: Vec<BlockedRow> = app
        .session
        .safety
        .blocked
        .iter()
        .map(|(user, name)| BlockedRow {
            user_id: app::hex(user).into(),
            name: name.as_str().into(),
        })
        .collect();
    rows.sort_by_key(|r| r.name.to_lowercase());
    s.set_blocked(ModelRc::new(VecModel::from(rows)));
    s.set_account_server(
        if app.connected {
            t!("account-delete-lead", "server" => app.server_name.as_str())
        } else {
            String::new()
        }
        .into(),
    );
    if !app.connected {
        s.set_account_delete_armed(false);
        s.set_account_status("".into());
    }
}

/// The line under the delete button: what the server said.
pub fn set_account_status(app: &AppState, text: &str) {
    let sf = surface(app);
    let s = sf.state();
    s.set_account_delete_armed(false);
    s.set_account_status(text.into());
}

/// The identity line: this device's user id (its key's hash) and
/// where the key file lives.
pub fn refresh_identity(app: &AppState) {
    let sf = surface(app);
    let s = sf.state();
    let id = app.client_key.as_ref().map_or_else(
        || t!("identity-missing"),
        |key| app::short_id(&key.user_id()),
    );
    s.set_identity_id(id.into());
    s.set_identity_path(
        client::config::client_key_path()
            .display()
            .to_string()
            .into(),
    );
}

/// Fill the editor fields from the selected entry.
fn fill_server_editor(app: &mut AppState) {
    let sf = surface(app);
    let s = sf.state();
    let entry = selected_server(app).and_then(|i| app.settings.servers.get(i));
    let (ip, port) = entry.map_or_else(Default::default, |e| split_address(&e.address));
    s.set_server_name(entry.map_or("", |e| e.name.as_str()).into());
    s.set_server_ip(ip.into());
    s.set_server_port(port.into());
    s.set_server_invite_code(
        entry
            .and_then(|e| e.invite_code.as_deref())
            .unwrap_or("")
            .into(),
    );
    s.set_server_fingerprint(
        entry
            .and_then(|e| e.fingerprint.as_deref())
            .unwrap_or("")
            .into(),
    );
    let mut filled = Vec::new();
    for field in Field::ALL {
        if field != Field::Nickname {
            field.set_error(&s, "");
            filled.push((field, field.text(&s)));
        }
    }
    app.settings_page.filled.extend(filled);
}

/// Refresh the Servers tab (rows + editor) after an external change —
/// the connect view's dropdown pick or an invite code used.
pub fn refresh_servers(app: &mut AppState) {
    push_server_rows(app);
    fill_server_editor(app);
}

/// Localized label for a bindable action.
fn action_label(action: BindableAction) -> String {
    match action {
        BindableAction::ToggleMute => t!("action-toggle-mute"),
        BindableAction::ToggleDeafen => t!("action-toggle-deafen"),
        BindableAction::ToggleScreenShare => t!("share-screen"),
        BindableAction::PushToTalk => t!("push-to-talk"),
    }
}

/// The sensitivity slider's descriptive line (ported thresholds).
fn format_sensitivity(threshold: f32) -> String {
    let level = if threshold <= 0.010 {
        t!("sensitivity-very-high")
    } else if threshold <= 0.020 {
        t!("sensitivity-high")
    } else if threshold <= 0.040 {
        t!("sensitivity-medium")
    } else if threshold <= 0.065 {
        t!("sensitivity-low")
    } else {
        t!("sensitivity-very-low")
    };
    t!("audio-sensitivity-line", "name" => level)
}

/// Open the Settings page where it was left.
pub fn open(app: &mut AppState) {
    open_on(app, None);
}

/// Open the Settings page, on `tab` (`TAB_*`) if one is asked for.
pub fn open_on(app: &mut AppState, tab: Option<i32>) {
    // One page at a time: the admin panel's (`adminui`) gives way.
    crate::adminui::close(app);
    populate(app);
    // What the last visit was told is not about this one. An Undo that
    // still stands keeps its line.
    let s = surface(app).state();
    s.set_debug_status("".into());
    if !s.get_identity_undo() {
        s.set_identity_status("".into());
    }
    start_meter_timer(app);

    let sf = surface(app);
    sf.show();
    if let Some(tab) = tab {
        sf.set_tab(tab);
    }
    // Reopened on the Camera tab: its lists, as a tab change gets them.
    if surface(app).tab() == TAB_CAMERA {
        refresh_cameras(app);
    }
    // Opened on the Audio tab: its microphone now, not a tick later —
    // and only once the tab asked for is the one selected, or a look
    // at the servers would open the microphone the Audio tab was left
    // with.
    sync_audio_tab(app);
}

/// Wire the page's callbacks — once, at startup (`app::run`).
pub(crate) fn wire_page(main: &MainWindow) {
    wire(SettingsSurface(main));
}

/// The page's plain switches, one row each: the `SettingsState`
/// setter, the `SettingsLogic` handler, and the field of `Settings`
/// both stand for (then what to refresh, where a change shows at
/// once). `populate` and `wire` each expand the table, so a switch
/// cannot be shown from one field and saved into another, and a new
/// one is a line here — it was a setter in one function and a closure
/// 350 lines further down.
macro_rules! switches {
    ($apply:ident) => {
        $apply! {
            set_auto_connect, on_auto_connect_changed => startup.auto_connect;
            set_start_minimized, on_start_minimized_changed => startup.start_minimized;
            set_check_updates, on_check_updates_changed => startup.check_updates;
            set_sounds_enabled, on_sounds_enabled_changed => sounds.enabled;
            set_join_leave_sounds, on_join_leave_sounds_changed => sounds.join_leave;
            set_mention_sound, on_mention_sound_changed => sounds.mention;
            set_dm_sound, on_dm_sound_changed => sounds.direct_message;
            set_share_started_sound, on_share_started_sound_changed => sounds.share_started;
            set_viewer_joined_sound, on_viewer_joined_sound_changed => sounds.viewer_joined;
            set_mute_toggle_sound, on_mute_toggle_sound_changed => sounds.mute_toggle;
            set_notify_messages, on_notify_messages_changed => notifications.messages;
            set_notify_first_join, on_notify_first_join_changed => notifications.first_join;
            set_show_timestamps, on_show_timestamps_changed => ui.show_timestamps, push_ui_prefs;
            set_compact_rows, on_compact_rows_changed => ui.compact_rows, push_ui_prefs;
            set_stream_pointer, on_stream_pointer_changed => share.pointer, apply_share_live;
            set_stream_gpu_priority, on_stream_gpu_priority_changed => share.gpu_priority, apply_share_live;
            set_camera_mirror, on_camera_mirror_changed => camera.mirror, camera_options_changed;
            set_send_telemetry, on_send_telemetry_changed => privacy.send_telemetry, apply_telemetry_pref;
        }
    };
}

/// Fill every `SettingsState` property from current settings + devices.
pub fn populate(app: &mut AppState) {
    // The page's Tr is the main window's, filled with it (`push_tr`).
    let sf = surface(app);
    let s = sf.state();
    let settings = &app.settings;

    // Language list: "System default" + native names.
    let mut langs: Vec<slint::SharedString> = vec![t!("language-system").into()];
    langs.extend(i18n::LOCALES.iter().map(|l| l.native_name.into()));
    let lang_index = settings
        .language
        .as_deref()
        .and_then(|code| i18n::LOCALES.iter().position(|l| l.code == code))
        .map_or(0, |i| i + 1);
    s.set_languages(ModelRc::new(VecModel::from(langs)));
    s.set_language_index(i32::try_from(lang_index).unwrap_or(0));
    s.set_account_delete_armed(false);
    s.set_account_status("".into());
    refresh_identity(app);
    refresh_safety(app);

    // Appearance. The theme's own highlight goes by the theme's name.
    let theme_name = |theme: Theme| match theme {
        Theme::Graphite => t!("theme-graphite"),
        Theme::Black => t!("theme-black"),
    };
    let themes: Vec<slint::SharedString> =
        Theme::ALL.iter().map(|t| theme_name(*t).into()).collect();
    s.set_themes(ModelRc::new(VecModel::from(themes)));
    let at = Theme::ALL.iter().position(|t| *t == settings.ui.theme);
    s.set_theme_index(at.and_then(|i| i32::try_from(i).ok()).unwrap_or(0));
    let highlights: Vec<slint::SharedString> = Highlight::ALL
        .iter()
        .map(|h| {
            match h {
                Highlight::Own => theme_name(settings.ui.theme),
                Highlight::Cobalt => t!("highlight-cobalt"),
                Highlight::Violet => t!("color-violet"),
                Highlight::Cyan => t!("highlight-cyan"),
            }
            .into()
        })
        .collect();
    s.set_highlights(ModelRc::new(VecModel::from(highlights)));
    let at = Highlight::ALL
        .iter()
        .position(|h| *h == settings.ui.highlight);
    s.set_highlight_index(at.and_then(|i| i32::try_from(i).ok()).unwrap_or(0));
    let sizes: Vec<slint::SharedString> = TEXT_SIZES.iter().map(|(k, _)| t!(k).into()).collect();
    s.set_text_sizes(ModelRc::new(VecModel::from(sizes)));
    let size_index = TEXT_SIZES
        .iter()
        .position(|(_, scale)| (scale - settings.ui.text_scale).abs() < 0.01)
        .unwrap_or(1);
    s.set_text_size_index(i32::try_from(size_index).unwrap_or(1));
    let levels: Vec<slint::SharedString> = LOG_LEVELS.iter().map(|(k, _)| t!(k).into()).collect();
    s.set_log_levels(ModelRc::new(VecModel::from(levels)));
    let level_index = LOG_LEVELS
        .iter()
        .position(|(_, v)| *v == settings.logging.level)
        .unwrap_or(2);
    s.set_log_level_index(i32::try_from(level_index).unwrap_or(2));
    s.set_config_line(config_line().into());
    refresh_log(app);
    // Startup / sounds / chat: the switches, each from its field.
    macro_rules! show {
        ($($set:ident, $on:ident => $($field:ident).+ $(, $then:ident)?;)*) => {
            $( s.$set(settings.$($field).+); )*
        };
    }
    switches!(show);
    s.set_tray_available(cfg!(feature = "tray"));
    s.set_notifications_available(crate::host::notifies());
    let sizes: Vec<slint::SharedString> = IMAGE_SIZES
        .iter()
        .map(|(label, _)| {
            if label.starts_with("image-size") {
                t!(label).into()
            } else {
                (*label).into()
            }
        })
        .collect();
    s.set_image_sizes(ModelRc::new(VecModel::from(sizes)));
    let size_index = IMAGE_SIZES
        .iter()
        .position(|(_, kb)| *kb >= settings.ui.image_max_kb)
        .unwrap_or(IMAGE_SIZES.len() - 1);
    s.set_image_size_index(i32::try_from(size_index).unwrap_or(0));

    // Stream (1.4.0; the tab shows on the desktop only): the share's
    // picture as two pickers, the encoder, and the platform's knob.
    // The switches came with the table above.
    let quality = saved_quality(settings);
    let resolutions = stream_resolutions();
    let labels: Vec<slint::SharedString> = resolutions
        .iter()
        .map(|(label, _)| label.as_str().into())
        .collect();
    s.set_stream_resolutions(ModelRc::new(VecModel::from(labels)));
    let resolution_index = resolutions
        .iter()
        .position(|(_, h)| *h == quality.height())
        .unwrap_or(0);
    s.set_stream_resolution_index(i32::try_from(resolution_index).unwrap_or(0));
    push_stream_frame_rates(&s, quality);
    let encoders: Vec<slint::SharedString> = video::EncoderPreference::ALL
        .iter()
        .map(|p| encoder_label(*p).into())
        .collect();
    s.set_stream_encoders(ModelRc::new(VecModel::from(encoders)));
    let encoder = video::EncoderPreference::from_key(&settings.share.encoder).unwrap_or_default();
    let encoder_index = video::EncoderPreference::ALL
        .iter()
        .position(|p| *p == encoder)
        .unwrap_or(0);
    s.set_stream_encoder_index(i32::try_from(encoder_index).unwrap_or(0));
    s.set_stream_visibility_index(i32::from(settings.share.everyone));
    s.set_stream_gpu_priority_available(video::gpu_priority::available());

    // Audio: transmission mode and the PTT key as bound. A phone has no
    // key to hold, so it gets voice activity alone.
    let modes: Vec<slint::SharedString> = if app::SINGLE_WINDOW_HOST {
        vec![t!("audio-vad").into()]
    } else {
        vec![t!("audio-vad").into(), t!("push-to-talk").into()]
    };
    s.set_transmission_modes(ModelRc::new(VecModel::from(modes)));
    s.set_transmission_index(i32::from(settings.audio.push_to_talk));
    s.set_transmission_hint(transmission_hint(settings).into());
    // macOS without the Accessibility permission: the Keyboard tab
    // says what that costs and offers the prompt.
    s.set_keybinds_need_access(!crate::hotkeys::access_granted());
    // Echo cancellation: the picker in AecMode::ALL order, and what the
    // running session got (refreshed by the meter timer).
    let aec_modes: Vec<slint::SharedString> = audio::AecMode::ALL
        .iter()
        .map(|m| aec_mode_label(*m).into())
        .collect();
    s.set_aec_modes(ModelRc::new(VecModel::from(aec_modes)));
    s.set_aec_index(i32::try_from(settings.audio.echo_cancellation.index()).unwrap_or(0));
    let report = app.voice_aec().lock().ok().and_then(|g| g.clone());
    s.set_aec_status(aec_status(report.as_ref()).into());
    s.set_aec_lowering(
        report
            .as_ref()
            .is_some_and(audio::AecReport::lowering_others),
    );

    // Profile (spec §7.1): what this device keeps.
    s.set_nickname(settings.user.nickname.as_str().into());
    s.set_initial(app_core::roster::initial_of(&settings.user.nickname).into());
    let palette = palette(app);
    let colors: Vec<slint::Color> = palette
        .iter()
        .map(|rgb| {
            let [_, r, g, b] = rgb.to_be_bytes();
            slint::Color::from_rgb_u8(r, g, b)
        })
        .collect();
    s.set_name_colors(ModelRc::new(VecModel::from(colors)));
    s.set_name_color_names(color_names());
    s.set_name_color_index(
        settings
            .profile
            .name_color
            .and_then(|c| palette.iter().position(|p| *p == c))
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
    );
    let styles: Vec<slint::SharedString> =
        ["name-style-normal", "name-style-bold", "name-style-italic"]
            .iter()
            .map(|k| t!(k).into())
            .collect();
    s.set_name_styles(ModelRc::new(VecModel::from(styles)));
    s.set_name_style_index(match settings.profile.name_style {
        client::config::NameStyle::Normal => 0,
        client::config::NameStyle::Bold => 1,
        client::config::NameStyle::Italic => 2,
    });
    // The picture was decoded at startup (and on every change).
    s.set_has_avatar(app.own_avatar.is_some());
    s.set_avatar(app.own_avatar.clone().unwrap_or_default());
    refresh_role_line(app);

    let nickname = Field::Nickname.text(&s);
    Field::Nickname.set_error(&s, "");
    // Servers tab: rows + editor, selection starting on the default.
    let default_pos = app
        .settings
        .servers
        .iter()
        .position(|e| e.name == app.settings.server)
        .unwrap_or(0);
    s.set_server_index(i32::try_from(default_pos).unwrap_or(0));
    push_server_rows(app);
    app.settings_page.filled.insert(Field::Nickname, nickname);
    fill_server_editor(app);

    let sf = surface(app);
    let s = sf.state();
    let settings = &app.settings;
    s.set_input_gain(settings.audio.input.gain);
    s.set_output_gain(settings.audio.output.gain);
    s.set_gate_threshold(settings.audio.gate_threshold);
    s.set_sensitivity_line(format_sensitivity(settings.audio.gate_threshold).into());
    s.set_testing_mic(app.is_testing_mic);
    s.set_test_hint(test_hint(app.is_testing_mic).into());
    s.set_mic_level(0.0);
    s.set_out_level(0.0);
    s.set_capturing(false);

    // Keybinds.
    let rows: Vec<KeybindRow> = BindableAction::ALL
        .iter()
        .map(|&action| KeybindRow {
            action_label: action_label(action).into(),
            bind: settings.bind_for(action).into(),
            recording: false,
        })
        .collect();
    s.set_keybinds(ModelRc::new(VecModel::from(rows)));

    set_credits(&s);
    set_about(&s);
    // The licence list (hundreds of rows) when its tab shows, not on
    // every open.
    if sf.tab() == TAB_LICENSES {
        set_licenses(&s);
    }

    // The device poll's lists: enumerating again here was a round trip
    // to every driver on the UI thread at each open. Before the
    // poll's first look they are empty, and it fills the pickers.
    let names = |devices: &[(String, bool)]| devices.iter().map(|(n, _)| n.clone()).collect();
    let (inputs, outputs) = (
        names(&app.last_input_devices),
        names(&app.last_output_devices),
    );
    refresh_devices(app, inputs, outputs);
}

/// The Stream tab's frame-rate picker: the rates `quality`'s
/// resolution has, its own selected. Filled again when the resolution
/// changes, since 1440p has 30 only.
fn push_stream_frame_rates(s: &SettingsState, quality: video::Quality) {
    let rates = stream_frame_rates(quality.height());
    let labels: Vec<slint::SharedString> = rates
        .iter()
        .map(|fps| t!("stream-fps", "fps" => *fps).into())
        .collect();
    s.set_stream_frame_rates(ModelRc::new(VecModel::from(labels)));
    let index = rates.iter().position(|f| *f == quality.fps()).unwrap_or(0);
    s.set_stream_frame_rate_index(i32::try_from(index).unwrap_or(0));
}

/// The device pickers: "System default" first, the saved selection
/// restored. Filled with Settings and again whenever a device comes or
/// goes (`AppState::handle_devices_changed`), and the names shown are
/// kept: a pick is an index into the list on screen. Resolving it
/// against a fresh enumeration, as before, picked the neighbour of the
/// device the user clicked once something had been plugged in with
/// Settings open.
pub fn refresh_devices(app: &mut AppState, inputs: Vec<String>, outputs: Vec<String>) {
    let sf = surface(app);
    let s = sf.state();
    let sys_default = t!("audio-system-default");
    let dev_model = |devices: &[String]| -> Vec<slint::SharedString> {
        std::iter::once(sys_default.as_str().into())
            .chain(devices.iter().map(|n| n.as_str().into()))
            .collect()
    };
    // A phone's outputs are routes (audio::route): "Automatic"
    // first, the built-in ones in the user's language. The setting
    // keeps the engine's names; only the shown text changes.
    let output_model: Vec<slint::SharedString> = if app::SINGLE_WINDOW_HOST {
        std::iter::once(t!("automatic").into())
            .chain(outputs.iter().map(|n| route_label(n).into()))
            .collect()
    } else {
        dev_model(&outputs)
    };
    let dev_index = |devices: &[String], saved: Option<&str>| -> i32 {
        saved
            .and_then(|name| devices.iter().position(|n| n == name))
            .map_or(0, |i| i32::try_from(i + 1).unwrap_or(0))
    };
    s.set_input_devices(ModelRc::new(VecModel::from(dev_model(&inputs))));
    s.set_output_devices(ModelRc::new(VecModel::from(output_model)));
    s.set_input_index(dev_index(
        &inputs,
        app.settings.audio.input.device.as_deref(),
    ));
    s.set_output_index(dev_index(
        &outputs,
        app.settings.audio.output.device.as_deref(),
    ));
    app.picker_inputs = inputs;
    app.picker_outputs = outputs;
}

/// Wire `SettingsLogic` callbacks (once per surface).
#[allow(clippy::too_many_lines)]
fn wire(sf: SettingsSurface<'_>) {
    let logic = sf.logic();

    logic.on_language_selected(|index| {
        app::with_current(move |app| {
            // Filling the page again writes over its fields.
            take_fields(app);
            let lang = usize::try_from(index - 1)
                .ok()
                .and_then(|i| i18n::LOCALES.get(i))
                .map(|l| l.code.to_string());
            app.set_language(lang);
            app.save_soon();
            // Re-fill the labels the page builds itself (fill_tr covers the
            // Tr global; populate refreshes localized rows here).
            populate(app);
        });
    });

    // ── Profile (spec §7.1) ──────────────────────────────────────
    logic.on_field_done(|field| {
        app::with_current(move |app| {
            let field = Field::of(field);
            let s = surface(app).state();
            let text = field.text(&s);
            if app.settings_page.filled.get(&field) == Some(&text) {
                // What is stored already. An address may be stored half
                // typed, and keeps what was said about it.
                if field.usable(&text) {
                    field.set_error(&s, "");
                }
                return;
            }
            let said = take(app, field).err().unwrap_or_default();
            field.set_error(&surface(app).state(), &said);
        });
    });
    // Look edits apply here at once, and reach the server together once
    // they pause (`profile_changed`).
    logic.on_name_color_selected(|index| {
        app::with_current(move |app| {
            let palette = palette(app);
            app.settings.profile.name_color = usize::try_from(index)
                .ok()
                .and_then(|i| palette.get(i).copied());
            app.profile_changed();
            app.save_soon();
            app.update_user_list();
            app.refresh_own_rows();
        });
    });
    logic.on_name_style_selected(|index| {
        app::with_current(move |app| {
            app.settings.profile.name_style = match index {
                1 => client::config::NameStyle::Bold,
                2 => client::config::NameStyle::Italic,
                _ => client::config::NameStyle::Normal,
            };
            app.profile_changed();
            app.save_soon();
            app.update_user_list();
            app.refresh_own_rows();
        });
    });
    logic.on_license_toggled(|entry| {
        app::with_current(move |app| {
            if let Ok(entry) = usize::try_from(entry) {
                toggle_license(&surface(app).state(), entry);
            }
        });
    });
    logic.on_avatar_pick(|| {
        let filter = (
            "Images".to_string(),
            ["png", "jpg", "jpeg", "webp"].map(String::from).to_vec(),
        );
        crate::host::pick_file(Some(filter), |path| {
            // Decode, crop and scale off the UI thread; only the
            // verdict crosses back.
            let result = std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|bytes| app_core::images::avatar_png(&bytes).map_err(|e| e.to_string()))
                .and_then(|png| {
                    std::fs::write(client::config::avatar_path(), png).map_err(|e| e.to_string())
                });
            let _ = slint::invoke_from_event_loop(move || {
                app::with_current(move |app| match result {
                    Ok(()) => {
                        app.settings.profile.avatar = true;
                        refresh_avatar(app);
                        // A new picture is a new hash: uploaded, then
                        // the profile points at it.
                        app.forget_avatar_blob();
                        app.profile_changed();
                        app.save_soon();
                    }
                    Err(e) => {
                        log::warn!("profile picture: {e}");
                        app.show_error(&t!("profile-avatar-error"));
                    }
                });
            });
        });
    });
    logic.on_avatar_clear(|| {
        app::with_current(|app| {
            app.settings.profile.avatar = false;
            let _ = std::fs::remove_file(client::config::avatar_path());
            refresh_avatar(app);
            app.forget_avatar_blob();
            app.profile_changed();
            app.save_soon();
        });
    });

    // ── Appearance ───────────────────────────────────────────────
    logic.on_theme_selected(|index| {
        app::with_current(move |app| {
            app.settings.ui.theme = at_index(&Theme::ALL, index);
            app.apply_look();
            app.save_soon();
            // The theme's own highlight has the theme's name.
            populate(app);
        });
    });
    logic.on_highlight_selected(|index| {
        app::with_current(move |app| {
            app.settings.ui.highlight = at_index(&Highlight::ALL, index);
            app.apply_look();
            app.save_soon();
        });
    });
    logic.on_text_size_selected(|index| {
        app::with_current(move |app| {
            let scale = usize::try_from(index)
                .ok()
                .and_then(|i| TEXT_SIZES.get(i))
                .map_or(1.0, |(_, scale)| *scale);
            app.settings.ui.text_scale = scale;
            app.apply_look();
            app.save_soon();
        });
    });
    logic.on_log_level_selected(|index| {
        app::with_current(move |app| {
            let level = usize::try_from(index)
                .ok()
                .and_then(|i| LOG_LEVELS.get(i))
                .map_or("info", |(_, v)| *v);
            app.settings.logging.level = level.to_string();
            app::apply_log_level(&app.settings);
            app.save_soon();
            log::info!("log level set to {level}");
        });
    });
    // ── Debug ──────────────────────────────────────────────────────
    // Deferred: the panel's `init` can run while the UI is being laid
    // out from inside a handler that already holds the app.
    logic.on_refresh_log(|| {
        slint::Timer::single_shot(Duration::ZERO, || app::with_current(|app| refresh_log(app)));
    });
    logic.on_send_log(|| {
        app::with_current(|app| {
            let status = send_log(app);
            let sf = surface(app);
            sf.state().set_debug_status(status.into());
            refresh_log(app);
        });
    });
    logic.on_copy_log(|| {
        app::with_current(|app| {
            let status = copy_log();
            let sf = surface(app);
            sf.state().set_debug_status(status.into());
            refresh_log(app);
        });
    });
    logic.on_clear_log(|| {
        app::with_current(|app| {
            let s = surface(app).state();
            let status = clear_log(s.get_log_undo());
            s.set_log_undo(s.get_log_undo() || status.is_none());
            s.set_debug_status(status.unwrap_or_default().into());
            refresh_log(app);
        });
    });
    logic.on_restore_log(|| {
        app::with_current(|app| {
            let status = restore_log();
            let s = surface(app).state();
            s.set_log_undo(false);
            s.set_debug_status(status.into());
            refresh_log(app);
        });
    });
    // The switches: each saves into the field `populate` showed it
    // from.
    macro_rules! save {
        ($($set:ident, $on:ident => $($field:ident).+ $(, $then:ident)?;)*) => {
            $(
                logic.$on(|on| {
                    app::with_current(move |app| {
                        app.settings.$($field).+ = on;
                        $( app.$then(); )?
                        app.save_soon();
                    });
                });
            )*
        };
    }
    switches!(save);
    // ── Camera (1.5) ─────────────────────────────────────────────
    logic.on_camera_selected(|index| {
        app::with_current(move |app| {
            let names = CAMERA_NAMES.with(|n| n.borrow().clone());
            app.settings.camera.device = usize::try_from(index)
                .ok()
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| names.get(i).cloned());
            app.save_soon();
            // Its sizes, for the quality list.
            probe_camera(app);
            // What is open now reopens on the new camera.
            if app.session_camera_sending() {
                app.start_camera_thread(true);
            } else if camera_previewing(app) {
                app.start_camera_thread(false);
            }
        });
    });
    logic.on_camera_quality_selected(|index| {
        app::with_current(move |app| {
            let choices = CAMERA_QUALITIES.with(|q| q.borrow().clone());
            if let Some(q) = usize::try_from(index).ok().and_then(|i| choices.get(i)) {
                app.settings.camera.quality = q.key().to_string();
                app.camera_options_changed();
                app.save_soon();
            }
        });
    });
    logic.on_camera_preview_toggle(|| {
        app::with_current(|app| {
            if camera_previewing(app) {
                stop_camera_preview(app);
            } else {
                app.when_camera_allowed(start_camera_preview);
            }
        });
    });
    logic.on_image_size_selected(|index| {
        app::with_current(move |app| {
            if let Some((_, kb)) = usize::try_from(index).ok().and_then(|i| IMAGE_SIZES.get(i)) {
                app.settings.ui.image_max_kb = *kb;
                app.save_soon();
            }
        });
    });
    // ── Stream (1.4.0) ───────────────────────────────────────────
    // The two pickers pair into one preset: a resolution keeps the
    // frame rate it can, and refills the rate list with what it has.
    logic.on_stream_resolution_selected(|index| {
        app::with_current(move |app| {
            let Some(height) = usize::try_from(index)
                .ok()
                .and_then(|i| stream_resolutions().get(i).map(|(_, h)| *h))
            else {
                return;
            };
            let quality = stream_quality(height, saved_quality(&app.settings).fps());
            app.settings.share.quality = quality.key().to_string();
            push_stream_frame_rates(&surface(app).state(), quality);
            app.apply_share_live();
            app.save_soon();
        });
    });
    logic.on_stream_frame_rate_selected(|index| {
        app::with_current(move |app| {
            let current = saved_quality(&app.settings);
            let Some(fps) = usize::try_from(index)
                .ok()
                .and_then(|i| stream_frame_rates(current.height()).get(i).copied())
            else {
                return;
            };
            app.settings.share.quality = stream_quality(current.height(), fps).key().to_string();
            app.apply_share_live();
            app.save_soon();
        });
    });
    logic.on_stream_visibility_selected(|index| {
        app::with_current(move |app| {
            app.settings.share.everyone = index == 1;
            app.apply_share_live();
            app.save_soon();
        });
    });
    logic.on_stream_encoder_selected(|index| {
        app::with_current(move |app| {
            let preference = usize::try_from(index)
                .ok()
                .and_then(|i| video::EncoderPreference::ALL.get(i))
                .copied()
                .unwrap_or_default();
            app.settings.share.encoder = preference.key().to_string();
            app.apply_share_live();
            app.save_soon();
        });
    });
    logic.on_transmission_selected(|index| {
        app::with_current(move |app| {
            app.settings.audio.push_to_talk = index == 1 && !app::SINGLE_WINDOW_HOST;
            app.apply_push_to_talk();
            app.refresh_hotkeys();
            surface(app)
                .state()
                .set_transmission_hint(transmission_hint(&app.settings).into());
            app.save_soon();
        });
    });
    logic.on_open_sound_settings(|| {
        if let Err(e) = crate::host::open_sound_settings() {
            log::warn!("sound settings: {e}");
        }
    });
    // The one place the system's prompt comes from.
    logic.on_ask_keybind_access(crate::hotkeys::ask_for_access);
    logic.on_aec_selected(|index| {
        app::with_current(move |app| {
            let mode = audio::AecMode::from_index(usize::try_from(index).unwrap_or(0));
            app.settings.audio.echo_cancellation = mode;
            app.save_soon();
            app.voice_tx()
                .send(VoiceControl::SetEchoCancellation(mode))
                .ok();
        });
    });

    // ── Servers tab ─────────────────────────────────────────────
    logic.on_server_selected(|index| app::with_current(move |app| select_server(app, index)));

    logic.on_server_set_default(|index| {
        app::with_current(move |app| {
            select_server(app, index);
            if let Some(entry) = usize::try_from(index)
                .ok()
                .and_then(|i| app.settings.servers.get(i))
            {
                app.settings.server = entry.name.clone();
                app.save_settings();
            }
            push_server_rows(app);
            fill_server_editor(app);
            app.push_connect_servers();
        });
    });

    logic.on_server_add(|| {
        app::with_current(|app| {
            take_fields(app);
            let name = free_name(&app.settings.servers, &t!("server-new-name"));
            app.settings.servers.push(ServerEntry {
                name,
                address: String::new(),
                invite_code: None,
                fingerprint: None,
                channel_passwords: std::collections::BTreeMap::new(),
            });
            app.save_settings();
            let sf = surface(app);
            let last = app.settings.servers.len() - 1;
            sf.state()
                .set_server_index(i32::try_from(last).unwrap_or(0));
            push_server_rows(app);
            fill_server_editor(app);
            app.push_connect_servers();
        });
    });

    logic.on_server_remove(|| {
        app::with_current(|app| {
            take_fields(app);
            // Never below one entry — connect needs a server to point at.
            if app.settings.servers.len() <= 1 {
                return;
            }
            let Some(index) = selected_server(app) else {
                return;
            };
            let entry = app.settings.servers.remove(index);
            let stood_in = (app.settings.server == entry.name).then(|| {
                let next = app.settings.servers[0].name.clone();
                app.settings.server.clone_from(&next);
                next
            });
            app.settings_page.removed.push(RemovedServer {
                index,
                entry,
                stood_in,
            });
            app.settings.normalize_servers();
            app.save_settings();
            let sf = surface(app);
            let clamped = index.min(app.settings.servers.len() - 1);
            sf.state()
                .set_server_index(i32::try_from(clamped).unwrap_or(0));
            push_server_rows(app);
            fill_server_editor(app);
            app.push_connect_servers();
        });
    });

    logic.on_server_restore(|| {
        app::with_current(|app| {
            take_fields(app);
            let Some(mut back) = app.settings_page.removed.pop() else {
                return;
            };
            // One added since may have taken the name.
            back.entry.name = free_name(&app.settings.servers, &back.entry.name);
            if back.stood_in.as_ref() == Some(&app.settings.server) {
                app.settings.server.clone_from(&back.entry.name);
            }
            let index = back.index.min(app.settings.servers.len());
            app.settings.servers.insert(index, back.entry);
            app.save_settings();
            surface(app)
                .state()
                .set_server_index(i32::try_from(index).unwrap_or(0));
            push_server_rows(app);
            fill_server_editor(app);
            app.push_connect_servers();
        });
    });

    // ── Identity (spec §3.3) ────────────────────────────────────────
    logic.on_identity_export(|| {
        // No save dialog (Android): into Downloads, and the status line
        // says where — the user moves it to the other device from there.
        if !crate::host::HAS_SAVE_DIALOG {
            app::with_current(|app| {
                let key = client::config::client_key_path();
                let saved = std::fs::read(&key)
                    .map_err(|e| format!("no identity key at {}: {e}", key.display()))
                    .and_then(|bytes| {
                        crate::media::save_to_downloads("baucord-identity.key", &bytes)
                    });
                match saved {
                    Ok(saved) => {
                        set_identity_status(app, &t!("file-saved", "path" => saved.shown.as_str()));
                    }
                    Err(e) => identity_failed(app, &e),
                }
            });
            return;
        }
        crate::host::save_file("baucord-identity.key", None, |path| {
            let _ = slint::invoke_from_event_loop(move || {
                app::with_current(move |app| match client::config::export_client_key(&path) {
                    Ok(()) => set_identity_status(app, &t!("identity-exported")),
                    Err(e) => identity_failed(app, &e),
                });
            });
        });
    });
    logic.on_identity_import(|| {
        crate::host::pick_file(None, |path| {
            let _ = slint::invoke_from_event_loop(move || {
                app::with_current(move |app| match client::config::import_client_key(&path) {
                    Ok(key) => {
                        app.client_key = Some(key);
                        set_identity_status(app, &identity_line("identity-imported"));
                        surface(app).state().set_identity_undo(true);
                        refresh_identity(app);
                    }
                    Err(e) => identity_failed(app, &e),
                });
            });
        });
    });
    // At once, with Undo after: the old key is kept beside the new one
    // (`identity.key.bak`), so there is nothing to ask first.
    logic.on_identity_regenerate(|| {
        app::with_current(|app| match client::config::regenerate_client_key() {
            Ok(key) => {
                app.client_key = Some(key);
                set_identity_status(app, &identity_line("identity-regenerated"));
                surface(app).state().set_identity_undo(true);
                refresh_identity(app);
            }
            Err(e) => identity_failed(app, &e),
        });
    });
    logic.on_identity_undo(|| {
        app::with_current(|app| match client::config::restore_previous_client_key() {
            Ok(key) => {
                app.client_key = Some(key);
                set_identity_status(app, &t!("identity-restored"));
                surface(app).state().set_identity_undo(false);
                refresh_identity(app);
            }
            Err(e) => identity_failed(app, &e),
        });
    });
    // ── This server (1.2): unblock, delete the account ────────────
    logic.on_unblock(|hex| {
        app::with_current(move |app| {
            if let Some(user) = app::parse_hex_id(&hex) {
                app.unblock(user);
            }
        });
    });
    logic.on_account_delete(|| {
        app::with_current(|app| {
            let sf = surface(app);
            let s = sf.state();
            if !s.get_account_delete_armed() {
                s.set_account_delete_armed(true);
                s.set_account_status("".into());
                return;
            }
            s.set_account_delete_armed(false);
            s.set_account_status(t!("account-deleting").into());
            app.delete_account();
        });
    });
    logic.on_account_delete_disarm(|| {
        app::with_current(|app| {
            let sf = surface(app);
            sf.state().set_account_delete_armed(false);
        });
    });

    logic.on_input_device_selected(|index| {
        app::with_current(move |app| {
            let device = device_at(&app.picker_inputs, index);
            app.set_input_device(device);
        });
    });
    logic.on_output_device_selected(|index| {
        app::with_current(move |app| {
            let device = device_at(&app.picker_outputs, index);
            app.set_output_device(device);
        });
    });

    logic.on_input_gain_changed(|gain| {
        app::with_current(move |app| {
            app.settings.audio.input.gain = gain;
            app.save_soon();
            app.voice_tx().send(VoiceControl::SetInputGain(gain)).ok();
        });
    });
    logic.on_tab_shown(|| {
        app::with_current(|app| {
            // The section before this one may have gone with a field that
            // still had the keyboard.
            take_fields(app);
            let sf = surface(app);
            if sf.tab() == TAB_LICENSES && sf.state().get_licenses().row_count() == 0 {
                set_licenses(&sf.state());
            }
            if sf.tab() == TAB_CAMERA && sf.section_showing() {
                refresh_cameras(app);
            } else {
                stop_camera_preview(app);
            }
            sync_audio_tab(app);
        });
    });
    logic.on_output_gain_changed(|gain| {
        app::with_current(move |app| {
            app.settings.audio.output.gain = gain;
            app.save_soon();
            app.voice_tx().send(VoiceControl::SetOutputGain(gain)).ok();
        });
    });
    logic.on_gate_threshold_changed(|threshold| {
        app::with_current(move |app| {
            app.settings.audio.gate_threshold = threshold;
            app.save_soon();
            app.voice_tx()
                .send(VoiceControl::SetGateThreshold(threshold))
                .ok();
            let sf = surface(app);
            sf.state()
                .set_sensitivity_line(format_sensitivity(threshold).into());
        });
    });

    logic.on_toggle_test_mic(|| {
        app::with_current(|app| {
            let enable = !app.is_testing_mic;
            app.handle_test_microphone(enable);
            let sf = surface(app);
            let s = sf.state();
            s.set_testing_mic(enable);
            s.set_test_hint(test_hint(enable).into());
        });
    });

    // ── Keybind capture ─────────────────────────────────────────
    logic.on_record_keybind(|index| {
        app::with_current(move |app| {
            app.keybind_recording = usize::try_from(index).ok();
            let sf = surface(app);
            let s = sf.state();
            set_row_recording(&s, index, true);
            // The panel takes the keyboard itself when this flips.
            s.set_capturing(true);
        });
    });
    logic.on_capture_key(|text, ctrl, alt, shift| {
        app::with_current(move |app| finish_capture(app, &text, ctrl, alt, shift));
    });
    logic.on_capture_cancel(|| {
        app::with_current(cancel_capture);
    });
    logic.on_capture_clear(|| {
        app::with_current(|app| {
            if let Some(i) = app.keybind_recording {
                let action = BindableAction::ALL[i.min(BindableAction::ALL.len() - 1)];
                app.set_keybind(action, String::new());
                app.save_settings();
            }
            cancel_capture(app);
            populate_binds_only(app);
        });
    });

    logic.on_open_config_folder(|| {
        // Open the folder that actually holds settings.json — the exe
        // directory for portable installs, or the platform config dir
        // when the exe directory isn't writable (client::config picks).
        if let Some(dir) = client::config::settings_file_path().parent()
            && let Err(e) = crate::host::open_target(dir)
        {
            log::warn!("Failed to open config folder: {e}");
        }
    });

    logic.on_reset_asked(|| {
        app::with_current(|app| {
            app.ask(
                Confirm::ResetSettings,
                &Question {
                    title: t!("reset-confirm-title"),
                    body: t!("reset-confirm-body"),
                    label: t!("reset-confirm"),
                    keep: None,
                    grave: true,
                },
            );
        });
    });
    logic.on_close(|| app::with_current(close));
}

/// "Reset everything", answered yes.
pub(crate) fn reset(app: &mut AppState) {
    app.apply_reset_defaults();
    app.settings_page.removed.clear();
    populate(app);
}

/// Show server `index` in the editor, with what the editor holds for the
/// one before taken first.
fn select_server(app: &mut AppState, index: i32) {
    take_fields(app);
    surface(app).state().set_server_index(index);
    fill_server_editor(app);
}

/// The raw error says paths and system words: it goes to the log.
fn identity_failed(app: &mut AppState, error: &str) {
    log::warn!("identity: {error}");
    app.show_error(&t!("identity-failed"));
}

/// The pick a list shows at `index`; the default for none.
fn at_index<T: Copy + Default>(all: &[T], index: i32) -> T {
    usize::try_from(index)
        .ok()
        .and_then(|i| all.get(i).copied())
        .unwrap_or_default()
}

/// What the microphone mode picked means, with the key where one is held.
fn transmission_hint(settings: &Settings) -> String {
    if !settings.audio.push_to_talk {
        return t!("audio-vad-hint");
    }
    match settings.bind_for(BindableAction::PushToTalk) {
        "" => t!("audio-ptt-unbound"),
        key => t!("audio-ptt-hint", "key" => key),
    }
}

fn config_line() -> String {
    t!(
        "about-config-file",
        "path" => client::config::settings_file_path().display().to_string()
    )
}

/// The palette's colors by name, gold last, for a screen reader and the
/// tooltip.
pub(crate) fn color_names() -> ModelRc<slint::SharedString> {
    let names: Vec<slint::SharedString> = NAME_COLOR_KEYS.iter().map(|k| t!(*k).into()).collect();
    ModelRc::new(VecModel::from(names))
}

/// `index` 0 = system default; otherwise the (index-1)-th of the
/// devices the picker is showing (`refresh_devices`).
fn device_at(shown: &[String], index: i32) -> Option<String> {
    let index = usize::try_from(index).ok()?.checked_sub(1)?;
    shown.get(index).cloned()
}

fn set_row_recording(s: &SettingsState, index: i32, recording: bool) {
    let Ok(index) = usize::try_from(index) else {
        return;
    };
    let rows = s.get_keybinds();
    if let Some(mut row) = rows.row_data(index) {
        row.recording = recording;
        rows.set_row_data(index, row);
    }
}

/// Map a Slint key event to a `global_hotkey::Code` name. Returns
/// `None` for keys that can't be a binding chord terminal (bare
/// modifiers etc.).
fn key_code_for(text: &str) -> Option<String> {
    use slint::platform::Key;
    let c = text.chars().next()?;

    // Bare modifier presses arrive as their PUA characters — ignore.
    for modifier in [
        Key::Control,
        Key::Shift,
        Key::Alt,
        Key::AltGr,
        Key::Meta,
        Key::CapsLock,
    ] {
        if c == char::from(modifier) {
            return None;
        }
    }

    // Function keys.
    let fkeys = [
        (Key::F1, "F1"),
        (Key::F2, "F2"),
        (Key::F3, "F3"),
        (Key::F4, "F4"),
        (Key::F5, "F5"),
        (Key::F6, "F6"),
        (Key::F7, "F7"),
        (Key::F8, "F8"),
        (Key::F9, "F9"),
        (Key::F10, "F10"),
        (Key::F11, "F11"),
        (Key::F12, "F12"),
    ];
    for (key, name) in fkeys {
        if c == char::from(key) {
            return Some(name.to_string());
        }
    }

    // Navigation & editing keys.
    let named = [
        (Key::UpArrow, "ArrowUp"),
        (Key::DownArrow, "ArrowDown"),
        (Key::LeftArrow, "ArrowLeft"),
        (Key::RightArrow, "ArrowRight"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::Insert, "Insert"),
        (Key::Delete, "Delete"),
        (Key::Tab, "Tab"),
        (Key::Return, "Enter"),
    ];
    for (key, name) in named {
        if c == char::from(key) {
            return Some(name.to_string());
        }
    }

    match c {
        ' ' => Some("Space".to_string()),
        'a'..='z' => Some(format!("Key{}", c.to_ascii_uppercase())),
        'A'..='Z' => Some(format!("Key{c}")),
        '0'..='9' => Some(format!("Digit{c}")),
        '-' => Some("Minus".to_string()),
        '=' => Some("Equal".to_string()),
        ',' => Some("Comma".to_string()),
        '.' => Some("Period".to_string()),
        '/' => Some("Slash".to_string()),
        ';' => Some("Semicolon".to_string()),
        '\'' => Some("Quote".to_string()),
        '[' => Some("BracketLeft".to_string()),
        ']' => Some("BracketRight".to_string()),
        '\\' => Some("Backslash".to_string()),
        '`' => Some("Backquote".to_string()),
        _ => None,
    }
}

fn finish_capture(app: &mut AppState, text: &str, ctrl: bool, alt: bool, shift: bool) {
    let Some(i) = app.keybind_recording else {
        return;
    };
    let Some(code) = key_code_for(text) else {
        // A bare modifier — keep recording.
        return;
    };
    let action = BindableAction::ALL[i.min(BindableAction::ALL.len() - 1)];
    let bind = build_bind_string(ctrl, alt, shift, &code);
    app.set_keybind(action, bind);
    app.save_settings();
    cancel_capture(app);
    populate_binds_only(app);
}

/// Leave recording mode without changing the bind.
fn cancel_capture(app: &mut AppState) {
    app.keybind_recording = None;
    let sf = surface(app);
    let s = sf.state();
    s.set_capturing(false);
    let rows = s.get_keybinds();
    for i in 0..rows.row_count() {
        if let Some(mut row) = rows.row_data(i)
            && row.recording
        {
            row.recording = false;
            rows.set_row_data(i, row);
        }
    }
}

/// Refresh just the keybind rows (after a capture or clear), in place:
/// the button that was pressed keeps its row, and gets the keyboard back.
fn populate_binds_only(app: &mut AppState) {
    let s = surface(app).state();
    let rows = s.get_keybinds();
    for (i, action) in BindableAction::ALL.iter().enumerate() {
        if let Some(mut row) = rows.row_data(i) {
            row.bind = app.settings.bind_for(*action).into();
            row.recording = false;
            rows.set_row_data(i, row);
        }
    }
    // The Audio section names the push-to-talk key, and so does the mic
    // button's tooltip.
    s.set_transmission_hint(transmission_hint(&app.settings).into());
    app.apply_push_to_talk();
}

/// The settings timer: the Audio tab's meters 20 times a second and
/// its echo-cancellation line 4 times, the Debug tab's log view every
/// 2 s, a 2 s look on the other tabs — and nothing minimized, in the
/// tray or with the app in the background. It ran at 8 Hz on every tab
/// for as long as Settings was open. `tab-shown`
/// re-paces it at once on a tab change ([`pace_meter_timer`]); coming
/// back on screen restarts it (`sync_audio_tab`, from
/// `came_into_view`).
fn start_meter_timer(app: &mut AppState) {
    let levels = app.voice_levels();
    let aec = app.voice_aec();
    let (mut mic_bar, mut out_bar) = (Meter::new(), Meter::new());
    let mut read_at = Instant::now();
    let mut aec_at: Option<Instant> = None;
    app.meter_timer
        .start(slint::TimerMode::Repeated, METER_TICK, move || {
            app::with_current(|app| {
                if !pace_meter_timer(app) {
                    return;
                }
                // The permission is granted in System Settings, not
                // here: while the note about it shows, look whether it
                // has been, and watch the keys from then on.
                let state = surface(app).state();
                let granted = state.get_keybinds_need_access() && crate::hotkeys::access_granted();
                if granted {
                    state.set_keybinds_need_access(false);
                }
                if granted {
                    app.rearm_hotkeys();
                }
                let sf = surface(app);
                if !sf.section_showing() {
                    return;
                }
                match sf.tab() {
                    TAB_DEBUG => refresh_log_if_changed(app),
                    TAB_AUDIO => {
                        let now = Instant::now();
                        let since = now.duration_since(read_at);
                        read_at = now;
                        // No engine reads as silence on the bars.
                        let heard = levels.meters();
                        let (mic, out) = heard.unwrap_or((0.0, 0.0));
                        let s = sf.state();
                        // A bar that did not move is not drawn again:
                        // a quiet room costs no frames.
                        let mic = mic_bar.read(mic, since);
                        let out = out_bar.read(out, since);
                        if let Some(level) = mic {
                            s.set_mic_level(level);
                        }
                        if let Some(level) = out {
                            s.set_out_level(level);
                        }
                        if let Some((began, mut run)) = METER_RUN.get() {
                            run.note(
                                now.duration_since(began),
                                heard.map(|(mic, _)| mic),
                                app.is_testing_mic,
                                mic.is_some() || out.is_some(),
                            );
                            METER_RUN.set(Some((began, run)));
                        }
                        if aec_at.is_some_and(|at| now.duration_since(at) < AEC_TICK) {
                            return;
                        }
                        aec_at = Some(now);
                        // Reopening the streams (a headset plugged in,
                        // the setting changed) changes this; property
                        // sets of an equal string cost nothing visible.
                        let report = aec.lock().ok().and_then(|g| g.clone());
                        let aec_line = aec_status(report.as_ref());
                        // Read again each time for the same reason, and
                        // one more: the way out is a Windows setting
                        // the user may have just changed.
                        let lowering = report
                            .as_ref()
                            .is_some_and(audio::AecReport::lowering_others);
                        if s.get_aec_status() != aec_line.as_str() {
                            s.set_aec_status(aec_line.into());
                        }
                        if s.get_aec_lowering() != lowering {
                            s.set_aec_lowering(lowering);
                        }
                    }
                    _ => {}
                }
            });
        });
}

/// Set the settings timer's pace for what is showing now, open or
/// close the Audio tab's microphone to match, and say whether Settings
/// is on screen at all.
fn pace_meter_timer(app: &mut AppState) -> bool {
    let sf = surface(app);
    let showing = sf.showing();
    let audio = showing && sf.tab() == TAB_AUDIO && sf.section_showing();
    let pace = if audio { METER_TICK } else { IDLE_TICK };
    // Only where a tick reads something: the meters, the log, the
    // macOS access note. The other tabs ticked every 2 s for nothing.
    let read = audio
        || (sf.tab() == TAB_DEBUG && sf.section_showing())
        || sf.state().get_keybinds_need_access();
    if !showing || !read {
        // Out of sight there is nothing to read: no tick at all, until
        // `sync_audio_tab` finds the page back.
        app.meter_timer.stop();
    } else if !app.meter_timer.running() {
        app.meter_timer.restart();
        app.meter_timer.set_interval(pace);
    } else if app.meter_timer.interval() != pace {
        app.meter_timer.set_interval(pace);
    }
    // The meter is the microphone's: while the tab shows, it is open —
    // not connected and in the lobby too (`set_audio_tab_open`).
    app.set_audio_tab_open(audio);
    note_meter_run(audio);
    // Nor does the Camera tab's preview run out of sight: the window
    // hidden to the tray with Settings open kept the camera on and its
    // pictures coming for as long as it stayed there. (A camera on in a
    // call is the call's: `stop_camera_preview` leaves it.)
    if !showing {
        stop_camera_preview(app);
    }
    showing
}

/// The meters came on screen or left it: start counting, or log what
/// the run came to.
fn note_meter_run(on_screen: bool) {
    match (on_screen, METER_RUN.get()) {
        (true, None) => METER_RUN.set(Some((Instant::now(), MeterRun::default()))),
        (false, Some((began, run))) => {
            METER_RUN.set(None);
            log::info!("settings: {}", run.summary(began.elapsed()));
        }
        _ => {}
    }
}

/// What is on screen changed — a tab, the narrow page's section, the
/// app back from the background: the meter's pace and its microphone
/// follow now.
pub(crate) fn sync_audio_tab(app: &mut AppState) {
    pace_meter_timer(app);
}

/// A microphone test ended without its button (the session it ran in
/// closed): the button and its hint say so.
pub(crate) fn test_ended(app: &AppState) {
    let sf = surface(app);
    let s = sf.state();
    s.set_testing_mic(false);
    s.set_test_hint(test_hint(false).into());
}

/// The line beside the Test microphone button. Where the test plays the
/// voice back late (a phone, `audio::LOOPBACK_DELAY`), it says so:
/// silence after speaking reads as a test that is broken.
fn test_hint(testing: bool) -> String {
    match (testing, audio::LOOPBACK_DELAY.is_zero()) {
        (false, _) => t!("audio-test-hint"),
        (true, true) => t!("audio-testing-hint"),
        (true, false) => t!("audio-testing-hint-delayed"),
    }
}

// ── Debug ───────────────────────────────────────────────────────────────

thread_local! {
    /// The log's size and time when the Debug tab last read it.
    static LOG_SEEN: std::cell::Cell<Option<(u64, Option<std::time::SystemTime>)>> =
        const { std::cell::Cell::new(None) };
}

/// The log's size and last write: what says whether it changed.
fn log_stamp(path: &std::path::Path) -> (u64, Option<std::time::SystemTime>) {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    (logfile::total_len(path), modified)
}

/// The timer's look at the log: read only if it changed since the last
/// read. The tab reread 128 KB every 2 s to find the same lines.
fn refresh_log_if_changed(app: &AppState) {
    let Some(path) = logfile::path() else {
        return refresh_log(app);
    };
    if LOG_SEEN.get() == Some(log_stamp(path)) {
        return;
    }
    refresh_log(app);
}

/// The Debug tab's log view: where the file is, how big, and its last
/// lines. A read of the file's last 128 KB; properties are set only
/// when they changed, so an idle log redraws nothing.
pub fn refresh_log(app: &AppState) {
    let sf = surface(app);
    let s = sf.state();
    let Some(path) = logfile::path() else {
        s.set_log_file_available(false);
        return;
    };
    s.set_log_file_available(true);
    LOG_SEEN.set(Some(log_stamp(path)));
    let line = t!(
        "debug-log-file",
        "path" => path.display().to_string(),
        "size" => human_size(logfile::total_len(path))
    );
    if s.get_log_file_line() != line.as_str() {
        s.set_log_file_line(line.into());
    }
    let tail = logfile::tail_lines(path, LOG_TAIL_LINES, LOG_TAIL_BYTES)
        .unwrap_or_else(|e| read_failed(&e));
    if s.get_log_tail() != tail.as_str() {
        s.set_log_tail(tail.into());
    }
}

/// "Send log to server": the end of the log, up to the protocol's
/// cap, to the connected server (spec §9.1), which files it under its
/// identity folder's `logs/`. Says what happened under the buttons.
fn send_log(app: &AppState) -> String {
    let Some(path) = logfile::path() else {
        return t!("debug-no-log-file");
    };
    if !app.connected {
        return t!("debug-send-offline");
    }
    if let Some(left) = LOG_SENT
        .get()
        .and_then(|at| LOG_UPLOAD_MIN_INTERVAL.checked_sub(at.elapsed()))
    {
        return t!("debug-send-wait", "minutes" => left.as_secs().div_ceil(60).max(1));
    }
    // Who sent it and from what, for whoever opens the file.
    let header = format!(
        "# baucord {} ({}/{}), sent from Settings → Debug at {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z"),
    );
    match logfile::upload_bytes(path, &header, MAX_LOG_UPLOAD_BYTES) {
        Err(e) => read_failed(&e),
        Ok(bytes) if bytes.len() <= header.len() + 1 => t!("debug-send-empty"),
        Ok(bytes) => {
            let size = human_size(bytes.len() as u64);
            app.network.tx.send(NetworkControl::SendLog(bytes)).ok();
            LOG_SENT.set(Some(Instant::now()));
            log::info!("log sent to the server from Settings → Debug ({size})");
            let server = if app.server_name.is_empty() {
                app.settings
                    .default_server()
                    .map(|s| s.name.clone())
                    .unwrap_or_default()
            } else {
                app.server_name.clone()
            };
            t!("debug-sent", "server" => server, "size" => size)
        }
    }
}

/// How much of the log "Copy log" takes: enough for a session's
/// stream and audio lines at info level (a 20-minute share was 143 KB),
/// small enough to paste into a message. Less on a phone, where the
/// whole clip crosses one binder transaction on Android (1 MB, the text
/// as UTF-16).
const LOG_COPY_BYTES: usize = if cfg!(feature = "desktop") {
    512 * 1024
} else {
    128 * 1024
};

/// "Copy log": the end of the log onto the clipboard, under a line
/// naming the build, the platform, when, and the file it came from — a
/// pasted log then says which machine and which build wrote it.
fn copy_log() -> String {
    let Some(path) = logfile::path() else {
        return t!("debug-no-log-file");
    };
    let header = format!(
        "# baucord {} ({}/{}), copied from Settings → Debug at {}, from {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z"),
        path.display(),
    );
    match logfile::upload_bytes(path, &header, LOG_COPY_BYTES) {
        Err(e) => read_failed(&e),
        Ok(bytes) if bytes.len() <= header.len() + 1 => t!("debug-copy-empty"),
        Ok(bytes) => {
            let size = human_size(bytes.len() as u64);
            match crate::clipboard::copy_text(&String::from_utf8_lossy(&bytes)) {
                Ok(()) => {
                    log::info!("log copied to the clipboard from Settings → Debug ({size})");
                    t!("debug-copied", "size" => size)
                }
                Err(e) => {
                    log::warn!("log not copied: {e}");
                    t!("debug-copy-failed")
                }
            }
        }
    }
}

fn read_failed(error: &std::io::Error) -> String {
    log::warn!("log not read: {error}");
    t!("debug-read-failed")
}

/// "Clear log": the file is set aside, for Undo (`logfile::set_aside`),
/// onto what an earlier press this run set aside. `None` when it worked:
/// the line beside Undo says so. The line below is the new log's first.
fn clear_log(again: bool) -> Option<String> {
    let Some(path) = logfile::path() else {
        return Some(t!("debug-no-log-file"));
    };
    match logfile::set_aside(path, again) {
        Ok(()) => {
            log::info!("log cleared from Settings → Debug");
            None
        }
        Err(e) => {
            log::warn!("log not cleared: {e}");
            Some(t!("debug-clear-failed"))
        }
    }
}

/// Undo of "Clear log".
fn restore_log() -> String {
    let Some(path) = logfile::path() else {
        return t!("debug-no-log-file");
    };
    match logfile::bring_back(path) {
        Ok(()) => t!("debug-restored"),
        Err(e) => {
            log::warn!("log not brought back: {e}");
            t!("debug-restore-failed")
        }
    }
}

/// The picker's word for `mode`.
fn aec_mode_label(mode: audio::AecMode) -> String {
    match mode {
        audio::AecMode::Auto => t!("audio-aec-auto"),
        audio::AecMode::Always => t!("audio-aec-always"),
        audio::AecMode::Off => t!("audio-aec-off"),
    }
}

/// The status line under the picker: what the open streams got
/// (AEC-SPEC.md §3.3), in the user's language.
fn aec_status(report: Option<&audio::AecReport>) -> String {
    use audio::aec::reasons;
    let Some(report) = report else {
        return t!("aec-status-idle");
    };
    match report.tier {
        audio::AecTier::Platform => t!("aec-status-on"),
        audio::AecTier::None => match report.reason {
            reasons::OFF => t!("audio-aec-off"),
            reasons::HEADPHONES => t!("aec-status-headphones"),
            reasons::NO_CANCELLER => t!("aec-status-no-canceller"),
            reasons::CANCELLER_OFF => t!("aec-status-canceller-off"),
            reasons::UNSUPPORTED => t!("aec-status-unsupported"),
            _ => t!("aec-status-refused"),
        },
    }
}

/// Close the page if it is open (its Back, Escape, another page taking
/// the window). Everything on it has applied already; what a field still
/// holds is taken, and the file written now.
pub(crate) fn close(app: &mut AppState) {
    if !surface(app).open() {
        return;
    }
    take_fields(app);
    leave(app);
    // Collapse blank token fields and repair the default pointer.
    app.settings.normalize_servers();
    app.save_settings();
    app.push_connect_servers();
    surface(app).hide();
}

/// What goes with the page: cancel a recording, stop a running mic
/// test, and close the microphone the Audio tab's meter held (and the
/// camera its preview held).
fn leave(app: &mut AppState) {
    cancel_capture(app);
    stop_camera_preview(app);
    if app.is_testing_mic {
        app.handle_test_microphone(false);
        let sf = surface(app);
        sf.state().set_testing_mic(false);
    }
    app.meter_timer.stop();
    // Nothing shows the meter any more: its microphone closes.
    app.set_audio_tab_open(false);
    note_meter_run(false);
}

/// Push the Credits tab roster (same names the FLTK panel carried).
/// Super-testers render gold in the UI, hence the structured models
/// instead of one preformatted text blob.
fn set_credits(s: &ui::SettingsState) {
    const SUPER_TESTERS: &[&str] = &["empe"];
    const TESTERS: &[&str] = &[
        "Bartrix",
        "BDK",
        "ChichoV3",
        "Cholo",
        "EltotoPA",
        "willybal",
        "Nachovsky",
        "naqel",
        "Nicky21",
        "oveer",
        "Patitutitu",
        "piksel",
        "Pin0",
        "Scryer",
    ];
    let to_model = |names: &[&str]| {
        ModelRc::new(VecModel::from(
            names
                .iter()
                .map(|n| slint::SharedString::from(*n))
                .collect::<Vec<_>>(),
        ))
    };
    s.set_credits_super(to_model(SUPER_TESTERS));
    s.set_credits_testers(to_model(TESTERS));
}

/// Push the About tab: head (version, url, paths) and the built-with
/// roster as separate blocks — the "open config location" button sits
/// between them, right under the config-file line.
fn set_about(s: &ui::SettingsState) {
    let exe_path =
        std::env::current_exe().map_or_else(|_| t!("unknown"), |p| p.display().to_string());
    let head = format!(
        "baucord {}\nhttps://baucord.com\n\n{}\n{}",
        app::CURRENT_VERSION,
        t!("about-running-from", "path" => exe_path),
        config_line(),
    );
    let tech: Vec<String> = [
        "tech-rust",
        "tech-slint",
        "tech-quinn",
        "tech-ffmpeg",
        "tech-xcap",
        "tech-cpal",
        "tech-opus",
        "tech-rnnoise",
        "tech-rubato",
    ]
    .iter()
    .map(|key| t!(key))
    .collect();
    s.set_about_head(head.into());
    s.set_about_tech(format!("{}\n{}", t!("about-built-with"), tech.join("\n")).into());
}

// ── Licenses (1.2) ──────────────────────────────────────────────────────

/// What baucord ships and under which licenses: `scripts/licenses.py`
/// writes it from Cargo.lock (through cargo-about) and licenses/native,
/// the same list as web/licenses.html. CI rewrites this file before
/// every release build (.github/workflows/licenses.yml), so a shipped
/// app always lists what it was built from.
const NOTICES: &str = include_str!("../licenses.json");

#[derive(serde::Deserialize)]
struct Notices {
    crate_count: usize,
    components: Vec<NoticeEntry>,
    crates: Vec<NoticeEntry>,
    /// Each distinct license text once, as paragraphs.
    texts: Vec<Vec<String>>,
}

#[derive(serde::Deserialize)]
struct NoticeEntry {
    name: String,
    #[serde(default)]
    license: String,
    #[serde(default)]
    count: usize,
    blocks: Vec<NoticeBlock>,
}

#[derive(serde::Deserialize)]
struct NoticeBlock {
    note: String,
    text: Option<usize>,
}

impl Notices {
    /// Components first, then the license groups: the index a row's
    /// `entry` carries.
    fn entry(&self, index: usize) -> Option<(&NoticeEntry, bool)> {
        self.components.get(index).map(|e| (e, false)).or_else(|| {
            index
                .checked_sub(self.components.len())
                .and_then(|i| self.crates.get(i))
                .map(|e| (e, true))
        })
    }
}

thread_local! {
    /// Parsed the first time Settings opens, kept for the run.
    static NOTICES_DATA: OnceCell<Option<Notices>> = const { OnceCell::new() };
    /// The entries open in the list, kept across a language change.
    static LICENSES_OPEN: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
}

fn with_notices<R>(f: impl FnOnce(&Notices) -> R) -> Option<R> {
    NOTICES_DATA.with(|cell| {
        cell.get_or_init(|| {
            serde_json::from_str(NOTICES)
                .map_err(|e| log::warn!("licenses.json: {e}"))
                .ok()
        })
        .as_ref()
        .map(f)
    })
}

/// The row for entry `index`, open or not.
fn license_entry_row(notices: &Notices, index: usize, open: bool) -> Option<LicenseRow> {
    let (entry, is_crates) = notices.entry(index)?;
    let detail = if is_crates {
        t!("licenses-crates-count", "count" => entry.count)
    } else {
        entry.license.clone()
    };
    Some(LicenseRow {
        kind: 1,
        text: entry.name.as_str().into(),
        detail: detail.into(),
        open,
        entry: i32::try_from(index).unwrap_or(-1),
    })
}

/// What an open entry shows under it: each block's note (copyright and
/// source, or the crates), then its text paragraph by paragraph.
fn license_body_rows(notices: &Notices, index: usize) -> Vec<LicenseRow> {
    let Some((entry, is_crates)) = notices.entry(index) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for block in &entry.blocks {
        if !block.note.is_empty() {
            let note = if is_crates {
                t!("licenses-used-by", "crates" => block.note.as_str())
            } else {
                block.note.clone()
            };
            rows.push(LicenseRow {
                kind: 2,
                text: note.into(),
                ..LicenseRow::default()
            });
        }
        if let Some(paragraphs) = block.text.and_then(|i| notices.texts.get(i)) {
            rows.extend(paragraphs.iter().map(|p| LicenseRow {
                kind: 3,
                text: p.as_str().into(),
                ..LicenseRow::default()
            }));
        }
    }
    rows
}

/// The language changed: the licence list's headings are words too.
/// Rebuilt now if its tab is up, else when it next shows.
pub(crate) fn relabel_licenses(app: &AppState) {
    let sf = surface(app);
    if sf.showing() && sf.tab() == TAB_LICENSES {
        set_licenses(&sf.state());
    } else {
        sf.state().set_licenses(ModelRc::default());
    }
}

/// The whole list, with the open entries expanded.
fn set_licenses(s: &ui::SettingsState) {
    let rows = with_notices(|notices| {
        LICENSES_OPEN.with(|open| {
            let open = open.borrow();
            let mut rows = Vec::new();
            let mut index = 0;
            let sections = [
                (t!("licenses-section-components"), notices.components.len()),
                (
                    t!("licenses-section-crates", "count" => notices.crate_count),
                    notices.crates.len(),
                ),
            ];
            for (title, len) in sections {
                rows.push(LicenseRow {
                    kind: 0,
                    text: title.into(),
                    ..LicenseRow::default()
                });
                for _ in 0..len {
                    let is_open = open.contains(&index);
                    rows.extend(license_entry_row(notices, index, is_open));
                    if is_open {
                        rows.extend(license_body_rows(notices, index));
                    }
                    index += 1;
                }
            }
            rows
        })
    })
    .unwrap_or_default();
    s.set_licenses(ModelRc::new(VecModel::from(rows)));
}

/// Open or close one entry in place: rows go in under it or come out,
/// and the rest of the list stays where it is (a new model would put
/// the reader back at the top).
fn toggle_license(s: &ui::SettingsState, index: usize) {
    let model = s.get_licenses();
    let Some(rows) = model.as_any().downcast_ref::<VecModel<LicenseRow>>() else {
        return;
    };
    let Ok(wanted) = i32::try_from(index) else {
        return;
    };
    let Some(at) = (0..rows.row_count()).find(|&i| {
        rows.row_data(i)
            .is_some_and(|r| r.kind == 1 && r.entry == wanted)
    }) else {
        return;
    };
    let opening = LICENSES_OPEN.with(|open| {
        let mut open = open.borrow_mut();
        if open.remove(&index) {
            false
        } else {
            open.insert(index);
            true
        }
    });
    if let Some(mut row) = rows.row_data(at) {
        row.open = opening;
        rows.set_row_data(at, row);
    }
    if opening {
        let body = with_notices(|notices| license_body_rows(notices, index)).unwrap_or_default();
        for (i, row) in body.into_iter().enumerate() {
            rows.insert(at + 1 + i, row);
        }
    } else {
        while rows.row_data(at + 1).is_some_and(|r| r.kind >= 2) {
            rows.remove(at + 1);
        }
    }
}

// ── Camera (1.5) ────────────────────────────────────────────────────────

thread_local! {
    /// The cameras the picker lists, by name, in its order after
    /// "First camera".
    static CAMERA_NAMES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The sizes the quality list shows, in its order.
    static CAMERA_QUALITIES: std::cell::RefCell<Vec<video::Quality>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Ask the camera thread what the picked camera can deliver; the list
/// shows 1080p, 720p and 480p until it answers (`camera_heights`).
fn probe_camera(app: &AppState) {
    camera_heights(app, &[]);
    app.probe_camera(app.settings.camera.device.clone());
}

/// The quality list for a camera whose heights are `heights` (empty:
/// not known yet, or it would not say).
pub(crate) fn camera_heights(app: &AppState, heights: &[u32]) {
    let choices = video::Quality::camera_choices(heights.first().copied());
    let wanted = app.camera_quality();
    // The pick, or the largest the camera has when the pick is more.
    let index = choices
        .iter()
        .position(|q| *q == wanted)
        .or_else(|| choices.iter().position(|q| q.height() < wanted.height()))
        .unwrap_or(0);
    let labels: Vec<slint::SharedString> = choices
        .iter()
        .map(|q| {
            if *q == video::Quality::CAMERA_DEFAULT {
                t!("camera-quality-default", "size" => q.label()).into()
            } else {
                q.label().into()
            }
        })
        .collect();
    let s = surface(app).state();
    s.set_camera_qualities(ModelRc::new(VecModel::from(labels)));
    s.set_camera_quality_index(i32::try_from(index).unwrap_or(0));
    CAMERA_QUALITIES.with(|q| *q.borrow_mut() = choices);
}

/// Ask the camera thread what cameras there are and what the chosen
/// one delivers; the picker shows what was known meanwhile.
fn refresh_cameras(app: &AppState) {
    let known = CAMERA_NAMES.with(|n| n.borrow().clone());
    camera_list(app, known);
    probe_camera(app);
}

/// Fill the camera picker: "First camera", then what the system has
/// (`CameraEvent::Cameras`).
pub(crate) fn camera_list(app: &AppState, names: Vec<String>) {
    let s = surface(app).state();
    let mut options: Vec<slint::SharedString> = vec![t!("camera-first").into()];
    options.extend(names.iter().map(|n| n.as_str().into()));
    let index = app
        .settings
        .camera
        .device
        .as_ref()
        .and_then(|d| names.iter().position(|n| n == d))
        .map_or(0, |i| i + 1);
    s.set_cameras(ModelRc::new(VecModel::from(options)));
    s.set_camera_index(i32::try_from(index).unwrap_or(0));
    s.set_camera_found(!names.is_empty());
    CAMERA_NAMES.with(|n| *n.borrow_mut() = names);
}

/// Whether the Camera tab's preview is on.
pub(crate) fn camera_previewing(app: &AppState) -> bool {
    surface(app).state().get_camera_previewing()
}

/// The preview on, once the camera may be used: a phone's question may
/// have been up for a while, and the tab be gone.
fn start_camera_preview(app: &mut AppState) {
    let sf = surface(app);
    if sf.tab() != TAB_CAMERA || !sf.showing() || !sf.section_showing() {
        return;
    }
    surface(app).state().set_camera_previewing(true);
    app.sync_self_view();
    // A camera already on in a call shows here as it is.
    if !app.session_camera_sending() {
        app.start_camera_thread(false);
    }
}

/// The preview off: the camera closes unless a call is sending it.
fn stop_camera_preview(app: &mut AppState) {
    if !camera_previewing(app) {
        return;
    }
    if !app.session_camera_sending() {
        app.stop_camera_preview_thread();
    }
    camera_preview_ended(app);
}

/// The preview's picture went (the camera closed or failed).
pub(crate) fn camera_preview_ended(app: &AppState) {
    let s = surface(app).state();
    s.set_camera_previewing(false);
    s.set_camera_has_preview(false);
    s.set_camera_preview(slint::Image::default());
    app.sync_self_view();
}

/// A self-view picture, for the preview while it is on.
pub(crate) fn camera_preview(app: &AppState, picture: &slint::Image) {
    let s = surface(app).state();
    if !s.get_camera_previewing() {
        return;
    }
    s.set_camera_preview(picture.clone());
    s.set_camera_has_preview(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(name: &str) -> ServerEntry {
        ServerEntry {
            name: name.to_string(),
            ..ServerEntry::official()
        }
    }

    #[test]
    fn a_server_needs_a_name_of_its_own() {
        let servers = [server("home"), server("work")];
        assert_eq!(name_problem(&servers, 0, "cabin"), None);
        // Its own name is not taken by itself.
        assert_eq!(name_problem(&servers, 0, "home"), None);
        assert_eq!(
            name_problem(&servers, 0, "work"),
            Some("server-name-error-taken")
        );
        assert_eq!(
            name_problem(&servers, 0, ""),
            Some("server-name-error-empty")
        );
        assert_eq!(free_name(&servers, "cabin"), "cabin");
        assert_eq!(free_name(&servers, "home"), "home 2");
    }

    #[test]
    fn an_address_is_checked_in_its_two_halves() {
        assert!(ip_usable("192.168.1.20") && ip_usable("::1") && ip_usable("[::1]"));
        assert!(!ip_usable("") && !ip_usable("10.0.0") && !ip_usable("baucord.com"));
        assert!(port_usable("5000"));
        assert!(!port_usable("0") && !port_usable("70000") && !port_usable(""));
        // What the halves accept, the connection does.
        for ip in ["192.168.1.20", "[::1]"] {
            assert!(join_address(ip, "5000")
                .parse::<std::net::SocketAddr>()
                .is_ok());
        }
        assert_eq!(split_address("[::1]:5000"), ("[::1]".into(), "5000".into()));
    }

    #[test]
    fn an_identity_is_read_bare_or_from_an_address_line() {
        let pin = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        assert_eq!(pin_in(pin), Ok(Some(pin.to_string())));
        assert_eq!(
            pin_in(&format!("10.0.0.1:5000#{pin}")),
            Ok(Some(pin.to_string()))
        );
        assert_eq!(pin_in(""), Ok(None));
        assert_eq!(pin_in("SHA256:half"), Err(()));
    }
}
