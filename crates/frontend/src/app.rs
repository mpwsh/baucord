// app.rs — Main application coordinator (Slint edition).
//
// Owns the Slint event loop and delegates to:
//   - NetworkThreadHandle (client::network) for the QUIC session + protocol
//   - VoiceThreadHandle   (client::voice)   for audio capture/playback
//   - ScreenThreadHandle  (client::screen)  for screen capture/encode/decode
//
// Architecture vs the FLTK build:
//   - Worker threads keep their crossbeam channels; the `WakeFn` they
//     already call now schedules a drain on the Slint event loop via
//     `invoke_from_event_loop` (the one-for-one replacement of
//     `fltk::app::awake` + the manual `while app.wait()` drain).
//   - All periodic work (device poll 10 s, resources 2 s, stream
//     stats 1 s, error clear 5 s) runs on `slint::Timer`s.
//   - UI state lives in `State`/`Logic` globals; row models are
//     `Rc<VecModel<…>>` mutated in place (push/set_row_data), so
//     roster refreshes preserve scroll position exactly like the old
//     incremental sidebar updates.
//   - Every floating helper (emoji palette, per-user popover, share
//     dialog, image preview) is an in-window overlay — the orphaned-
//     popup lifecycle code has no equivalent here because the failure
//     mode is structurally impossible.
//
// Speaking state is driven by voice events, not inferred from packet flow.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::chat::{ChatHistory, Meta};
use app_core::menu;
use app_core::roster::{self, ChannelMeta, PeerAudio, Role, UserState};
use audio::{PeerAudioSettings, SoundType};
use client::config::{peer_key, BindableAction, Settings};
use client::network::{
    DisconnectKind, LossKind, NetworkControl, NetworkMessage, NetworkThreadHandle,
};
use client::protocol::{ClientMessage, ServerMessage};
use client::screen::{ScreenControl, ScreenEvent, ScreenThreadHandle};
use client::voice::{VoiceControl, VoiceEvent, VoiceThreadHandle};
use client::{AdminCommand, AdminTarget};
use i18n::t;
use log::{error, info, warn};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use ui::{
    ChatRow, ChatSelect, DmRow, Grade, Logic, MainWindow, ModAction, Pane, Phase, State, ToastKind,
    Tr, UserRow,
};

use crate::hotkeys::HotkeyManager;
use crate::media::{self, GifPlayer};
use crate::viewers::Viewer;

mod activity;
mod alerts;
mod chat;
mod commands;
mod conversations;
mod devices;
mod live;
mod views;
// `AppState`'s methods, by concern; each file is a child module so
// nothing here had to become `pub` for them.
mod events;
mod menus;
mod presence;
mod profiles;
mod safety;
mod session;
mod stats;

pub(crate) use safety::reason_label;
pub(crate) use stats::window_on_screen;

/// Compiled-in version of this binary.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Slint's Android backend has one window per process (every `Window`
/// component is handed the same window adapter), so a second window
/// would collide with the main one: the stream viewer, the one
/// auxiliary window left on the desktop, is a page there
/// (ANDROID-SPEC.md D23). Settings and the admin panel are pages on
/// every host (D71). An iPhone app is one full-screen window too
/// (winit on `UIKit`, IOS-SPEC.md §4), so iOS takes every page Android
/// has — the stream page, the narrow layout, the touch rules.
pub(crate) const SINGLE_WINDOW_HOST: bool = cfg!(any(target_os = "android", target_os = "ios"));

/// Whether the app may end its own process. Not on iOS: winit ignores
/// `ControlFlow::Exit` there (the loop never returns, IOS-SPEC.md
/// §4.1) and Apple's rule is that only the user closes an app, from the
/// app switcher. The Quit button is hidden and `/quit` says how.
pub(crate) const HOST_CAN_QUIT: bool = !cfg!(target_os = "ios");

/// How the app is leaving (`AppState::leave_app`).
pub(crate) enum Leaving {
    Quit,
    /// Install the downloaded update at this path, and relaunch.
    InstallUpdate(String),
}

// ── What the host tells the app (phones) ────────────────────────────────

/// Whether the host shows the app: false while a phone app is in the
/// background (IOS-SPEC.md D42). Voice goes on there; what only
/// feeds the screen — the latency and resource lines, the stream stats,
/// GIF animation, the device poll — waits until the app is shown again,
/// instead of drawing frames nobody sees. The desktop never clears it
/// (`State.app-shown` is the main window's own answer).
static HOST_VISIBLE: AtomicBool = AtomicBool::new(true);

pub(crate) fn host_visible() -> bool {
    HOST_VISIBLE.load(Ordering::Relaxed)
}

/// The host's app went into the background (`false`) or came back to
/// the screen. Callable from any thread.
pub fn set_host_visible(visible: bool) {
    if HOST_VISIBLE.swap(visible, Ordering::Relaxed) == visible {
        return;
    }
    info!("host: app {}", if visible { "shown" } else { "hidden" });
    // Stream frames are not even decoded while hidden,
    // and the link stats are not sent over.
    crate::present::set_stream_visible(None, visible);
    client::network::set_ui_visible(visible);
    let _ = slint::invoke_from_event_loop(move || {
        with_current(if visible {
            AppState::host_shown
        } else {
            AppState::host_hidden
        });
    });
}

/// A notification about the DM with `dm` (the user id in hex) was
/// tapped: open that conversation (ANDROID-SPEC.md D52). Any thread.
pub(crate) fn open_noticed_conversation(dm: String) {
    let _ = slint::invoke_from_event_loop(move || {
        with_current(|app| app.open_noticed_dm(&dm));
    });
}

/// The screen edges the host measured itself (logical px: top, left,
/// bottom, right), applied as `State.host-inset-*` (IOS-SPEC.md D39).
static HOST_INSETS: std::sync::Mutex<[f32; 4]> = std::sync::Mutex::new([0.0; 4]);

/// The host's own measure of the edges the system draws over (iOS: the
/// window's safe area), whenever it changes. The pages keep clear of
/// the larger of this and the window's `safe-area-insets`. Callable
/// from any thread, before the app exists too.
pub fn set_host_insets(top: f32, left: f32, bottom: f32, right: f32) {
    if let Ok(mut insets) = HOST_INSETS.lock() {
        *insets = [top, left, bottom, right];
    }
    let _ = slint::invoke_from_event_loop(|| {
        with_current(|app| apply_host_insets(&app.main));
    });
}

fn apply_host_insets(main: &MainWindow) {
    let [top, left, bottom, right] = HOST_INSETS.lock().map_or([0.0; 4], |i| *i);
    let s = main.global::<State>();
    s.set_host_inset_top(top);
    s.set_host_inset_left(left);
    s.set_host_inset_bottom(bottom);
    s.set_host_inset_right(right);
}

// ── The UI-thread singleton ─────────────────────────────────────────────

thread_local! {
    /// The app lives on the UI thread; worker wakes reach it through
    /// `invoke_from_event_loop` + this slot.
    static APP: RefCell<Option<Rc<RefCell<AppState>>>> = const { RefCell::new(None) };
}

/// A drain is posted to the UI thread and has not started yet.
static WAKE_POSTED: AtomicBool = AtomicBool::new(false);

/// Schedule a drain on the UI thread. One drain takes everything
/// queued by then, so a wake while one is posted and has not started
/// adds nothing: the workers call this once per message, and a join
/// burst used to post a closure for each.
fn wake() {
    if WAKE_POSTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let posted = slint::invoke_from_event_loop(|| {
        // Before the drain reads anything: a message queued from here
        // on posts the next one.
        WAKE_POSTED.store(false, Ordering::Release);
        let app = APP.with(|a| a.borrow().clone());
        if let Some(app) = app {
            AppState::drain(&app);
        }
    });
    if posted.is_err() {
        // No event loop to run it: nothing is posted after all.
        WAKE_POSTED.store(false, Ordering::Release);
    }
}

/// Everything that belongs to one connection and ends with it.
/// `teardown_connection` replaces it whole, so a field added here
/// cannot be forgotten at a disconnect: the resets used to be three
/// lists kept by hand, a line per field. What a session
/// leaves on screen is cleared beside it, where it is shown.
pub(crate) struct Session {
    /// The conversation a slash command was typed in: its output
    /// (and the answer to the admin command it sent) lands there —
    /// the Server conversation, a DM, or General. The session's, with
    /// it: they were on `AppState` and outlived it.
    command_conv: Option<client::UserId>,
    /// The slash command being run, as typed, until it asks the server
    /// something (`send_admin` takes it) or ends.
    typed_command: Option<String>,
    /// What the server said we may do this session (`Session`,
    /// spec §10); the UI renders what this allows.
    pub(crate) permissions: u64,
    /// Who we are on this server (`Session.user_id`): history rows
    /// authored by this id are ours to edit and delete.
    our_user_id: Option<client::UserId>,
    /// `Session.persistent`: `false` earns a standing notice in chat,
    /// pushed after `Init` (which resets the chat) rather than on
    /// arrival.
    server_persistent: bool,
    /// Who each session is (`UserDetails`): user id and roles, from
    /// the server's tables. Slash commands resolve names through it.
    pub(crate) details: HashMap<u64, (client::UserId, Vec<client::RoleId>)>,
    /// Each account's session online (`details` the other way round),
    /// kept with it: six places scanned `details` for this, some per
    /// chat row. An account online twice maps
    /// to its latest session.
    account_sessions: HashMap<client::UserId, u64>,
    /// When each DM partner's alert last made a sound (`alerts.rs`).
    dm_sounded: HashMap<client::UserId, Instant>,
    /// Admin requests in flight: what to do with the answer.
    pending_admin: HashMap<u32, PendingAdmin>,
    /// The typed commands among them, as typed: what the activity log
    /// says is done when the server answers so.
    admin_typed: HashMap<u32, String>,
    /// A server voice mute stands (spec §4.2): the mute button is
    /// locked, and `Some(was_muted)` remembers what to restore.
    server_muted: Option<bool>,
    /// A server text mute stands: the composer refuses to send. The
    /// inner value is the restriction's expiry (ms), `None` for one
    /// with no end — the shape `restricted_line` reads.
    text_muted: Option<TextMute>,
    /// The oldest history id shown, for paging ("load earlier",
    /// `/history`).
    oldest_history_id: Option<u64>,
    /// Per-channel facts from `ChannelDetails`, keyed by wire id.
    channel_details: HashMap<u16, ChannelFacts>,
    /// The last telemetry fetched per session for the roster tooltip
    /// (spec §8), and when, so a hover does not ask twice in ten
    /// seconds.
    telemetry_notes: HashMap<u64, TelemetryNote>,
    /// The moderation dialog's subject while it is open.
    moderation: Option<Moderation>,
    /// Everyone's look, from the server (spec §7.1).
    profiles: HashMap<u64, client::protocol::Profile>,
    /// Names and looks by account (1.2): whoever the server introduced
    /// (`Authors`: someone in the lobby, the authors of a history page,
    /// the other end of a DM) and everyone seen online this session —
    /// so a picture shows for someone offline, and stays when its
    /// owner leaves. Memory only, emptied with the session.
    author_looks: HashMap<client::UserId, profiles::AuthorLook>,
    /// Lobby sessions the server introduced, by account: a picture
    /// names only its session.
    lurkers: HashMap<u64, client::UserId>,
    /// Blobs asked for and not yet here (no double fetches).
    avatar_fetches: HashSet<client::protocol::BlobId>,
    /// The hash of our own avatar as uploaded, once the server has it.
    own_avatar_blob: Option<client::protocol::BlobId>,
    /// Voice channels this server defines (from Init), in id order —
    /// derived from `channel_infos` + `channel_details` + our rank by
    /// `rebuild_channels`.
    pub(crate) channels: Vec<ChannelMeta>,
    /// The wire list as last received (`Init` / `ChannelListUpdated`).
    channel_infos: Vec<client::ChannelInfo>,
    /// Channel a `JoinChannel` is in flight for (the password prompt's
    /// target; also lets a `WrongPassword` reply reopen the prompt).
    pending_channel_join: Option<u16>,
    /// Active screen sharers: `client_id` → (width, height).
    active_sharers: HashMap<u64, (u32, u32)>,
    // Domain state
    pub(crate) users: HashMap<u64, UserState>,
    our_client_id: Option<u64>,
    is_muted: bool,
    is_deafened: bool,
    /// The server's role table (`RoleList`, spec §4), the built-ins
    /// alone until it arrives — custom roles are named by it.
    pub(crate) roles: BTreeMap<client::RoleId, client::protocol::RoleInfo>,
    /// The refusal the server last worded, and when: a post that fails
    /// right after it has been explained (`post_failed_key`).
    said_refusal: Option<(SaidRefusal, Instant)>,
    /// Blocks and reports ([`Safety`]).
    pub(crate) safety: Safety,
    /// Files and pictures on their way ([`Transfers`]).
    pub(crate) transfers: Transfers,
    /// The conversations and what is being written in them
    /// ([`ChatFlow`]); also started afresh when a session opens.
    pub(crate) chat: ChatFlow,
    /// The roles the admin panel's Users tab offers, in the order it
    /// shows them: what a picked index means (`adminui::role_picked`).
    pub(crate) admin_role_ids: Vec<client::RoleId>,
    /// The server's file storage, for the admin panel's Files tab.
    pub(crate) storage: crate::adminui::Storage,
    /// Channel timers, recordings and the Server conversation (1.5).
    pub(crate) live: live::Live,
    /// Channel view: the cameras in our channel (1.5).
    pub(crate) stage: views::Stage,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            command_conv: None,
            typed_command: None,
            permissions: 0,
            our_user_id: None,
            details: HashMap::new(),
            account_sessions: HashMap::new(),
            dm_sounded: HashMap::new(),
            pending_admin: HashMap::new(),
            admin_typed: HashMap::new(),
            server_muted: None,
            text_muted: None,
            oldest_history_id: None,
            channel_details: HashMap::new(),
            telemetry_notes: HashMap::new(),
            moderation: None,
            profiles: HashMap::new(),
            author_looks: HashMap::new(),
            lurkers: HashMap::new(),
            avatar_fetches: HashSet::new(),
            own_avatar_blob: None,
            channels: Vec::new(),
            channel_infos: Vec::new(),
            pending_channel_join: None,
            active_sharers: HashMap::new(),
            users: HashMap::new(),
            our_client_id: None,
            is_muted: false,
            is_deafened: false,
            // Until the server says otherwise.
            server_persistent: true,
            roles: builtin_role_table(),
            said_refusal: None,
            safety: Safety::default(),
            transfers: Transfers::default(),
            chat: ChatFlow::default(),
            admin_role_ids: Vec::new(),
            storage: crate::adminui::Storage::default(),
            live: live::Live::default(),
            stage: views::Stage::default(),
        }
    }
}

/// What the session knows of blocks and reports (`app/safety.rs`).
#[derive(Default)]
pub(crate) struct Safety {
    /// Whom this account blocked on this server, by user id, with
    /// their names: nothing of theirs is shown, their voice never
    /// arrives (the server's side), DMs are refused both ways.
    pub(crate) blocked: HashMap<client::UserId, String>,
    /// The list arrived once this session: later ones are changes.
    blocks_known: bool,
    /// Messages kept out of the chat because a blocked person wrote
    /// them: an edit or a deletion of one says nothing.
    hidden_messages: HashSet<u64>,
    /// The report dialog's subject while it is open.
    report: Option<safety::PendingReport>,
    /// The Reports tab's list as last fetched, for its row actions.
    pub(crate) admin_reports: Vec<client::protocol::ReportSummary>,
}

/// Transfers end with the session: nothing more arrives for them
/// (`AppState::clear_transfers`).
#[derive(Default)]
pub(crate) struct Transfers {
    /// Blobs fetched for a Save, by hash: the name to write them as,
    /// and the row (conversation, message id) whose card shows it.
    pending_downloads: HashMap<client::protocol::BlobId, PendingDownload>,
    /// File uploads in flight, by upload id (spec §7): where they go
    /// once the server has the bytes.
    pending_uploads: HashMap<u32, PendingUpload>,
    /// Files posted and awaiting the server's ack, by client ref: the
    /// conversation and the placeholder row.
    pending_files: HashMap<u32, (Option<client::UserId>, u64)>,
    /// Pictures going up as files (DMs), by upload id: the bytes, to
    /// show our own card as a picture once the post is acked.
    pending_picture_uploads: HashMap<u32, Vec<u8>>,
    /// Pictures posted as files by others, by blob: the rows waiting
    /// for the bytes to become images.
    pub(crate) pending_pictures:
        HashMap<client::protocol::BlobId, Vec<(Option<client::UserId>, u64)>>,
    /// Our own picture posts awaiting their ack, by client ref.
    picture_acks: HashMap<u32, Vec<u8>>,
    /// Our images on their way, in the order sent: each placeholder
    /// row's message id (also the network's token for it), replaced by
    /// our own echo, which comes back in that order. One slot used to
    /// serve them all, and a second send lost the first card.
    image_uploads: std::collections::VecDeque<u64>,
    /// Transfers shown on cards, by (conversation, message id): the
    /// kind (1 up, 2 down) and percent. Rows are rebuilt freely, so
    /// `chat_row_at` reads this rather than the row carrying it.
    shown: HashMap<(Option<client::UserId>, u64), (i32, i32)>,
}

/// The chat's own state for one session (`AppState::reset_chat_flow`).
#[derive(Default)]
pub(crate) struct ChatFlow {
    /// The full text of our own messages by id (rows hold segments):
    /// what the composer starts from on "Edit message".
    own_texts: HashMap<u64, String>,
    /// The composer is rewriting one of our messages.
    editing: Option<Editing>,
    /// An edit / delete we sent, until the server's echo confirms it;
    /// the server is silent when it refuses (too old), so a timer
    /// says so instead.
    pending_edit: Option<u64>,
    pending_delete: Option<u64>,
    /// What the generic confirm dialog is about.
    pending_confirm: Option<Confirm>,
    /// The channel dialog while it is open.
    channel_dialog: Option<ChannelDialog>,
    /// The conversation whose `FetchHistory` page is in flight: its
    /// page goes in front of that list; the general replay after
    /// `Init` is appended.
    // The inner `Option` is the conversation key used throughout this
    // file (`None` = General); the outer one is "a page is in flight".
    #[expect(clippy::option_option)]
    history_page_pending: Option<Option<client::UserId>>,
    pending_dm_sends: HashMap<u32, (Option<client::UserId>, u64)>,
    parked: HashMap<Option<client::UserId>, Conversation>,
    /// DM partners as the Messages section lists them, newest first,
    /// and what the list knows about each.
    dm_order: Vec<client::UserId>,
    dm_meta: HashMap<client::UserId, DmMeta>,
    /// Which conversation the chat pane shows: `None` = General, else
    /// the DM partner (spec §6). `history` / `chat_model` /
    /// `oldest_history_id` are that conversation's; the others are
    /// parked with theirs.
    active_dm: Option<client::UserId>,
    /// The active conversation's "older pages exist" (swapped with it).
    history_more: bool,
    /// General messages that arrived while a DM was open.
    general_unread: u32,
    /// The DM last open in Messages: it opens again there (1.5).
    last_dm: Option<client::UserId>,
}

// struct_excessive_bools: connected and is_testing_mic here, is_muted
// and is_deafened in the session, are independent facts, not an
// encoded state machine — a bitflags/enum would only obscure the call
// sites.
#[allow(clippy::struct_excessive_bools)]
pub struct AppState {
    // Thread handles (own the threads + their channels)
    pub(crate) network: NetworkThreadHandle,
    voice: VoiceThreadHandle,
    screen: ScreenThreadHandle,
    /// Our camera's thread (1.5).
    camera: client::camera::CameraThreadHandle,
    /// The self-view's pixel buffers, filled in turn (`take_camera_preview`).
    self_view: crate::present::PixelRing,
    /// Prepared frames + the forward channel from the present-prep
    /// thread (see present.rs), which owns `screen.event_rx` now.
    present: Arc<crate::present::PresentShared>,
    ui_screen_rx: crossbeam_channel::Receiver<ScreenEvent>,

    /// Server display name (from Init) — prefixes server-originated
    /// system chat lines, same style as the greeting.
    pub server_name: String,
    pub connected: bool,
    pub settings: Settings,
    /// Our Ed25519 identity key (next to settings.json): the login
    /// (spec §3). `None` if it could not be loaded — then there is no
    /// connecting until it can.
    pub client_key: Option<Arc<transport::ClientKey>>,
    next_request_id: u32,
    /// What the open context menu is about: its entries were built
    /// for this target, and a pick resolves against it.
    menu_target: Option<MenuTarget>,
    /// Whose profile is held open, and what its buttons do.
    profile_target: Option<u64>,
    profile_actions: Vec<menu::Action>,
    /// Whom the staff dialog is about.
    staff: Option<Staff>,
    /// What each entry of the open menu does, by `MenuEntry.id`.
    menu_actions: Vec<menu::Action>,
    next_file_upload_id: u32,
    /// Files saved this session, by blob: the card offers Open.
    downloaded: HashMap<client::protocol::BlobId, std::path::PathBuf>,
    /// The active fields hold a conversation that is not on screen
    /// (`with_conversation` borrowed it): what lands there does not
    /// move the pane or count as unseen.
    borrowed_conversation: bool,
    dms_model: Rc<VecModel<DmRow>>,
    /// The rows of `dms_model` the inbox lists.
    inbox_model: Rc<VecModel<i32>>,
    /// Row ids are unique across conversations (images and GIFs are
    /// keyed by them), so the counter lives here, not per history.
    next_row_id: u64,
    /// Our DMs waiting for the server: `client_ref` → (conversation,
    /// placeholder message id).
    next_client_ref: u32,
    /// The connect screen has been reached once: auto-connect and
    /// start-in-tray apply only then, not after a disconnect.
    startup_done: bool,
    /// Our own avatar, decoded once for the rows (spec §7.1).
    pub own_avatar: Option<slint::Image>,
    /// Our look since the server last got it (`profile_changed`).
    profile_sync: profiles::ProfileSync,
    /// Decoded pictures by hash: the on-disk cache, warmed on demand.
    avatar_images: HashMap<client::protocol::BlobId, slint::Image>,
    /// Pictures on the avatar worker (`avatars.rs`), asked for once.
    avatar_decoding: HashSet<client::protocol::BlobId>,
    pub is_testing_mic: bool,
    /// What the network thread reads: what the microphone hears stays
    /// on this device — a test, or the Audio tab's meter out of a voice
    /// room (`sync_voice_room`).
    is_testing_mic_shared: Arc<AtomicBool>,
    /// Settings' Audio tab is on screen: the microphone is open for its
    /// meter wherever we are, connected or not (`set_audio_tab_open`).
    audio_tab_open: bool,

    /// How many were watching our stream at the last stats tick: a
    /// rise plays the viewer-joined sound (`StreamHealth` is the only
    /// word the sharer gets, and it goes to the screen thread).
    stream_viewers_seen: u32,

    // Chat
    history: ChatHistory,
    chat_model: Rc<VecModel<ChatRow>>,
    /// General's activity view (`activity`): joins, leaves, moves,
    /// shares, apart from the conversation. Memory only, this session.
    activity_model: Rc<VecModel<ChatRow>>,
    /// General shows its activity rather than its conversation.
    showing_activity: bool,
    /// GIF players per chat row id (the pictures themselves are in
    /// `pictures.rs`).
    gifs: HashMap<i32, GifPlayer>,
    /// Pending outgoing image awaiting Send/Cancel in the preview.
    pending_preview: Option<PendingPreview>,

    // Roster
    users_model: Rc<VecModel<UserRow>>,
    /// Channel view's tiles (1.5).
    stage_model: Rc<VecModel<ui::StageTile>>,
    /// Each tile's camera picture, by the tile's index.
    stage_frames: Rc<VecModel<slint::Image>>,
    /// When `users_model` is rebuilt.
    roster_sync: profiles::RosterSync,

    // Windows
    pub main: MainWindow,
    /// One-shot for `repaint_on_reveal`: set before showing a hidden
    /// main window (tray Show, reconnect paths).
    main_repaint_arm: Rc<Cell<bool>>,
    /// The main window has been placed once (centred at its first
    /// show); later shows leave it where the user put it.
    main_placed: Cell<bool>,
    /// The name of the server's lobby, its default channel: that row and
    /// whoever is in it stay out of the roster. By name, because ids
    /// renumber on a hot reload.
    pub(crate) lobby_name: Option<String>,
    /// When a phone last said someone started a call (`alerts`): once
    /// per ten minutes at most.
    last_join_notice: Option<Instant>,
    /// What the voice engine was last told: in a voice room (or testing
    /// the microphone, or showing its meter). A phone keeps no
    /// microphone open otherwise (`sync_voice_room`).
    voice_in_room: bool,
    /// What the network was last told ([`AppState::sync_waiting`]).
    waiting: bool,
    /// The cameras' pictures are drawn together ([`CameraPace`]).
    camera_pace: app_core::fps::CameraPace,
    camera_timer: slint::Timer,
    /// What the voice engine was last told about anyone hearing what it
    /// sends (`VoiceControl::SetTransmit`).
    voice_transmit: bool,
    /// What the host was last told keeps the session alive: `Some(in
    /// a room)` while connected (`sync_keep_alive`, D63).
    kept_alive: Option<bool>,
    /// The room to go back to after an automatic reconnect: set when
    /// the connection drops, spent by the next `Init`, cleared by a
    /// deliberate connect or disconnect.
    rejoin_channel: Option<String>,
    /// The oldest audit id the panel has shown ("Load older" pages
    /// before it).
    pub(crate) admin_audit_oldest: Option<u64>,
    /// A notification's conversation asked for before a session was up
    /// (the tap started the app): opened at the session's `Init`.
    pending_notice_dm: Option<String>,
    /// The ids of the Audit tab's rows, newest first, beside its model:
    /// trimming the oldest moves the cursor to the new oldest.
    pub(crate) admin_audit_ids: std::collections::VecDeque<u64>,
    /// What the Settings page needs to undo and to take a field once.
    pub(crate) settings_page: crate::settingsui::PageState,
    /// A setting changed and is not in the file yet (`save_soon`).
    save_timer: slint::Timer,
    /// The stream a phone stopped watching when it went to the
    /// background: asked for again when it comes back (`host_shown`).
    paused_watch: Option<u64>,

    /// The server entry this session connected with (its name): what
    /// an account deletion clears, whatever the default is by then.
    session_server: Option<String>,
    /// The server deleted our account: the removal that follows is
    /// that, not a kick.
    account_deleted: bool,
    viewers: HashMap<u64, Viewer>,
    /// Image-viewer overlay: the chat row shown, and GIF playback
    /// state while that row is an animated GIF.
    pub gallery_row: Option<i32>,
    pub gallery_gif: Option<GifPlayer>,
    /// GIF playback for the *send preview* overlay (the FLTK preview
    /// animated GIFs too).
    pub preview_gif: Option<GifPlayer>,

    // Update flow
    update_version: Option<String>,
    update_zip_path: Option<String>,
    download_cancelled: Arc<AtomicBool>,

    // Device hot-reload polling
    /// The devices Settings' two pickers are showing, in their order:
    /// what a picked index means (`settingsui::refresh_devices`).
    pub picker_inputs: Vec<String>,
    pub picker_outputs: Vec<String>,
    pub(crate) last_input_devices: Vec<(String, bool)>,
    pub(crate) last_output_devices: Vec<(String, bool)>,
    /// The two lists hold a look at the devices: before the first one
    /// nothing is missing, and nothing has come or gone.
    devices_known: bool,
    /// A look is under way on its thread (`poll_devices`).
    device_poll_running: bool,
    /// The picked microphone / output is unplugged, and the engine
    /// plays and records on the default until it is back; the pick
    /// stays in Settings (`AppState::engine_input`, review 2026-10 P2-9).
    pub(crate) input_standin: bool,
    pub(crate) output_standin: bool,

    // Own-process CPU between two looks, for the connection's numbers.
    usage: app_core::usage::CpuMeter,

    hotkeys: Option<HotkeyManager>,
    pub keybind_recording: Option<usize>,

    // Timers. Each is a field, started and stopped with what it
    // serves: a timer nobody can name is a timer nobody stops.
    /// Audio device poll, 10 s, while `devices::device_poll_wanted`.
    device_timer: slint::Timer,
    /// The sharer's stats line, 1 s, only while sharing.
    stream_stats_timer: slint::Timer,
    /// When Channel view's tiles would change by themselves.
    stage_timer: slint::Timer,
    /// The connection's last health report, and whether its numbers are
    /// being read.
    link: Option<stats::LinkSample>,
    link_details: bool,
    /// The update download's progress bar, 200 ms, only while it
    /// downloads.
    pub update_progress_timer: slint::Timer,
    error_timer: slint::Timer,
    /// The Settings section the toast on screen names: a click opens it.
    toast_section: Option<i32>,
    /// Ends the wait for the general chat's replay after a connect
    /// (`begin_chat_settling`); single-shot, only while it waits.
    chat_settle_timer: slint::Timer,
    /// Backoff before an automatic reconnect after a transient loss.
    reconnect_timer: slint::Timer,
    /// Consecutive automatic reconnects since the last successful
    /// admission; capped so a dead server does not spin forever.
    reconnect_attempts: u32,
    /// The next `show_connect_phase` is a reconnect's pause, not the
    /// end of the session: the host's keep-alive (Android's foreground
    /// service) stays on through it (D34).
    reconnect_hold: bool,
    pub meter_timer: slint::Timer,
    /// The single animation ticker driving every playing GIF (chat
    /// rows + the viewer overlay). Runs only while something plays.
    gif_ticker: slint::Timer,
    /// The channel timers' second (1.5, `app::live`).
    clock_timer: slint::Timer,
    /// When the animation ticker last ran: its next step is the time
    /// since (`gif_tick`).
    gif_last_tick: Option<Instant>,
    /// What ends with the connection ([`Session`]).
    pub(crate) session: Session,
}

/// The worker threads, as `spawn_workers` starts them.
struct Workers {
    voice: VoiceThreadHandle,
    screen: ScreenThreadHandle,
    network: NetworkThreadHandle,
    present: Arc<crate::present::PresentShared>,
    screen_fwd_rx: crossbeam_channel::Receiver<ScreenEvent>,
    camera: client::camera::CameraThreadHandle,
}

/// Spawn the worker threads. Network needs `voice_tx/screen_tx` to
/// route hot-path packets, so channels are created up front. The wake
/// callback is how workers nudge the Slint loop — the only reference
/// to the wake mechanism they ever get.
fn spawn_workers(is_testing_mic_shared: &Arc<AtomicBool>) -> Workers {
    let wake_fn: client::WakeFn = Arc::new(wake);
    // Both state channels are unbounded: neither the network thread nor
    // the UI may ever wait for the other. With both
    // directions bounded at 256 and blocking sends both ways, a UI 256
    // messages behind (a join burst on a big server during a slow drain)
    // blocked the network thread on its send, while a UI handler sending
    // a command (a `FetchBlob` per avatar) blocked on the full command
    // channel the network thread no longer drained: a deadlock that
    // froze the window until the session timed out. Only state travels
    // on these two. Received media goes to the voice and screen threads;
    // our share's frames and sound go out on `media_tx`, bounded and
    // filled by `try_send`, so a burst of video drops frames instead of
    // queueing in front of a command.
    let (network_tx, network_control_rx) = crossbeam_channel::unbounded::<NetworkControl>();
    let (network_msg_tx, network_msg_rx) = crossbeam_channel::unbounded::<NetworkMessage>();
    let (media_tx, media_rx) = crossbeam_channel::bounded(client::network::MEDIA_QUEUE);

    let voice = VoiceThreadHandle::spawn(
        network_tx.clone(),
        is_testing_mic_shared.clone(),
        wake_fn.clone(),
    );
    // No wake for the screen thread: the present thread below reads its
    // events and wakes the UI.
    // Our camera (1.5): asleep until it is turned on; its frames go out
    // on the same bounded media channel as the share's.
    let camera = client::camera::CameraThreadHandle::spawn(media_tx.clone(), wake_fn.clone());
    let screen = ScreenThreadHandle::spawn(network_tx.clone(), media_tx);
    crate::present::attach_screen(screen.tx.clone());
    // Present-prep thread: takes over screen.event_rx (the UI drain
    // must not read it), converts or copies the newest frame of each
    // stream into the UI's pixel buffer off the UI thread, forwards
    // non-frame events back via this channel.
    let present_shared = Arc::new(crate::present::PresentShared::default());
    let (screen_fwd_tx, screen_fwd_rx) = crossbeam_channel::unbounded();
    crate::present::spawn(
        screen.event_rx.clone(),
        screen_fwd_tx,
        Arc::clone(&present_shared),
        screen.shared.present.clone(),
        wake_fn.clone(),
    );
    let network = NetworkThreadHandle::spawn(
        network_tx,
        client::network::NetworkInputs {
            control: network_control_rx,
            media: media_rx,
        },
        network_msg_tx,
        network_msg_rx,
        voice.tx.clone(),
        screen.tx.clone(),
        wake_fn,
    );
    Workers {
        voice,
        screen,
        network,
        present: present_shared,
        screen_fwd_rx,
        camera,
    }
}

/// Prefer the Skia renderer when compiled in: femtovg (the default)
/// can't rasterize many color-emoji glyph formats, which shows as tofu
/// boxes in the emoji palette. Skia renders them all. (Android's
/// backend is Skia already and is installed by the host before `run`;
/// the iOS host selects winit + Skia on Metal itself, IOS-SPEC.md D7 —
/// the CPU raster choice below is a Windows answer that would cost a
/// phone its battery and its 120 Hz.)
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn select_renderer() {
    // An explicit SLINT_BACKEND still wins — the no-rebuild escape
    // hatch (`winit-software` forces the basic software renderer;
    // testing backends work too).
    if std::env::var_os("SLINT_BACKEND").is_some() {
        return;
    }

    // Skia on its CPU raster backend ("skia-software"): presents via
    // softbuffer, so no OpenGL/Metal/D3D surface ever exists — nothing
    // for Windows Game Mode or GPU driver suites to classify as a game
    // — while Skia's text stack still rasterizes color-emoji glyphs
    // (palette AND inline chat text) and hints fonts properly, the two
    // things Slint's basic software renderer cannot do. The ~150 MB
    // RSS overhead measured with the old GPU Skia build came from the
    // GL context + Ganesh caches; the raster backend skips all of it.
    // With the desktop's windows made without the system's frame.
    let backend = || {
        let selector = slint::BackendSelector::new();
        #[cfg(feature = "desktop")]
        let selector = selector.with_winit_window_attributes_hook(crate::titlebar::attributes);
        selector
    };
    if backend()
        .renderer_name("skia-software".into())
        .select()
        .is_ok()
    {
        return;
    }
    warn!("Skia raster renderer unavailable, falling back to the basic software renderer");
    if let Err(e) = backend().renderer_name("software".into()).select() {
        warn!("Software renderer unavailable, using the default: {e}");
    }
}

/// Build everything and run the event loop until quit.
pub fn run() {
    // On Android the host has already installed Slint's Android backend
    // (`slint::android::init`, with Skia), and the iOS host has selected
    // winit + Skia; a second selection would only fail and log.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    select_renderer();
    let is_testing_mic_shared = Arc::new(AtomicBool::new(false));
    let Workers {
        voice,
        screen,
        network,
        present: present_shared,
        screen_fwd_rx,
        camera,
    } = spawn_workers(&is_testing_mic_shared);

    let settings = Settings::load();
    apply_log_level(&settings);
    // Before any connection: no telemetry leaves when it is off.
    client::network::set_telemetry_allowed(settings.privacy.send_telemetry);
    // Once per launch, and a no-op after the first: a folder of chat
    // pictures can take a while to delete.
    let _ = std::thread::Builder::new()
        .name("cache-cleanup".into())
        .spawn(|| {
            client::config::remove_old_avatar_cache();
            client::config::prune_avatar_cache();
            // Saves a quit cut short: nothing resumes them.
            let _ = std::fs::remove_dir_all(client::config::partial_downloads_dir());
            // What an update cut short left beside the app.
            crate::updater::clean_leftovers();
        });

    // Localize before any UI is built. None = follow the OS locale.
    let locale = i18n::init(settings.language.as_deref());
    info!("Locale: {locale}");

    let main = MainWindow::new().expect("failed to create the main window");
    apply_host_insets(&main);
    #[cfg(feature = "desktop")]
    crate::titlebar::wire(&main);

    // Saved size only; the position is decided at the first show
    // (centred on the monitor, see `center_on_monitor`). A phone's
    // window is the screen: nothing to size there.
    // Saved px dimensions; i32→f32 precision is irrelevant at window
    // scale.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    main.window().set_size(slint::LogicalSize::new(
        settings.window.width.max(360) as f32,
        settings.window.height.max(400) as f32,
    ));

    let chat_model = Rc::new(VecModel::<ChatRow>::default());
    let users_model = Rc::new(VecModel::<UserRow>::default());
    let dms_model = Rc::new(VecModel::<DmRow>::default());
    let inbox_model = Rc::new(VecModel::<i32>::default());
    main.global::<State>()
        .set_dms(ModelRc::from(dms_model.clone()));
    main.global::<State>()
        .set_inbox(ModelRc::from(inbox_model.clone()));
    main.global::<State>()
        .set_chat(ModelRc::from(chat_model.clone()));
    main.global::<State>()
        .set_users(ModelRc::from(users_model.clone()));
    let stage_model = Rc::new(VecModel::<ui::StageTile>::default());
    main.global::<State>()
        .set_stage_tiles(ModelRc::from(stage_model.clone()));
    let stage_frames = Rc::new(VecModel::<slint::Image>::default());
    main.global::<State>()
        .set_stage_frames(ModelRc::from(stage_frames.clone()));

    // The emoji palette — straight from the shared catalog.
    let emoji_rows: Vec<ui::EmojiRow> = app_core::emoji::palette()
        .into_iter()
        .map(|(name, glyph)| ui::EmojiRow {
            code: name.into(),
            glyph: glyph.into(),
        })
        .collect();
    main.global::<State>()
        .set_emoji(ModelRc::new(VecModel::from(emoji_rows)));

    let state = Rc::new(RefCell::new(AppState {
        network,
        voice,
        screen,
        camera,
        self_view: crate::present::PixelRing::default(),
        server_name: String::new(),
        connected: false,
        client_key: client::config::load_client_key(),
        next_request_id: 1,
        menu_target: None,
        profile_target: None,
        profile_actions: Vec::new(),
        staff: None,
        menu_actions: Vec::new(),
        next_file_upload_id: FILE_UPLOAD_BASE,
        downloaded: HashMap::new(),
        borrowed_conversation: false,
        dms_model,
        inbox_model,
        next_row_id: 0,
        next_client_ref: 1,
        startup_done: false,
        own_avatar: None,
        profile_sync: profiles::ProfileSync::default(),
        avatar_images: HashMap::new(),
        avatar_decoding: HashSet::new(),
        settings,
        is_testing_mic: false,
        is_testing_mic_shared,
        audio_tab_open: false,
        stream_viewers_seen: 0,
        history: ChatHistory::new(),
        chat_model,
        activity_model: Rc::new(VecModel::default()),
        showing_activity: false,
        gifs: HashMap::new(),
        pending_preview: None,
        users_model,
        stage_model,
        stage_frames,
        roster_sync: profiles::RosterSync::default(),
        main,
        main_repaint_arm: Rc::new(Cell::new(false)),
        main_placed: Cell::new(false),
        lobby_name: None,
        last_join_notice: None,
        voice_in_room: true,
        waiting: false,
        camera_pace: app_core::fps::CameraPace::default(),
        camera_timer: slint::Timer::default(),
        voice_transmit: true,
        kept_alive: None,
        rejoin_channel: None,
        admin_audit_oldest: None,
        pending_notice_dm: None,
        admin_audit_ids: std::collections::VecDeque::new(),
        settings_page: crate::settingsui::PageState::default(),
        save_timer: slint::Timer::default(),
        paused_watch: None,
        session_server: None,
        account_deleted: false,
        viewers: HashMap::new(),
        gallery_row: None,
        gallery_gif: None,
        preview_gif: None,
        update_version: None,
        update_zip_path: None,
        download_cancelled: Arc::new(AtomicBool::new(false)),
        picker_inputs: Vec::new(),
        picker_outputs: Vec::new(),
        last_input_devices: Vec::new(),
        last_output_devices: Vec::new(),
        devices_known: false,
        device_poll_running: false,
        input_standin: false,
        output_standin: false,
        present: present_shared,
        ui_screen_rx: screen_fwd_rx,
        usage: app_core::usage::CpuMeter::new(),
        hotkeys: None,
        keybind_recording: None,
        device_timer: slint::Timer::default(),
        stream_stats_timer: slint::Timer::default(),
        stage_timer: slint::Timer::default(),
        link: None,
        link_details: false,
        update_progress_timer: slint::Timer::default(),
        error_timer: slint::Timer::default(),
        toast_section: None,
        chat_settle_timer: slint::Timer::default(),
        reconnect_hold: false,
        reconnect_timer: slint::Timer::default(),
        reconnect_attempts: 0,
        meter_timer: slint::Timer::default(),
        gif_ticker: slint::Timer::default(),
        clock_timer: slint::Timer::default(),
        gif_last_tick: None,
        session: Session::default(),
    }));

    APP.with(|a| *a.borrow_mut() = Some(state.clone()));

    {
        let mut st = state.borrow_mut();

        // Global hotkeys live on the main thread (the OS wants their
        // registration there); they arm at connect.
        st.hotkeys = Some(HotkeyManager::new(&st.settings, Arc::new(wake)));

        st.push_tr();
        st.push_connect_fields();
        st.apply_look();
        st.main.global::<State>().set_phase(Phase::Splash);
    }

    wire_logic(&state);
    // Settings and the admin panel are pages of the main window on
    // every host (ANDROID-SPEC.md D22, D71): their callbacks are wired
    // once, here.
    crate::settingsui::wire_page(&state.borrow().main);
    crate::adminui::wire_page(&state.borrow().main);
    if SINGLE_WINDOW_HOST {
        // One window means a phone: touch, a soft keyboard, Back.
        state.borrow().main.global::<State>().set_touch_host(true);
        // The stream viewer is a page there too (D23); the desktop
        // keeps its windows.
        crate::viewers::wire_page(&state.borrow().main);
    }
    // iOS apps never end themselves (IOS-SPEC.md D29).
    if !HOST_CAN_QUIT {
        state.borrow().main.global::<State>().set_can_quit(false);
    }

    // "Start in the tray": the window stays hidden until the tray icon
    // shows it (only meaningful when the tray is compiled in).
    let start_hidden = {
        let st = state.borrow();
        st.settings.startup.start_minimized && cfg!(feature = "tray")
    };
    if start_hidden {
        state.borrow_mut().set_app_shown(false);
    } else {
        let mut st = state.borrow_mut();
        st.main.show().expect("failed to show the main window");
        st.place_main_once();
        // After the window: its first look at the devices is a round
        // trip to every driver.
        st.sync_device_timer();
    }
    {
        let weak = state.borrow().main.as_weak();
        let armed = state.borrow().main_repaint_arm.clone();
        repaint_on_reveal(
            state.borrow().main.window(),
            true,
            armed,
            move || {
                if let Some(main) = weak.upgrade() {
                    main.set_repaint_flip(!main.get_repaint_flip());
                    #[cfg(feature = "desktop")]
                    crate::titlebar::follow(&main);
                }
                // Shown again: what waited for that (the roster, playing
                // GIFs). Deferred: this runs inside winit's dispatch.
                let _ = slint::invoke_from_event_loop(|| with_current(AppState::came_into_view));
            },
            |hidden| {
                // Minimized or covered: what only draws waits (the chat's
                // follow, review 2026-10 P1-3); uncovered, `came_into_view`.
                if hidden {
                    let _ = slint::invoke_from_event_loop(|| {
                        with_current(|app| app.set_app_shown(false));
                    });
                }
            },
        );
    }
    {
        let mut st = state.borrow_mut();
        st.reload_own_avatar();
        st.push_ui_prefs();
        // A phone has no key to hold: push-to-talk there would keep the
        // microphone shut for good (the picker no longer offers it, but
        // a settings file may still say so).
        if SINGLE_WINDOW_HOST {
            st.settings.audio.push_to_talk = false;
        }
        st.apply_push_to_talk();
    }
    // The version check gates the splash; without it, straight to the
    // connect screen (and whatever startup asks for there).
    if state.borrow().settings.startup.check_updates {
        crate::updater::spawn_version_check();
    } else {
        state.borrow_mut().show_connect_phase();
    }

    // Tray icon: created from inside the running event loop (macOS
    // wants the NSApplication loop live before status items appear).
    #[cfg(feature = "tray")]
    slint::Timer::single_shot(Duration::from_millis(1), || {
        with_current(tray::setup);
    });

    // The loop keeps running while every window is hidden (tray) —
    // the FLTK build needed an off-screen sentinel window for this.
    slint::run_event_loop_until_quit().expect("event loop failed");

    // Loop exited (quit_event_loop called). Clean shutdown. (Never
    // reached on iOS: UIKit owns the process and the loop does not
    // return — the host calls `persist_for_background` instead.)
    let st = state;
    APP.with(|a| a.borrow_mut().take());
    st.borrow_mut().shutdown();
}

// ── Callback wiring ─────────────────────────────────────────────────────

/// What a dragged user row carries (inside the opaque
/// `slint::DataTransfer`): the client id, nothing else.
struct DragUser(u64);

/// A standing text restriction from the server: `until` is its expiry
/// in ms, `None` when it has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TextMute {
    until: Option<u64>,
}

/// The log level from the settings, unless `RUST_LOG` is set (then the
/// environment decides and the setting is ignored).
pub(crate) fn apply_log_level(settings: &Settings) {
    if std::env::var_os("RUST_LOG").is_none() {
        log::set_max_level(settings.logging.level_filter());
    }
}

/// Un-minimize and focus a shown window: `show()` alone leaves one
/// that is merely behind others or minimized where it is.
#[cfg(feature = "desktop")]
pub(crate) fn raise_window(win: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    win.with_winit_window(|w| {
        w.set_minimized(false);
        w.focus_window();
    });
}

/// One window, always in front: nothing to raise.
#[cfg(not(feature = "desktop"))]
pub(crate) fn raise_window(_win: &slint::Window) {}

/// Fills the screen on a phone: nothing to centre.
#[cfg(not(feature = "desktop"))]
fn center_on_monitor(_win: &slint::Window) {}

/// Put a shown window in the middle of the monitor it is on (the
/// primary one if winit cannot tell). Physical pixels throughout, so
/// mixed-DPI setups land where they look centred.
#[cfg(feature = "desktop")]
fn center_on_monitor(win: &slint::Window) {
    use slint::winit_030::winit::dpi::PhysicalPosition;
    use slint::winit_030::WinitWindowAccessor;
    win.with_winit_window(|w| {
        let Some(monitor) = w.current_monitor().or_else(|| w.primary_monitor()) else {
            return;
        };
        let area = monitor.size();
        let origin = monitor.position();
        let size = w.outer_size();
        let centred = |start: i32, room: u32, extent: u32| {
            let slack = (i64::from(room) - i64::from(extent)).max(0) / 2;
            i32::try_from(i64::from(start) + slack).unwrap_or(start)
        };
        w.set_outer_position(PhysicalPosition::new(
            centred(origin.x, area.width, size.width),
            centred(origin.y, area.height, size.height),
        ));
    });
}

/// Run `f` against the live app (UI thread only). No-op after shutdown.
pub fn with_current(f: impl FnOnce(&mut AppState)) {
    let app = APP.with(|a| a.borrow().clone());
    if let Some(app) = app {
        enter(&app, f);
    }
}

/// Run `f` on the app, unless a call is already running on it. Slint
/// delivers some callbacks from inside another — a function invoked on
/// the window that edits a field, whose `edited` then calls back — and
/// the second one finds the state borrowed. That was a `borrow_mut`
/// panic, which a release build turns into an abort; a developer's
/// build still stops there, a user's drops the inner call and says so
/// in the log.
fn enter(app: &RefCell<AppState>, f: impl FnOnce(&mut AppState)) {
    if let Ok(mut app) = app.try_borrow_mut() {
        f(&mut app);
    } else {
        debug_assert!(false, "a UI callback re-entered the app state");
        error!("a UI callback arrived while another was running; dropped");
    }
}

/// The host is going into the background, where the OS may end the
/// process without `run` ever returning (iOS always: `UIKit` owns the
/// loop; IOS-SPEC.md §4.3): write the settings now, as the tray's Quit
/// does. UI thread only; a no-op before the app exists.
pub fn persist_for_background() {
    with_current(AppState::save_settings_now);
}

/// [`persist_for_background`] from another thread that is about to end
/// the process (the updater). Returns once the file is written, or after
/// two seconds if the UI thread does not answer.
#[cfg(feature = "desktop")]
pub(crate) fn persist_from_worker() {
    let (done, wait) = crossbeam_channel::bounded(1);
    let asked = slint::invoke_from_event_loop(move || {
        persist_for_background();
        let _ = done.send(());
    });
    if asked.is_ok() && wait.recv_timeout(Duration::from_secs(2)).is_err() {
        error!("the settings were not written before the restart");
    }
}

#[allow(clippy::too_many_lines)]
fn wire_logic(state: &Rc<RefCell<AppState>>) {
    let st = state.borrow();
    let logic = st.main.global::<Logic>();

    // ── Connect view ────────────────────────────────────────────
    logic.on_connect_clicked(move || {
        with_current(|app| {
            let nickname = app.main.global::<State>().get_nickname().to_string();
            if nickname.trim().is_empty() {
                app.show_error(&t!("nickname-error"));
            } else {
                app.rejoin_channel = None; // a deliberate connect lands in the lobby
                app.handle_connect(&nickname);
            }
        });
    });
    logic.on_connect_server_selected(move |index| {
        with_current(|app| {
            // The dropdown pick becomes the default server — one
            // source of truth with the Servers tab's radio.
            if let Some(entry) = usize::try_from(index)
                .ok()
                .and_then(|i| app.settings.servers.get(i))
            {
                app.settings.server = entry.name.clone();
                app.save_settings();
            }
            // A pending invite prompt referred to the previous server.
            app.clear_connect_verdicts();
            crate::settingsui::refresh_servers(app);
        });
    });
    logic.on_edit_servers(move || {
        with_current(|app| {
            crate::settingsui::open_on(app, Some(crate::settingsui::TAB_SERVERS));
        });
    });
    logic.on_open_settings(move || {
        with_current(crate::settingsui::open);
    });
    logic.on_quit(move || with_current(|app| app.leave_app(Leaving::Quit)));

    // ── Sidebar ─────────────────────────────────────────────────
    logic.on_toggle_mute(move || with_current(AppState::handle_toggle_mute));
    logic.on_toggle_deafen(move || with_current(AppState::handle_toggle_deafen));
    logic.on_toggle_share(move || with_current(AppState::handle_toggle_screenshare));
    logic.on_hang_up(move || with_current(AppState::hang_up));

    // ── Roster hover (the profile card) ──────────────────────────
    logic.on_user_card_shown(move |index| {
        with_current(|app| app.user_card_shown(index));
    });
    logic.on_author_hovered(move |name, hovering| {
        with_current(|app| app.author_hovered(name.as_str(), hovering));
    });

    // ── Context menus (app-core `menu` builds, the overlay draws) ──
    logic.on_user_context(move |index, x, y| {
        with_current(|app| app.open_user_menu(index, x, y));
    });
    // Drag a user onto a channel: the payload is our own type inside
    // the opaque transfer, so nothing is parsed on the way back.
    // The payload is built from the row's own client id, never from
    // its index: the binding is cached per row, and after the roster
    // reshuffles (someone moved) an index-keyed payload would carry
    // whoever sat in that slot before.
    logic.on_user_drag_data(move |lo, hi| {
        let mut data = slint::DataTransfer::default();
        let id = roster::join_id(lo, hi);
        if id != 0 {
            data.set_user_data(Rc::new(DragUser(id)));
        }
        data
    });
    let w = Rc::downgrade(state);
    logic.on_can_drop_user(move |data, channel_index| {
        w.upgrade()
            .is_some_and(|rc| rc.borrow().drop_target(&data, channel_index).is_some())
    });
    logic.on_drop_user(move |data, channel_index| {
        with_current(|app| {
            if let Some((client_id, channel_id)) = app.drop_target(&data, channel_index) {
                app.move_user_to(client_id, channel_id);
            }
            // The menu a finger opened on its way to the drag, if any.
            app.close_menu();
        });
    });
    // The LIVE chip: one click opens the sharer's viewer (or brings
    // it forward), no menu needed.
    logic.on_watch_user(move |index| {
        with_current(|app| {
            if let Some(id) = app.user_id_at(index)
                && Some(id) != app.session.our_client_id
            {
                app.handle_watch_peer(id);
            }
        });
    });
    logic.on_row_context(move |row, selecting, long, x, y| {
        with_current(|app| app.open_row_menu(&row, selecting, long, x, y));
    });
    logic.on_composer_context(move |x, y, cursor, anchor| {
        with_current(|app| {
            // The selection as the click found it: the menu takes the
            // focus, and a text input drops its selection with it.
            let cursor = usize::try_from(cursor).unwrap_or(0);
            let anchor = usize::try_from(anchor).unwrap_or(0);
            app.show_menu(
                menu::composer_menu(cursor != anchor),
                MenuTarget::Composer { cursor, anchor },
                x,
                y,
            );
        });
    });
    logic.on_menu_activated(move |id| {
        with_current(|app| app.menu_activated(id));
    });
    logic.on_menu_volume_changed(move |volume| {
        with_current(|app| app.menu_volume(volume, false));
    });
    logic.on_menu_volume_released(move |volume| {
        with_current(|app| app.menu_volume(volume, true));
    });
    logic.on_menu_volume_reset(move || with_current(AppState::menu_volume_reset));
    logic.on_menu_closed(move || with_current(AppState::close_menu));
    logic.on_profile_picked(move |id| with_current(|app| app.profile_picked(id)));
    logic.on_profile_closed(move || with_current(AppState::close_profile));
    logic.on_staff_picked(move |id| with_current(|app| app.staff_picked(id)));
    logic.on_staff_move(move |index| with_current(|app| app.staff_move(index)));
    logic.on_staff_role(move |index| with_current(|app| app.staff_role(index)));
    logic.on_staff_closed(move || with_current(AppState::close_staff));
    logic.on_dialog_closed(move || with_current(|app| app.main.invoke_focus_composer()));

    logic.on_dm_clicked(move |index| {
        with_current(|app| {
            if let Some(user) = usize::try_from(index)
                .ok()
                .and_then(|i| app.session.chat.dm_order.get(i).copied())
            {
                app.dm_opened(user);
            }
        });
    });
    logic.on_sidebar_resized(move |width| with_current(|app| app.sidebar_resized(width)));
    // ── 1.5: the view bar, Channel view, recordings ─────────────
    logic.on_view_picked(move |view| with_current(|app| app.view_picked(view)));
    logic.on_pane_back(move || with_current(AppState::pane_back));
    logic.on_chat_back(move || with_current(AppState::pane_back));
    logic.on_stage_capacity(move |count| with_current(|app| app.stage_capacity(count)));
    logic.on_tile_activated(move |index, x, y| {
        with_current(|app| app.tile_activated(index, x, y));
    });
    logic.on_roster_activated(move |index, x, y| {
        with_current(|app| app.roster_activated(index, x, y));
    });
    logic.on_flip_camera(move || with_current(AppState::flip_camera));
    logic.on_link_details_shown(move |shown| with_current(|app| app.link_details_shown(shown)));
    logic.on_dm_filter_changed(move || with_current(AppState::rebuild_dms_model));
    logic.on_stage_shown(move |shown| with_current(|app| app.stage_shown(shown)));
    logic.on_tile_context(move |index, x, y| with_current(|app| app.open_user_menu(index, x, y)));
    logic.on_channel_stop_recording(move |channel| {
        with_current(|app| {
            if let Ok(channel) = u16::try_from(channel) {
                app.ask_stop_recording(channel);
            }
        });
    });
    logic.on_channel_start_recording(move |channel| {
        with_current(|app| {
            if let Ok(channel) = u16::try_from(channel) {
                app.start_recording(channel);
            }
        });
    });
    logic.on_toggle_camera(move || with_current(AppState::toggle_camera));
    logic.on_file_open(move |row_id| with_current(|app| app.file_open(row_id)));
    logic.on_file_cancel(move |row_id| with_current(|app| app.file_cancel(row_id)));
    logic.on_dm_closed(move |index| {
        with_current(|app| {
            if let Some(user) = usize::try_from(index)
                .ok()
                .and_then(|i| app.session.chat.dm_order.get(i).copied())
            {
                app.close_dm(user);
            }
        });
    });
    logic.on_moderation_confirm(move || with_current(AppState::confirm_moderation));
    logic.on_moderation_cancel(move || with_current(AppState::cancel_moderation));
    logic.on_report_send(move || with_current(AppState::report_send));
    logic.on_report_cancel(move || with_current(AppState::report_cancel));
    logic.on_general_view(move |activity| with_current(|app| app.set_general_view(activity)));

    // ── Chat ────────────────────────────────────────────────────
    logic.on_send_message(move || with_current(AppState::send_current_message));
    logic.on_draft_edited(move || {
        with_current(|app| {
            // Control characters go the moment they appear. The length
            // is not touched: a draft too long keeps its text, and the
            // counter says so (`draft_length`).
            let s = app.main.global::<State>();
            let draft = s.get_draft().to_string();
            let cleaned = app_core::chat::scrub_control_chars(&draft);
            if cleaned != draft {
                s.set_draft(cleaned.into());
            }
        });
    });
    // Called from the composer's binding on each change of the draft, so
    // it may not borrow the app.
    logic.on_draft_length(|draft| draft_length(&draft));
    logic.on_edit_last(move || with_current(AppState::edit_last));
    logic.on_attach_image(move || {
        let mut picked = None;
        with_current(|app| picked = Some(app.picking_for()));
        if let Some(picked) = picked {
            media::attach_image_from_disk(picked);
        }
    });
    logic.on_clear_chat(move || {
        with_current(AppState::ask_clear_chat);
    });
    logic.on_composer_newline(move |cursor, anchor| {
        with_current(|app| {
            let s = app.main.global::<State>();
            let (text, pos) = app_core::composer::insert_newline(
                s.get_draft().as_str(),
                usize::try_from(cursor).unwrap_or(0),
                usize::try_from(anchor).unwrap_or(0),
            );
            s.set_draft(text.into());
            app.main.invoke_composer_set_cursor(pos as i32);
        });
    });
    logic.on_composer_line_edge(move |cursor, to_end| {
        with_current(|app| {
            let s = app.main.global::<State>();
            let pos = app_core::composer::line_edge(
                s.get_draft().as_str(),
                usize::try_from(cursor).unwrap_or(0),
                to_end,
            );
            app.main.invoke_composer_set_cursor(pos as i32);
        });
    });
    logic.on_composer_doc_end(move || {
        with_current(|app| {
            let len = app.main.global::<State>().get_draft().len();
            app.main.invoke_composer_set_cursor(len as i32);
        });
    });
    logic.on_type_through(move |text| {
        // Only what a person would have typed: one printable
        // character, not a special key (Slint names those with
        // private-use code points) or a control character. Anything
        // else is the row's (`false`).
        let printable = text.chars().count() == 1
            && text
                .chars()
                .all(|c| !c.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&c));
        if !printable {
            return false;
        }
        with_current(|app| {
            let s = app.main.global::<State>();
            let mut draft = s.get_draft().to_string();
            draft.push_str(text.as_str());
            s.set_draft(draft.into());
            app.main.invoke_focus_composer();
            let len = s.get_draft().len();
            app.main.invoke_composer_set_cursor(len as i32);
        });
        true
    });
    logic.on_emoji_picked(move |glyph| {
        with_current(|app| {
            let s = app.main.global::<State>();
            let mut draft = s.get_draft().to_string();
            draft.push_str(glyph.as_str());
            s.set_draft(draft.into());
            app.main.invoke_focus_composer();
        });
    });
    logic.on_paste_rich(move || {
        with_current(media::paste_into_chat);
    });
    logic.on_link_clicked(|url| open_web_link(&url));
    logic.on_file_save(move |row_id| with_current(|app| app.file_save(row_id)));
    // Called from the pane's bindings, while it lays out or draws: the
    // store is not the app, which may be mid-call.
    logic.on_chat_picture(|row_id, _rev| crate::pictures::preview(row_id));
    logic.on_row_open_image(move |row_id| {
        with_current(|app| crate::viewers::open_gallery(app, row_id));
    });
    logic.on_viewer_step(move |dir| {
        with_current(|app| crate::viewers::step_gallery(app, dir));
    });
    logic.on_viewer_save(move || {
        with_current(|app| {
            if let Some(id) = app.gallery_row {
                media::save_image_dialog(app, id);
            }
        });
    });
    logic.on_viewer_copy(move || {
        with_current(|app| {
            if let Some(id) = app.gallery_row {
                media::copy_image(app, id);
            }
        });
    });
    logic.on_viewer_close(move || {
        with_current(crate::viewers::close_gallery);
    });
    logic.on_gif_hover(move |row_id, entering| {
        with_current(|app| app.gif_hover(row_id, entering));
    });
    logic.on_edit_cancel(move || with_current(AppState::edit_cancel));
    logic.on_load_earlier(move || with_current(|app| app.load_earlier(50)));
    logic.on_confirm_accept(move || with_current(AppState::confirm_accept));
    logic.on_confirm_cancel(move || with_current(AppState::confirm_cancel));
    logic.on_toast_dismiss(move || {
        with_current(|app| {
            app.error_timer.stop();
            app.main.global::<State>().set_error_text("".into());
            if let Some(section) = app.toast_section.take() {
                crate::settingsui::open_on(app, Some(section));
            }
        });
    });

    // ── Image preview overlay ───────────────────────────────────
    logic.on_preview_send(move || with_current(AppState::preview_send));
    logic.on_preview_cancel(move || with_current(AppState::preview_cancel));

    // ── Screen share dialog ─────────────────────────────────────
    logic.on_start_share(move |monitor_index, quality_index, everyone| {
        with_current(|app| {
            let monitor_index = usize::try_from(monitor_index).unwrap_or(0);
            let quality = usize::try_from(quality_index)
                .ok()
                .and_then(|i| video::Quality::ALL.get(i))
                .copied()
                .unwrap_or(video::Quality::FHD30);
            // Remember the choices: the dialog pre-fills from these
            // next time, and the share hotkey starts a stream with
            // them directly when Baucord isn't the focused window.
            app.settings.share.quality = quality.key().to_string();
            app.settings.share.monitor = u32::try_from(monitor_index).ok();
            app.settings.share.everyone = everyone;
            app.save_settings();
            video::capture::set_pointer_shown(app.settings.share.pointer);
            app.screen
                .tx
                .send(ScreenControl::StartSharing {
                    quality,
                    monitor_index,
                    scope: if everyone {
                        client::ShareScope::Everyone
                    } else {
                        client::ShareScope::Channel
                    },
                    encoder: app.share_encoder(),
                    gpu_priority: app.settings.share.gpu_priority,
                })
                .ok();
        });
    });

    // ── Voice channels ──────────────────────────────────────────
    logic.on_channel_clicked(move |channel_id| {
        with_current(|app| {
            if let Ok(id) = u16::try_from(channel_id) {
                app.channel_clicked(id);
            }
        });
    });
    logic.on_channel_password_ok(move || {
        with_current(AppState::channel_password_ok);
    });
    logic.on_channel_password_cancel(move || {
        with_current(AppState::channel_password_cancel);
    });
    logic.on_invite_create(move || with_current(AppState::open_invite_dialog));
    logic.on_main_screen_shown(move || {
        with_current(AppState::catch_up_drawing);
    });
    logic.on_admin_open(move || {
        with_current(crate::adminui::open);
    });
    logic.on_invite_dialog_create(move || with_current(AppState::invite_dialog_create));
    logic.on_invite_dialog_copy(move || with_current(AppState::invite_dialog_copy));
    logic.on_invite_dialog_cancel(move || {
        with_current(|app| {
            app.main.global::<State>().set_invite_dialog_open(false);
            app.main.invoke_focus_composer();
        });
    });
    logic.on_channel_create(move || with_current(AppState::channel_create));
    logic.on_channel_dialog_save(move || with_current(AppState::channel_dialog_save));
    logic.on_channel_dialog_cancel(move || with_current(AppState::channel_dialog_cancel));

    // ── Update flow ─────────────────────────────────────────────
    logic.on_update_now(move || {
        with_current(crate::updater::start_download);
    });
    logic.on_update_skip(move || {
        with_current(AppState::show_connect_phase);
    });
    logic.on_update_cancel(move || {
        with_current(|app| {
            app.download_cancelled.store(true, Ordering::Relaxed);
            app.show_connect_phase();
        });
    });
    logic.on_update_install(move || {
        with_current(|app| {
            if let Some(path) = app.update_zip_path.clone() {
                app.leave_app(Leaving::InstallUpdate(path));
            }
        });
    });

    drop(st);

    // OS close button on the main window. App decides what it means:
    // hide when connected (tray keeps the process reachable), quit from
    // the connect view.
    let main = state.borrow().main.clone_strong();
    main.window().on_close_requested(move || {
        let mut response = slint::CloseRequestResponse::HideWindow;
        with_current(|app| {
            if cfg!(feature = "tray") {
                // Going to the tray: stop all GIF work right now rather
                // than on the next tick — nothing is visible anymore.
                app.freeze_chat_gifs();
                app.set_app_shown(false);
                response = slint::CloseRequestResponse::HideWindow;
            } else {
                // A build without a tray: closing the window is quitting.
                app.leave_app(Leaving::Quit);
            }
        });
        response
    });
}

/// Force one full repaint of `win` whenever the OS signals the window
/// surface may have been invalidated: focus gain (restore — however
/// fast, alt-tab back, show-from-tray, the first map after creation)
/// or un-occlusion. Windows repaints revealed surfaces with the
/// background brush while the renderer's damage tracking still trusts
/// its back buffer; partial presents then patch only what changed
/// since. `flip` toggles the window's imperceptible full-window
/// overlay, dirtying everything for exactly one frame. Event-driven —
/// unlike the earlier `is_minimized()` polling (lost fast
/// minimize/restore races) and flip-on-show (fired before the OS
/// mapped and cleared the real surface).
/// Two trigger classes:
/// * Focus gain / un-occlusion — restore (however fast), alt-tab
///   back, activating a newly created window.
/// * `armed` — a one-shot consumed on the first OS-driven paint
///   (`RedrawRequested`) after the app shows a hidden window. Windows
///   does NOT activate a window shown from a tray interaction
///   (foreground-lock rules), so no Focused event arrives there; and
///   flipping at the `show()` call itself fires before the OS maps
///   and clears the real surface. The first paint of the fresh
///   surface is the exact right moment.
/// * Move, resize (maximize and restore-from-maximized included) and
///   scale change — the OS repaints the exposed or reshaped surface
///   with the background brush while damage tracking still trusts the
///   back buffer, so an already-focused window shows white bands after
///   a drag or a maximize until something forces a full frame. A
///   full-window flip per such event is cheap next to the frame it
///   already costs.
///
/// No raw window events without winit: no reveal glitches to paper
/// over, and no OS file drags either.
///
/// `occluded` hears the window go out of view (minimized, or wholly
/// covered: `true`) and come back (`false`).
#[cfg(not(feature = "desktop"))]
pub fn repaint_on_reveal(
    _win: &slint::Window,
    _main: bool,
    _armed: Rc<Cell<bool>>,
    _flip: impl Fn() + 'static,
    _occluded: impl Fn(bool) + 'static,
) {
}

#[cfg(feature = "desktop")]
pub fn repaint_on_reveal(
    win: &slint::Window,
    main: bool,
    armed: Rc<Cell<bool>>,
    flip: impl Fn() + 'static,
    occluded: impl Fn(bool) + 'static,
) {
    use slint::winit_030::WinitWindowAccessor;
    // Windows never sends `Occluded` (winit 0.30.13, `event.rs:421`):
    // a minimize there is a resize to 0×0, and a restore a resize back.
    // Slint keys its own painting on the same. Wayland reports neither.
    let sized_away = Cell::new(false);
    // Ctrl (Cmd on macOS) is down: for the picked messages' copy.
    let copy_held = Cell::new(false);
    let pointer = PointerFeed::default();
    win.on_winit_window_event(move |w, ev| {
        use slint::winit_030::winit::event::WindowEvent;
        if main {
            pick_from_window_event(w, ev, &copy_held, &pointer);
        }
        if let WindowEvent::Resized(size) = ev {
            let away = size.width == 0 || size.height == 0;
            if away != sized_away.replace(away) {
                occluded(away);
            }
            if away {
                return slint::winit_030::EventResult::Propagate;
            }
        }
        // OS drag-and-drop of files onto the window (Slint's DropArea
        // does not see external drops in 1.17; winit does). The hook
        // runs inside winit's dispatch, so everything is deferred to
        // the event loop: a hover shows the overlay, a drop feeds the
        // path down the paste chain's road.
        match ev {
            // A file over or onto a stream's window, and that window's
            // focus, are not the main window's: a file dropped on a
            // viewer was posted to the open conversation, and its focus
            // silenced the chime for a DM nobody was looking at.
            WindowEvent::HoveredFile(_)
            | WindowEvent::HoveredFileCancelled
            | WindowEvent::Focused(_)
            | WindowEvent::DroppedFile(_)
                if !main => {}
            WindowEvent::HoveredFile(_) => set_drop_hover(true),
            WindowEvent::HoveredFileCancelled => set_drop_hover(false),
            WindowEvent::Occluded(hidden) => occluded(*hidden),
            WindowEvent::Focused(focused) => {
                WINDOW_FOCUSED.store(*focused, Ordering::Relaxed);
            }
            WindowEvent::DroppedFile(path) => {
                let path = path.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    with_current(move |app| {
                        app.main.global::<State>().set_drop_hover(false);
                        media::drop_path(app, &path);
                    });
                });
            }
            _ => {}
        }
        let reveal = matches!(
            ev,
            WindowEvent::Focused(true)
                | WindowEvent::Occluded(false)
                | WindowEvent::Moved(_)
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
        ) || (matches!(ev, WindowEvent::RedrawRequested) && armed.take());
        if reveal {
            flip();
        }
        slint::winit_030::EventResult::Propagate
    });
}

/// The pointer's part in picking messages: where it is, handed on only
/// while the left button is down. A mouse reports 125 to 1,000 moves a
/// second, and each one handed on wakes the event loop.
#[cfg(any(feature = "desktop", test))]
#[derive(Default)]
struct PointerFeed {
    at: Cell<(f32, f32)>,
    pressed: Cell<bool>,
}

#[cfg(any(feature = "desktop", test))]
impl PointerFeed {
    /// The pointer moved: where to, if a drag may be on.
    fn moved(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        self.at.set((x, y));
        self.pressed.get().then_some((x, y))
    }

    /// The left button went down or up: where.
    fn button(&self, down: bool) -> (f32, f32) {
        self.pressed.set(down);
        self.at.get()
    }
}

/// Messages picked by dragging across them (`ChatSelect`, the main
/// window): a press on a message's text belongs to the text, so the
/// chat never sees the drag; the pointer, the button and the copy and
/// Escape keys come from the window's raw events instead. Everything is
/// deferred to the event loop, after Slint has handled the event.
#[cfg(feature = "desktop")]
fn pick_from_window_event(
    w: &slint::Window,
    ev: &slint::winit_030::winit::event::WindowEvent,
    copy_held: &Cell<bool>,
    pointer: &PointerFeed,
) {
    use slint::winit_030::winit::event::WindowEvent;
    match ev {
        WindowEvent::CursorMoved { position, .. } => {
            let at = position.to_logical::<f32>(f64::from(w.scale_factor()));
            let Some((x, y)) = pointer.moved(at.x, at.y) else {
                return;
            };
            let _ = slint::invoke_from_event_loop(move || {
                with_current(move |app| {
                    let pick = app.main.global::<ChatSelect>();
                    pick.set_pointer_x(x);
                    pick.set_pointer_y(y);
                });
            });
        }
        WindowEvent::MouseInput {
            state,
            button: slint::winit_030::winit::event::MouseButton::Left,
            ..
        } => {
            let down = state.is_pressed();
            let (x, y) = pointer.button(down);
            let _ = slint::invoke_from_event_loop(move || {
                with_current(move |app| {
                    let pick = app.main.global::<ChatSelect>();
                    if down {
                        // A new press starts afresh: the row under
                        // it becomes the anchor.
                        pick.set_active(false);
                        pick.set_anchor(-1);
                        pick.set_focus(-1);
                        pick.set_pointer_x(x);
                        pick.set_pointer_y(y);
                    }
                    pick.set_pressed(down);
                });
            });
        }
        WindowEvent::ModifiersChanged(mods) => {
            let state = mods.state();
            copy_held.set(if cfg!(target_os = "macos") {
                state.super_key()
            } else {
                state.control_key()
            });
        }
        WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
            use slint::winit_030::winit::keyboard::{Key, NamedKey};
            let copy = copy_held.get()
                && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("c"));
            let escape = matches!(event.logical_key, Key::Named(NamedKey::Escape));
            if copy || escape {
                // After Slint has handled the key: a text's own copy
                // of its (hidden) selection is then replaced.
                let _ = slint::invoke_from_event_loop(move || {
                    with_current(move |app| {
                        if app.main.global::<ChatSelect>().get_active() {
                            if copy {
                                app.copy_picked_messages();
                            } else {
                                app.drop_picked_messages();
                            }
                        }
                    });
                });
            }
        }
        _ => {}
    }
}

/// The main window has the keyboard focus (desktop; the phones' app is
/// focused whenever it is on screen). What the person is looking at
/// does not chime (`alert_direct_message`).
static WINDOW_FOCUSED: AtomicBool = AtomicBool::new(true);

pub(crate) fn window_focused() -> bool {
    WINDOW_FOCUSED.load(Ordering::Relaxed)
}

/// The "drop to send" overlay, from the winit hook (deferred). Only
/// the desktop's winit hook drops files on the window.
#[cfg(feature = "desktop")]
fn set_drop_hover(on: bool) {
    let _ = slint::invoke_from_event_loop(move || {
        with_current(move |app| app.main.global::<State>().set_drop_hover(on));
    });
}

// ── The drain (worker → UI) ─────────────────────────────────────────────

/// What `ChannelDetails` says about a channel beyond `ChannelInfo`.
#[derive(Debug, Clone)]
struct ChannelFacts {
    stable_id: u64,
    owner: Option<client::UserId>,
    min_role: Option<client::RoleId>,
    permanent: bool,
    afk_after_min: Option<u16>,
    is_afk: bool,
}

/// What to do with an `AdminResult` when it arrives.
pub(crate) enum PendingAdmin {
    /// Print the outcome.
    Show,
    /// A roster-tooltip fetch for this session: keep it, say nothing.
    Telemetry(u64),
    /// The admin panel's tab asked: fill its list.
    Panel(i32),
    /// The panel's Audit tab asked for an older page: append.
    AuditMore,
}

/// The composer is rewriting message `msg_id`; the draft it replaced
/// comes back on cancel.
struct Editing {
    msg_id: u64,
    previous_draft: String,
}

/// What the question dialog asks (`AppState::ask`).
pub(crate) struct Question {
    /// Names the consequence.
    pub title: String,
    pub body: String,
    /// The action's button: its verb.
    pub label: String,
    /// The way out, where "Cancel" would not say what it leaves alone
    /// ("Keep recording").
    pub keep: Option<String>,
    /// What it destroys cannot be brought back: the keyboard starts on
    /// Cancel.
    pub grave: bool,
}

/// What it does on yes.
pub(crate) enum Confirm {
    DeleteMessage {
        msg_id: u64,
        by_admin: bool,
    },
    DeleteChannel {
        channel_id: u16,
    },
    /// Clear chat, asked first on a touch host: one stray tap beside
    /// the composer wiped the scrollback.
    ClearChat,
    /// Stop a channel's recording (1.5): its file goes to everyone in it.
    StopRecording {
        channel_id: u16,
    },
    /// Take a recording and its transcript off our list.
    RemoveRecording {
        blob: [u8; 32],
    },
    /// Settings: everything back to its default.
    ResetSettings,
    /// An admin command as it will be sent, and the section of the panel
    /// (`adminui::TAB_*`) its answer refreshes.
    Panel(AdminCommand, i32),
}

/// The channel dialog's subject (spec §5).
struct ChannelDialog {
    /// The wire id being edited; `None` = creating.
    editing: Option<u16>,
    /// The name the channel had when the dialog opened (empty when
    /// creating). Ids are places in the server's list, so a list
    /// update finds the channel again by this.
    name: String,
    /// The gate the channel had, kept as is while "members only"
    /// stays ticked (it may be a rank above member).
    min_role: Option<client::RoleId>,
    /// A spec went out; the server's list update closes the dialog,
    /// its refusal lands inline.
    pending: bool,
}

/// The message key for a channel refusal.
fn channel_denied_key(reason: client::ChannelUiDenyReason) -> &'static str {
    use client::ChannelUiDenyReason as R;
    match reason {
        R::NameTaken => "channel-denied-name-taken",
        R::NoPermission => "channel-denied-no-permission",
        R::ConfigOwned => "channel-denied-config-owned",
        R::Limit => "channel-denied-limit",
        R::NoSuchChannel => "channel-gone",
        R::Invalid => "channel-denied-invalid",
    }
}

/// A conversation not currently shown: its rows, its model (kept, so
/// decoded images survive a switch), and its paging cursor.
struct Conversation {
    history: ChatHistory,
    model: Rc<VecModel<ChatRow>>,
    oldest_history_id: Option<u64>,
    more: bool,
}

/// What the Messages section knows about a DM partner.
#[derive(Default)]
struct DmMeta {
    name: String,
    unread: u32,
    last_ts: u64,
    last_msg_id: u64,
    /// Its history page has been fetched (or there is no store to
    /// fetch from); until then live messages wait for the page.
    fetched: bool,
    /// The newest line, for the inbox (1.5): from the server's
    /// `ConversationPreviews`, then from what comes and goes live.
    preview: String,
    /// We wrote that line.
    preview_mine: bool,
}

/// The last telemetry line for a session, formatted for the tooltip.
struct TelemetryNote {
    fetched: Instant,
    text: String,
}

/// The staff dialog's subject.
struct Staff {
    client_id: u64,
    actions: Vec<menu::Action>,
    /// What each entry of the two pickers stands for.
    channels: Vec<u16>,
    roles: Vec<client::RoleId>,
}

/// Whom the moderation dialog is about.
pub(crate) enum Whom {
    /// Someone here now, by session.
    Online(u64),
    /// Someone the admin panel lists, here or not, and the section
    /// (`adminui::TAB_*`) that is asked again once it is done.
    Listed { user: client::UserId, tab: i32 },
}

/// The moderation dialog's subject.
struct Moderation {
    action: ModAction,
    whom: Whom,
    /// The seconds behind each entry of `State.moderation-durations`;
    /// `None` = until lifted.
    duration_secs: Vec<Option<u64>>,
}

/// What a DM brought: text, or a file card (spec §7).
enum Incoming<'a> {
    Text(&'a str),
    File(app_core::chat::FileMeta),
}

/// What the open context menu is about (`AppState::show_menu`): the
/// entries were built for it, and a pick resolves against it.
enum MenuTarget {
    /// A roster user, by client id: their row is found again when an
    /// entry is picked. It held the row index, and a join, leave or
    /// move while the menu was open sent the pick to whoever had moved
    /// into that row.
    User(u64),
    Channel(u16),
    /// A chat row: its row id (images, the plain-view toggle), the
    /// server's message id (edit, delete) and the body (copy).
    Message {
        row_id: i32,
        msg_id: u64,
        body: String,
    },
    /// The composer, with its selection when the menu opened (UTF-8
    /// byte offsets, as `app_core::composer` takes them).
    Composer {
        cursor: usize,
        anchor: usize,
    },
    /// A person in the admin panel's Users tab, by their user id (hex).
    AdminUser(String),
}

/// The first bytes of a user id, for log lines and the identity panel.
#[must_use]
pub fn short_id(id: &[u8]) -> String {
    use std::fmt::Write;
    id.iter().take(8).fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The local calendar day of a server timestamp (days since the epoch
/// in the viewer's zone): what the day dividers compare.
fn local_day(ms: u64) -> i64 {
    use chrono::Datelike;
    let secs = i64::try_from(ms / 1000).unwrap_or(0);
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|utc| utc.with_timezone(&chrono::Local).date_naive())
        .map_or(0, |d| i64::from(d.num_days_from_ce()))
}

/// "Today", "Yesterday", or a spelled-out date in the current
/// language ("Thursday, August 27th"; "jueves, 27 de agosto"; the
/// year appended when it is not this one).
fn day_label(day: i64) -> String {
    use chrono::Datelike;
    let today = local_day(u64::try_from(chrono::Local::now().timestamp_millis()).unwrap_or(0));
    if day == today {
        return t!("chat-day-today");
    }
    if day == today - 1 {
        return t!("chat-day-yesterday");
    }
    let Some(date) = i32::try_from(day)
        .ok()
        .and_then(chrono::NaiveDate::from_num_days_from_ce_opt)
    else {
        return String::new();
    };
    let weekday = t!(match date.weekday() {
        chrono::Weekday::Mon => "weekday-mon",
        chrono::Weekday::Tue => "weekday-tue",
        chrono::Weekday::Wed => "weekday-wed",
        chrono::Weekday::Thu => "weekday-thu",
        chrono::Weekday::Fri => "weekday-fri",
        chrono::Weekday::Sat => "weekday-sat",
        chrono::Weekday::Sun => "weekday-sun",
    });
    let month = t!(match date.month() {
        1 => "month-1",
        2 => "month-2",
        3 => "month-3",
        4 => "month-4",
        5 => "month-5",
        6 => "month-6",
        7 => "month-7",
        8 => "month-8",
        9 => "month-9",
        10 => "month-10",
        11 => "month-11",
        _ => "month-12",
    });
    let n = date.day();
    // English ordinals; the other locales' patterns ignore `$suffix`.
    let suffix = match (n % 10, n % 100) {
        (1, x) if x != 11 => "st",
        (2, x) if x != 12 => "nd",
        (3, x) if x != 13 => "rd",
        _ => "th",
    };
    let this_year = chrono::Local::now().year();
    let key = if date.year() == this_year {
        "chat-day-label"
    } else {
        "chat-day-label-year"
    };
    t!(
        key,
        "weekday" => weekday.as_str(),
        "month" => month.as_str(),
        "day" => n,
        "suffix" => suffix,
        "year" => date.year()
    )
}

/// `14:06` today, `Sep 6 14:06` on another day (the audit table).
pub(crate) fn format_wall_stamp(ms: u64) -> String {
    let Some(t) = chrono::DateTime::from_timestamp_millis(i64::try_from(ms).unwrap_or(0)) else {
        return String::new();
    };
    let local = t.with_timezone(&chrono::Local);
    if local.date_naive() == chrono::Local::now().date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%b %-d %H:%M").to_string()
    }
}

/// When a conversation last moved, as the inbox says it (1.5): `HH:MM`
/// today, "Yesterday", the weekday within the week, a short date
/// before that (with the year when it is not this one).
pub(crate) fn inbox_when(ms: u64) -> String {
    use chrono::Datelike;
    let day = local_day(ms);
    let today = local_day(u64::try_from(chrono::Local::now().timestamp_millis()).unwrap_or(0));
    if day == today {
        return format_wall_time(ms);
    }
    if day == today - 1 {
        return t!("chat-day-yesterday");
    }
    let Some(date) = i32::try_from(day)
        .ok()
        .and_then(chrono::NaiveDate::from_num_days_from_ce_opt)
    else {
        return String::new();
    };
    if today - day < 7 {
        return t!(match date.weekday() {
            chrono::Weekday::Mon => "weekday-mon",
            chrono::Weekday::Tue => "weekday-tue",
            chrono::Weekday::Wed => "weekday-wed",
            chrono::Weekday::Thu => "weekday-thu",
            chrono::Weekday::Fri => "weekday-fri",
            chrono::Weekday::Sat => "weekday-sat",
            chrono::Weekday::Sun => "weekday-sun",
        });
    }
    let month = t!(match date.month() {
        1 => "month-short-1",
        2 => "month-short-2",
        3 => "month-short-3",
        4 => "month-short-4",
        5 => "month-short-5",
        6 => "month-short-6",
        7 => "month-short-7",
        8 => "month-short-8",
        9 => "month-short-9",
        10 => "month-short-10",
        11 => "month-short-11",
        _ => "month-short-12",
    });
    if date.year() == chrono::Local::now().year() {
        t!("inbox-date", "month" => month.as_str(), "day" => date.day())
    } else {
        t!("inbox-date-year", "month" => month.as_str(), "day" => date.day(), "year" => date.year())
    }
}

/// Milliseconds since the epoch as the chat's local `HH:MM`.
pub(crate) fn format_wall_time(ms: u64) -> String {
    let secs = i64::try_from(ms / 1000).unwrap_or(0);
    chrono::DateTime::from_timestamp(secs, 0).map_or_else(
        || "--:--".to_string(),
        |utc| {
            utc.with_timezone(&chrono::Local)
                .format("%H:%M")
                .to_string()
        },
    )
}

use app_core::composer::split_command;
/// A full 64-hex-digit id: the parser the server's CLI uses too.
pub(crate) use client::protocol::parse_hex_id;

/// Every permission a role can hold, in words: the bit and its Fluent
/// key. The commands and the logs keep `permissions::PERMISSION_NAMES`.
pub(crate) const PERMISSION_LABELS: [(u64, &str); 25] = {
    use client::permissions as p;
    [
        (p::JOIN_CHANNELS, "perm-join"),
        (p::SPEAK, "perm-speak"),
        (p::TEXT_GENERAL, "perm-text"),
        (p::DM, "perm-dm"),
        (p::SHARE, "perm-share"),
        (p::CAMERA, "perm-camera"),
        (p::UPLOAD, "perm-upload"),
        (p::CREATE_INVITES, "perm-invite"),
        (p::CREATE_CHANNELS, "perm-create-channels"),
        (p::MANAGE_OWN_CHANNELS, "perm-manage-own-channels"),
        (p::RECORD, "perm-record"),
        (p::GOLD_NAME, "perm-gold"),
        (p::BYPASS_LIMITS, "perm-bypass-limits"),
        (p::PANEL, "perm-panel"),
        (p::ADMIN_CHANNEL, "perm-admin-channel"),
        (p::MANAGE_CHANNELS, "perm-manage-channels"),
        (p::MANAGE_INVITES, "perm-manage-invites"),
        (p::DELETE_MESSAGES, "perm-delete-messages"),
        (p::MUTE, "perm-mute"),
        (p::RESTRICT, "perm-restrict"),
        (p::DISCONNECT, "perm-disconnect"),
        (p::KICK, "perm-kick"),
        (p::BAN, "perm-ban"),
        (p::MANAGE_USERS, "perm-manage-users"),
        (p::MANAGE_ROLES, "perm-manage-roles"),
    ]
};

// A permission without a label stops the build here.
const _: () = {
    let mut all = 0;
    let mut i = 0;
    while i < PERMISSION_LABELS.len() {
        all |= PERMISSION_LABELS[i].0;
        i += 1;
    }
    assert!(all == client::permissions::CUSTOM_ROLE_PERMISSIONS);
};

/// The Fluent key for a restriction's name, in the admin panel.
pub(crate) fn restriction_key(kind: client::RestrictionKind) -> &'static str {
    match kind {
        client::RestrictionKind::Server => "restriction-server",
        client::RestrictionKind::Voice => "restriction-voice",
        client::RestrictionKind::GeneralText => "restriction-text",
        client::RestrictionKind::Dm => "restriction-dm",
        client::RestrictionKind::Upload => "restriction-upload",
        client::RestrictionKind::Share => "restriction-share",
        client::RestrictionKind::Profile => "restriction-profile",
    }
}

/// The Fluent key for "you are restricted" per kind.
fn restricted_key(kind: client::RestrictionKind) -> &'static str {
    match kind {
        client::RestrictionKind::Voice => "restricted-voice",
        client::RestrictionKind::GeneralText => "restricted-text",
        client::RestrictionKind::Dm => "restricted-dm",
        client::RestrictionKind::Upload => "restricted-upload",
        client::RestrictionKind::Share => "restricted-share",
        client::RestrictionKind::Profile => "restricted-profile",
        client::RestrictionKind::Server => "restricted-server",
    }
}

fn lifted_key(kind: client::RestrictionKind) -> &'static str {
    match kind {
        client::RestrictionKind::Voice => "lifted-voice",
        client::RestrictionKind::GeneralText => "lifted-text",
        client::RestrictionKind::Dm => "lifted-dm",
        client::RestrictionKind::Upload => "lifted-upload",
        client::RestrictionKind::Share => "lifted-share",
        client::RestrictionKind::Profile => "lifted-profile",
        client::RestrictionKind::Server => "lifted-server",
    }
}

/// "3 d 4 h", "12 min", "45 s": an uptime. The units are the catalog's
/// (`span-*`), as in everything below.
pub(crate) fn describe_duration(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, (secs / 3_600) % 24, (secs / 60) % 60);
    if d > 0 {
        t!("span-days-hours", "d" => d, "h" => h)
    } else if h > 0 {
        t!("span-hours-minutes", "h" => h, "m" => m)
    } else if m > 0 {
        t!("span-minutes", "n" => m)
    } else {
        t!("span-seconds", "n" => secs)
    }
}

/// `secs` in its largest sensible unit: "2 d", "3 h", "12 min".
fn describe_span(secs: u64) -> String {
    if secs >= 86_400 {
        t!("span-days", "n" => secs / 86_400)
    } else if secs >= 3_600 {
        t!("span-hours", "n" => secs / 3_600)
    } else {
        t!("span-minutes", "n" => secs / 60)
    }
}

/// "3 min ago", "2 d ago".
pub(crate) fn describe_ago(ts: u64) -> String {
    let span = describe_span(wall_now_ms().saturating_sub(ts) / 1000);
    t!("span-ago", "span" => span.as_str())
}

/// Why the server refused a share or a watch, in the user's language.
pub(crate) fn describe_deny(reason: client::protocol::DenyReason) -> String {
    use client::protocol::DenyReason as R;
    t!(match reason {
        R::ShareLimitReached => "deny-share-limit",
        R::ViewerLimitReached => "deny-viewer-limit",
        R::NotSharing => "deny-not-sharing",
        R::InvalidDimensions => "deny-dimensions",
        R::NotInChannel => "deny-not-in-channel",
        R::NotPermitted => "deny-not-permitted",
    })
}

/// Why the server refused an admin command, in the user's language.
/// (`Invalid` carries the server's own sentence, as it wrote it.)
pub(crate) fn describe_admin_error(error: &client::AdminError) -> String {
    use client::AdminError as E;
    t!(match error {
        E::NoPermission => "admin-error-no-permission",
        E::NoSuchUser => "admin-error-no-user",
        E::NoSuchRestriction => "admin-error-no-restriction",
        E::NoSuchInvite => "admin-error-no-invite",
        E::NoSuchRole => "admin-error-no-role",
        E::NoSuchChannel => "admin-error-no-channel",
        E::Outranked => "admin-error-outranked",
        E::LastAdmin => "admin-error-last-admin",
        E::Yourself => "admin-error-yourself",
        E::Invalid(why) => return why.clone(),
    })
}

/// Why the server refused an upload, in the user's language. `avatar`:
/// it was a profile picture, which takes no GIF; a chat picture does.
pub(crate) fn describe_upload_deny(
    reason: client::protocol::UploadRejectReason,
    avatar: bool,
) -> String {
    use client::protocol::UploadRejectReason as R;
    t!(match reason {
        R::TooLarge => "upload-deny-too-large",
        R::BadType if avatar => "upload-deny-bad-type-avatar",
        R::BadType => "upload-deny-bad-type",
        // Both are the transfer going wrong, not something to act on.
        R::HashMismatch | R::NotAnnounced => "upload-deny-damaged",
        R::Refused => "upload-deny-refused",
        R::Quota => "upload-deny-quota",
        R::Full => "upload-deny-full",
        R::NoPermission => "upload-deny-not-permitted",
    })
}

/// The five look fields `UserRow` and `ChatRow` share, so one writer
/// serves both.
trait ProfileLook {
    fn set_name_color(&mut self, color: slint::Color);
    fn set_name_style(&mut self, style: i32);
    fn set_avatar(&mut self, image: slint::Image);
}

impl ProfileLook for UserRow {
    fn set_name_color(&mut self, color: slint::Color) {
        self.name_color = color;
        self.has_name_color = true;
    }
    fn set_name_style(&mut self, style: i32) {
        self.name_style = style;
    }
    fn set_avatar(&mut self, image: slint::Image) {
        self.avatar = image;
        self.has_avatar = true;
    }
}

impl ProfileLook for ChatRow {
    fn set_name_color(&mut self, color: slint::Color) {
        self.name_color = color;
        self.has_name_color = true;
    }
    fn set_name_style(&mut self, style: i32) {
        self.name_style = style;
    }
    fn set_avatar(&mut self, image: slint::Image) {
        self.avatar = image;
        self.has_avatar = true;
    }
}

/// The upload id our avatar always travels under (one at a time).
const AVATAR_UPLOAD_ID: u32 = 1;
/// File uploads take ids from here up (spec §7); the avatar keeps 1.
const FILE_UPLOAD_BASE: u32 = 1_000;

/// The Server conversation (1.5): recordings reach the people in them
/// there. A reserved key no account has, so it parks and swaps like a
/// DM while nothing can be sent to it.
pub(crate) use live::SERVER_CONV_KEY;

/// Where a file or a picture goes: the server and the conversation of
/// the moment it was picked in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickedFor {
    /// The server's entry (`session_server`).
    pub server: Option<String>,
    /// `None` = General.
    pub conv: Option<client::UserId>,
}

impl PickedFor {
    /// Still so after a connection lost and back; not on another server.
    fn reaches(&self, server: Option<&str>) -> bool {
        self.server.as_deref() == server
    }
}

/// The picture the send preview shows.
struct PendingPreview {
    /// The conversation it was picked for (`None` = General): Send
    /// posts it there, whichever one is open by then.
    conv: Option<client::UserId>,
    bytes: Vec<u8>,
}

/// A file on its way to the server (spec §7); the card already
/// carries its type and size.
struct PendingUpload {
    /// The conversation it was picked for.
    conv: Option<client::UserId>,
    name: String,
    /// The pending card's placeholder message id.
    placeholder: u64,
}

/// A card's Save in flight.
struct PendingDownload {
    name: String,
    conv: Option<client::UserId>,
    msg_id: u64,
}

/// Lowercase hex of a hash, the cache file name.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn profile_denied_key(reason: client::protocol::ProfileDenyReason) -> &'static str {
    use client::protocol::ProfileDenyReason as R;
    match reason {
        R::ReservedColor => "profile-denied-reserved-color",
        R::LowContrast => "profile-denied-low-contrast",
        R::RateLimited => "profile-denied-rate-limited",
        R::Locked => "profile-denied-locked",
        R::BadAvatar => "profile-denied-bad-avatar",
    }
}

/// A refusal the server put into words of its own, one message ahead of
/// the `MessageFailed` for the same post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaidRefusal {
    /// `Restricted`: may not write, send a DM or upload.
    Restricted,
    /// `ChatRateLimited`, whose post then fails as `Store`.
    RateLimited,
}

/// How long after its own words a `MessageFailed` still belongs to them.
/// The server sends both at once; only what the network thread adds
/// comes in between.
const SAID_REFUSAL_HOLDS: Duration = Duration::from_secs(1);

/// The message key for a failed post into General (`in_general`) or a
/// DM; `None` when the toast up already says why, which a second one
/// would replace.
fn post_failed_key(
    reason: client::DmFailReason,
    in_general: bool,
    said: Option<SaidRefusal>,
) -> Option<&'static str> {
    use client::DmFailReason as R;
    match (reason, said) {
        (R::NoPermission, Some(SaidRefusal::Restricted))
        | (R::Store, Some(SaidRefusal::RateLimited)) => None,
        // Only files are answered this way in General.
        (R::NoPermission, _) if in_general => Some("file-failed-no-permission"),
        _ => Some(dm_failed_key(reason)),
    }
}

fn dm_failed_key(reason: client::DmFailReason) -> &'static str {
    use client::DmFailReason as R;
    match reason {
        R::Offline => "dm-failed-offline",
        R::NoPermission => "dm-failed-no-permission",
        R::NoSuchUser => "dm-failed-no-such-user",
        R::Store => "dm-failed-store",
        R::NoSuchBlob => "dm-failed-no-such-blob",
        R::Unavailable => "dm-failed-unavailable",
    }
}

fn rename_denied_key(reason: client::protocol::RenameDenyReason) -> &'static str {
    use client::protocol::RenameDenyReason as R;
    match reason {
        R::Taken => "nickname-taken",
        R::Invalid => "nickname-error",
        R::RateLimited => "rename-denied-rate-limited",
    }
}

/// The roster's badge for a role set: the highest built-in role.
/// Custom roles (`server role`, later) are invisible here until they
/// carry a badge of their own.
fn role_of(roles: &[client::RoleId]) -> Role {
    use client::permissions as p;
    roles
        .iter()
        .map(|r| match *r {
            p::ROLE_ADMIN => Role::Admin,
            p::ROLE_ORGANIZER => Role::Organizer,
            p::ROLE_MEMBER => Role::Member,
            p::ROLE_GUEST => Role::Guest,
            _ => Role::Unknown,
        })
        .max()
        .unwrap_or(Role::Unknown)
}

/// The rank of a built-in role; `None` for a custom one.
fn builtin_rank(role: client::RoleId) -> Option<client::permissions::Rank> {
    client::permissions::BUILTIN_ROLES
        .iter()
        .find(|r| r.id == role)
        .map(|r| r.rank)
}

/// How far into `level` a total of `xp` is (spec §9.1): the percent
/// for the card's bar and its caption. `None` until the server said.
fn xp_progress(level: u16, xp: Option<u64>) -> Option<(i32, String)> {
    let xp = xp?;
    if level == 0 {
        return None;
    }
    let have = xp.saturating_sub(client::protocol::xp_for_level(level));
    let need = client::protocol::cost_of_level(level).max(1);
    let have = have.min(need);
    let pct = i32::try_from(have * 100 / need).unwrap_or(100);
    let line = t!(
        "card-xp-line",
        "have" => have,
        "need" => need,
        "next" => u32::from(level) + 1
    );
    Some((pct, line))
}

/// Where a rank stands, in words (the panel's Roles tab).
pub(crate) fn describe_standing(rank: u16) -> String {
    use client::permissions as p;
    t!(if rank >= p::RANK_ADMIN {
        "admin-standing-admin"
    } else if rank == p::RANK_ORGANIZER {
        "role-organizer"
    } else if rank > p::RANK_ORGANIZER {
        "admin-standing-above-organizers"
    } else if rank == p::RANK_MEMBER {
        "role-member"
    } else if rank > p::RANK_MEMBER {
        "admin-standing-above-members"
    } else if rank == p::RANK_GUEST {
        "role-guest"
    } else {
        "admin-standing-above-guests"
    })
}

/// A built-in role's name, for the card and the menus.
fn role_name(role: Role) -> String {
    match role {
        Role::Guest => t!("role-guest"),
        Role::Member => t!("role-member"),
        Role::Organizer => t!("role-organizer"),
        Role::Admin => t!("role-admin"),
        Role::Unknown => String::new(),
    }
}

/// Open a message's link. Web links only, on every host: a message can
/// carry any destination, and the system opens `tel:`, `file:` or an
/// app's deep link as readily as a page (review P0-7, CLI-4).
fn open_web_link(url: &str) {
    if !app_core::markdown::is_web_link(url) {
        let scheme = url.split(':').next().unwrap_or_default();
        warn!("Refused to open a non-web link ({scheme}:)");
        return;
    }
    if let Err(e) = crate::host::open_url(url) {
        warn!("Failed to open link: {e}");
    }
}

/// The composer's counter for `draft`, measured as it would be sent: no
/// words while there is plenty of room.
fn draft_length(draft: &str) -> ui::DraftLength {
    use app_core::chat::{outgoing_text, DraftLength, LengthUnit};
    let length = DraftLength::of(&outgoing_text(draft));
    let label = if length.near() {
        let key = match length.unit {
            LengthUnit::Characters => "chat-counter",
            LengthUnit::Bytes => "chat-counter-bytes",
        };
        let (used, max) = (length.used.to_string(), length.max.to_string());
        t!(key, "used" => used.as_str(), "max" => max.as_str())
    } else {
        String::new()
    };
    ui::DraftLength {
        label: label.into(),
        over: length.over(),
    }
}

/// A menu label as the catalog says it (app-core keeps menus free of
/// localization).
fn menu_label(label: &menu::Label) -> slint::SharedString {
    use menu::Label as L;
    let key = match label {
        L::RecordingStart => "recording-start",
        L::RecordingStop => "recording-stop",
        L::RecordingRemove => "recording-remove",
        L::ChannelConfigOwned => "menu-channel-config-owned",
        L::ChannelEdit => "menu-channel-edit",
        L::ChannelDelete => "menu-channel-delete",
        L::Volume => "volume",
        L::MuteForMe => "menu-mute-for-me",
        L::UnmuteForMe => "menu-unmute-for-me",
        L::WatchStream => "watch-stream",
        L::Message => "menu-message",
        L::ShowProfile => "menu-show-profile",
        L::Moderate => "menu-moderate",
        L::ChannelKick => "menu-channel-kick",
        L::MuteVoice => "menu-mute-voice",
        L::MuteChat => "menu-mute-chat",
        L::UnmuteVoice => "menu-unmute-voice",
        L::UnmuteChat => "menu-unmute-chat",
        L::Disconnect => "menu-disconnect",
        L::Kick => "menu-kick",
        L::Ban => "menu-ban",
        L::CopyMessage => "menu-copy-message",
        L::Copy => "menu-copy",
        L::SelectText => "menu-select-text",
        L::ShowFormatting => "menu-show-formatting",
        L::EditMessage => "menu-edit-message",
        L::DeleteMessage => "menu-delete-message",
        L::OpenImage => "menu-open-image",
        L::SaveImage => "menu-save-image",
        L::CopyImage => "menu-copy-image",
        L::SaveFile => "menu-save-file",
        L::OpenFile => "menu-open-file",
        L::CancelTransfer => "file-cancel",
        L::OpenLink => "menu-open-link",
        L::OpenLinkTo(link) => {
            return t!("menu-open-link-to", "link" => link.as_str()).into();
        }
        L::ShowMore => "chat-show-more",
        L::ShowLess => "chat-show-less",
        L::Cut => "menu-cut",
        L::Paste => "menu-paste",
        L::Block => "menu-block",
        L::Unblock => "menu-unblock",
        L::Report => "menu-report",
        L::ReportMessage => "menu-report-message",
        L::BlockAuthor => "menu-block-author",
        L::ResetProfile => "menu-reset-profile",
        L::Purge => "menu-purge",
    };
    t!(key).into()
}

/// The four built-ins as a role table, for before a server sends
/// its own (or a server too old to).
fn builtin_role_table() -> BTreeMap<client::RoleId, client::protocol::RoleInfo> {
    client::permissions::BUILTIN_ROLES
        .iter()
        .map(|r| {
            (
                r.id,
                client::protocol::RoleInfo {
                    id: r.id,
                    name: r.name.to_string(),
                    rank: r.rank,
                    permissions: r.permissions,
                    builtin: true,
                    icon: String::new(),
                    color: 0,
                },
            )
        })
        .collect()
}

/// A dialog field that is either empty (`Ok(None)`) or a whole number
/// of at least 1; anything else is the error.
fn parse_optional_count(text: &str) -> Result<Option<u16>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<u16>()
        .ok()
        .filter(|n| *n >= 1)
        .map(Some)
        .ok_or(())
}

/// `30m`, `1h`, `24h`, `7d` → seconds.
fn parse_duration_secs(text: &str) -> Option<u64> {
    let digits = text.trim_end_matches(char::is_alphabetic);
    let n: u64 = digits.parse().ok()?;
    let per_unit = match &text[digits.len()..] {
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        _ => return None,
    };
    Some(n.saturating_mul(per_unit))
}

fn wall_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// "expires in 3 h" / "never expires", from a wall-clock deadline.
pub(crate) fn describe_expiry(expires_at: Option<u64>) -> String {
    match expires_at {
        None => t!("invite-never-expires"),
        Some(at) => {
            let left = describe_left(at);
            t!("invite-expires-in", "left" => left.as_str())
        }
    }
}

/// "for 2 d" / "until lifted": how long a restriction in the admin
/// panel's list still holds.
pub(crate) fn describe_until(until: Option<u64>) -> String {
    match until {
        None => t!("duration-forever"),
        Some(at) => t!("restriction-for", "left" => describe_left(at)),
    }
}

/// Which of its sentences a message about a restriction is: for a time
/// or until someone lifts it, with a reason or without.
fn how_long(until: Option<u64>, reason: &str) -> &'static str {
    match (until, reason.is_empty()) {
        (Some(_), true) => "timed",
        (Some(_), false) => "timed-why",
        (None, true) => "forever",
        (None, false) => "forever-why",
    }
}

/// What the server does not let us do, for how long and why.
fn restricted_line(kind: client::RestrictionKind, until: Option<u64>, reason: &str) -> String {
    restriction_line(restricted_key(kind), until, reason, "")
}

/// A message (`restricted-*`, `error-banned`, `removed-banned`) whose
/// sentences say how long it holds and why; `by`, where they name who.
fn restriction_line(key: &str, until: Option<u64>, reason: &str, by: &str) -> String {
    let left = until.map_or_else(String::new, describe_left);
    t!(
        key,
        "how" => how_long(until, reason),
        "why" => if reason.is_empty() { "none" } else { "given" },
        "left" => left.as_str(),
        "reason" => reason,
        "by" => by
    )
}

/// The time between now and `at` in the largest sensible unit.
fn describe_left(at: u64) -> String {
    // Never "0 min": something that still counts has a minute left.
    describe_span((at.saturating_sub(wall_now_ms()) / 1000).max(60))
}

fn peer_audio_from(a: &PeerAudioSettings) -> PeerAudio {
    PeerAudio {
        volume: a.volume,
        is_muted: a.is_muted,
    }
}

fn peer_audio_to(a: PeerAudio) -> PeerAudioSettings {
    PeerAudioSettings {
        volume: a.volume,
        is_muted: a.is_muted,
    }
}

// `fill_tr_from_ftl`: every `Tr` property from the Fluent message of
// the same name, generated from tr.slint by build.rs.
include!(concat!(env!("OUT_DIR"), "/fill_tr.rs"));

/// Fill a `Tr` global instance from fluent. Each window component tree
/// carries its own global storage, so this runs per window.
pub fn fill_tr(tr: &Tr) {
    fill_tr_from_ftl(tr);
    // What differs by platform, over the generic messages.
    // The platform's side effects of the voice-call path, said where
    // the setting is (AEC-SPEC.md §4.6).
    tr.set_audio_aec_hint(
        if cfg!(windows) {
            t!("audio-aec-hint-windows")
        } else if cfg!(target_os = "android") {
            t!("audio-aec-hint-android")
        } else if cfg!(target_os = "ios") {
            t!("audio-aec-hint-ios")
        } else {
            t!("audio-aec-hint")
        }
        .into(),
    );
    // A phone picks a route for the call, not a sound card (audio::route).
    tr.set_audio_output_device(
        if SINGLE_WINDOW_HOST {
            t!("audio-output-device-phone")
        } else {
            t!("audio-output-device")
        }
        .into(),
    );
    tr.set_audio_output_hint(
        if SINGLE_WINDOW_HOST {
            t!("audio-output-hint-phone")
        } else {
            String::new()
        }
        .into(),
    );
}

#[cfg(feature = "tray")]
pub mod tray {
    //! System tray via Slint's builtin `SystemTrayIcon` (the `tray`
    //! cargo feature adds `slint/system-tray`; native backends on all
    //! three desktop platforms). With this feature on, closing the
    //! main window hides it and the tray keeps the app reachable:
    //! left-clicking the icon or its Show entry reopens the window,
    //! Quit exits. Everything runs in-process on the Slint event loop
    //! — no cross-thread event hop like the old `tray-icon` crate,
    //! and a visible tray icon by itself keeps
    //! `run_event_loop_until_quit` alive.
    //!
    //! While connected the menu also carries our own mute and deafen,
    //! and, as items of the menu itself, the people in our voice room,
    //! each to mute for us alone; the icon goes red while nobody hears
    //! us. [`sync`] keeps it current from `update_user_list`, whether
    //! or not the window is shown.
    use i18n::t;
    use log::warn;
    use slint::{Model, ModelRc, VecModel};

    use super::{with_current, AppState};

    /// What the tray shows; pushed to it only when it changed, since
    /// every change rebuilds the platform menu. A snapshot compared
    /// whole, not a state machine: the flags are what the menu reads.
    #[allow(clippy::struct_excessive_bools)]
    #[derive(Debug, Default, Clone, PartialEq)]
    struct View {
        connected: bool,
        muted: bool,
        deafened: bool,
        quiet: bool,
        /// The others in our voice room (none in the lobby or the AFK
        /// room): client id, name, muted for us.
        people: Vec<(u64, String, bool)>,
    }

    impl View {
        fn of(app: &AppState) -> Self {
            let connected = app.connected && app.session.our_client_id.is_some();
            if !connected {
                return Self::default();
            }
            let muted = app.session.is_muted;
            let deafened = app.session.is_deafened;
            let quiet = muted || deafened || app.session.server_muted.is_some();
            let ours = app.session.our_client_id;
            let people = match app.our_channel() {
                Some(channel) if app.in_voice_room() => {
                    let mut people: Vec<(u64, String, bool)> = app
                        .session
                        .users
                        .iter()
                        .filter(|(id, u)| Some(**id) != ours && u.channel_id == channel)
                        // A blocked person's voice never reaches us:
                        // nothing to mute (as in their menu).
                        .filter(|(id, _)| {
                            app.account_of(**id)
                                .is_none_or(|user| !app.is_blocked(&user))
                        })
                        .map(|(id, u)| (*id, u.username.clone(), u.audio.is_muted))
                        .collect();
                    people.sort_by(|a, b| {
                        a.1.to_lowercase()
                            .cmp(&b.1.to_lowercase())
                            .then(a.0.cmp(&b.0))
                    });
                    people
                }
                _ => Vec::new(),
            };
            Self {
                connected,
                muted,
                deafened,
                quiet,
                people,
            }
        }
    }

    thread_local! {
        /// Keeps the OS tray item alive for the app's lifetime —
        /// dropping the component removes the icon.
        static TRAY: std::cell::RefCell<Option<ui::BaucordTray>> =
            const { std::cell::RefCell::new(None) };
        /// What it shows now.
        static SHOWN: std::cell::RefCell<View> = std::cell::RefCell::new(View::default());
    }

    pub fn setup(app: &mut AppState) {
        let tray = match ui::BaucordTray::new() {
            Ok(tray) => tray,
            Err(e) => {
                warn!("Tray icon unavailable: {e}");
                return;
            }
        };
        tray.set_show_label(t!("tray-show").into());
        tray.set_quit_label(t!("quit").into());
        tray.on_show_app(|| {
            with_current(|app| app.show_main());
        });
        tray.on_quit_app(|| {
            with_current(|app| app.leave_app(super::Leaving::Quit));
        });
        tray.on_toggle_mute(|| with_current(AppState::handle_toggle_mute));
        tray.on_toggle_deafen(|| with_current(AppState::handle_toggle_deafen));
        tray.on_toggle_person(|index| {
            let person = SHOWN.with(|shown| {
                usize::try_from(index)
                    .ok()
                    .and_then(|i| shown.borrow().people.get(i).cloned())
            });
            if let Some((id, name, muted)) = person {
                with_current(|app| app.handle_mute_user(id, &name, !muted));
            }
        });
        TRAY.with(|slot| *slot.borrow_mut() = Some(tray));
        // Already connected by now (auto-connect): show it.
        sync(app);
    }

    /// Bring the tray in line with the session: cheap when nothing it
    /// shows changed, which is most calls.
    pub fn sync(app: &AppState) {
        let view = View::of(app);
        if SHOWN.with(|shown| *shown.borrow() == view) {
            return;
        }
        TRAY.with(|slot| {
            // Setting properties calls nothing back: the borrow is safe
            // to hold.
            let slot = slot.borrow();
            let Some(tray) = slot.as_ref() else {
                return;
            };
            tray.set_connected(view.connected);
            tray.set_quiet(view.quiet);
            tray.set_mute_label(t!(if view.muted { "unmute" } else { "mute" }).into());
            tray.set_deafen_label(t!(if view.deafened { "undeafen" } else { "deafen" }).into());
            tray.set_tip(
                if view.deafened {
                    t!("tray-tip-deafened")
                } else if view.quiet {
                    t!("tray-tip-muted")
                } else {
                    "baucord".to_string()
                }
                .into(),
            );
            let people: Vec<ui::TrayPerson> = view
                .people
                .iter()
                .map(|(_, name, muted)| ui::TrayPerson {
                    title: if *muted {
                        t!("tray-unmute-person", "name" => name.as_str())
                    } else {
                        t!("tray-mute-person", "name" => name.as_str())
                    }
                    .into(),
                })
                .collect();
            let model = tray.get_people();
            match model.as_any().downcast_ref::<VecModel<ui::TrayPerson>>() {
                Some(rows) => rows.set_vec(people),
                None => tray.set_people(ModelRc::new(VecModel::from(people))),
            }
        });
        SHOWN.with(|shown| *shown.borrow_mut() = view);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_file_stays_with_its_server() {
        let picked = PickedFor {
            server: Some("Home".into()),
            conv: None,
        };
        // Picked, then connected again: the same server.
        assert!(picked.reaches(Some("Home")));
        assert!(!picked.reaches(Some("Work")));
        assert!(!picked.reaches(None));
    }

    #[test]
    fn the_pointer_is_handed_on_only_while_the_button_is_down() {
        let pointer = PointerFeed::default();
        assert_eq!(pointer.moved(10.0, 20.0), None);
        // The press brings where it is: nothing else said so.
        assert_eq!(pointer.button(true), (10.0, 20.0));
        assert_eq!(pointer.moved(11.0, 25.0), Some((11.0, 25.0)));
        pointer.button(false);
        assert_eq!(pointer.moved(30.0, 40.0), None);
    }

    #[test]
    fn a_restriction_says_how_long_and_why_in_one_sentence() {
        i18n::set_locale(Some("en"));
        // Mid-minute, so the time left reads the same however slow this is.
        let soon = wall_now_ms() + 90_000;
        let kind = client::RestrictionKind::GeneralText;
        let line = |until, why| restricted_line(kind, until, why);
        assert_eq!(
            line(None, ""),
            "You can't write in chat until a moderator allows it."
        );
        assert_eq!(
            line(None, "spam"),
            "You can't write in chat until a moderator allows it: spam"
        );
        assert!(line(Some(soon), "").starts_with("You can't write in chat for "));
        assert!(line(Some(soon), "spam").ends_with(": spam"));
        assert_eq!(
            t!(restricted_key(kind), "how" => "role"),
            "Your role doesn't allow writing in chat."
        );
        assert_eq!(
            restriction_line("removed-disconnected", None, "", "Ana"),
            "Ana disconnected you."
        );
        assert_eq!(
            restriction_line("removed-banned", None, "spam", "Ana"),
            "Ana banned you until a moderator lifts the ban: spam"
        );
    }

    #[test]
    fn a_failed_post_is_told_once_and_by_its_conversation() {
        use client::DmFailReason as R;
        // The server's own words are up: they stay.
        for general in [true, false] {
            assert_eq!(
                post_failed_key(R::NoPermission, general, Some(SaidRefusal::Restricted)),
                None
            );
            assert_eq!(
                post_failed_key(R::Store, general, Some(SaidRefusal::RateLimited)),
                None
            );
        }
        // Nothing said: "direct messages are for members" is for one.
        assert_eq!(
            post_failed_key(R::NoPermission, true, None),
            Some("file-failed-no-permission")
        );
        assert_eq!(
            post_failed_key(R::NoPermission, false, None),
            Some("dm-failed-no-permission")
        );
        // Words about something else do not hide the reason.
        assert_eq!(
            post_failed_key(R::Store, true, Some(SaidRefusal::Restricted)),
            Some("dm-failed-store")
        );
    }
}
