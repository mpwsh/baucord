//! Where the window is, and Channel view.
//!
//! The channel list always shows, and beside it a pane with one of three
//! places: Channel view, the chat, or Messages (an inbox and the
//! conversation picked in it). A narrow window and a phone show the list
//! or the pane.
//!
//! Channel view is a grid of the people in our channel: who gets a tile
//! is `app_core::stage`'s to say. Its tiles are built from the roster's own
//! rows, so the look, the speaking edge and the menu are the roster's.
//!
//! Cameras: this build receives them. A camera on in our channel is
//! watched only while Channel view is on screen; its frames come
//! through the present-prep thread under the stream id
//! `sender | CAMERA_TRACK_BIT` and land on the sender's tile.
//!
//! A child of `app`: everything private to `AppState` is in reach
//! through `super::*`, so these are the same methods, only filed.

use client::protocol::recording::CAMERA_TRACK_BIT;
use ui::StageTile;

#[allow(clippy::wildcard_imports)]
use super::*;

/// The rail's buttons, as `Logic.view-picked` numbers them.
const VIEW_LIST: i32 = 0;
const VIEW_STAGE: i32 = 1;
const VIEW_CHAT: i32 = 2;
const VIEW_MESSAGES: i32 = 3;

/// Channel view's per-session state.
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // independent facts, not a mode
pub(crate) struct Stage {
    /// Cameras on in our channel, by sender.
    pub cameras: HashSet<u64>,
    /// The cameras we asked the server for.
    pub watching: HashSet<u64>,
    /// Cameras whose first picture arrived since we started watching.
    pub pictured: HashSet<u64>,
    /// Channel view is on screen (`Logic.stage-shown`).
    pub shown: bool,
    /// Each tile's place in the model, by client id.
    pub tiles: HashMap<u64, usize>,
    /// Who gets a tile, and how many fit.
    pub picker: app_core::stage::Picker,
    pub capacity: usize,
    /// What the cameras are decoded to ([`AppState::size_cameras`]); 0
    /// until it is first said.
    pub camera_lines: u32,
    /// The ids behind the tiles and the rest, as last picked.
    pub picked: app_core::stage::Pick,
    /// The server relays cameras (`features::CAMERA`).
    pub server_cameras: bool,
    /// Our camera thread is running (asked to start, not yet stopped).
    pub sending: bool,
    /// The server was told our camera is on (`CameraStart` sent).
    pub announced: bool,
    /// Our tile shows the self-view.
    pub self_view: bool,
    /// A phone sends its back camera, not the front one.
    pub back: bool,
    /// The room our camera was on in when the app left the screen, where
    /// a phone may not use it: on again when it is back there.
    pub paused_in: Option<u16>,
}

fn stream_of(client_id: u64) -> u64 {
    client_id | CAMERA_TRACK_BIT
}

impl AppState {
    // ── The places: Channel view, Chat, Messages ────────────────────

    fn narrow(&self) -> bool {
        self.main.get_narrow()
    }

    /// The place on screen, if the pane is: a narrow window may show the
    /// channel list instead, and a page covers either.
    fn place(&self) -> Option<Pane> {
        let s = self.main.global::<State>();
        let covered = s.get_settings_open() || s.get_admin_open();
        (!covered && (!self.narrow() || s.get_pane_open())).then(|| s.get_pane())
    }

    /// The server's chat is on screen (the window aside, as for any
    /// chat): its lines are read as they come.
    pub(super) fn general_on_screen(&self) -> bool {
        self.session.chat.active_dm.is_none() && self.place() == Some(Pane::Chat)
    }

    /// The chat coming on screen has been read: its count goes.
    fn chat_seen(&mut self) {
        if self.general_on_screen() && self.session.chat.general_unread > 0 {
            self.session.chat.general_unread = 0;
            self.main.global::<State>().set_general_unread(0);
        }
    }

    /// A place picked, on the rail or a phone's tabs. On a narrow window
    /// the pane takes the list's room; picking the place that shows
    /// there goes back to the list, as its header's arrow does.
    pub(super) fn view_picked(&mut self, view: i32) {
        self.leave_pages();
        let shown = self.place();
        let phone = crate::app::SINGLE_WINDOW_HOST;
        let wanted = match view {
            VIEW_LIST => return self.pane_back(),
            VIEW_STAGE => Pane::Call,
            VIEW_CHAT => Pane::Chat,
            VIEW_MESSAGES => Pane::Messages,
            _ => return,
        };
        if shown == Some(wanted) {
            // A phone's tab again: the conversation closes, as the
            // inbox's own tab would.
            if phone {
                self.main.global::<State>().set_narrow_chat_open(false);
            } else if self.narrow() {
                self.pane_back();
            }
            return;
        }
        self.show_pane(wanted);
        self.main.global::<State>().set_pane_open(true);
        self.chat_seen();
    }

    /// Settings or the admin panel, left for a place.
    fn leave_pages(&mut self) {
        let s = self.main.global::<State>();
        if s.get_admin_open() {
            crate::adminui::close(self);
        }
        if self.main.global::<State>().get_settings_open() {
            crate::settingsui::close(self);
        }
    }

    /// What the pane holds. The one chat pane serves the server's chat
    /// and every conversation, so leaving Messages takes the
    /// conversation out of it.
    fn show_pane(&mut self, pane: Pane) {
        let s = self.main.global::<State>();
        let was = s.get_pane();
        if was == pane {
            return;
        }
        s.set_pane(pane);
        s.set_narrow_chat_open(false);
        if was == Pane::Messages {
            if self.session.chat.active_dm.is_some() {
                self.session.chat.last_dm = self.session.chat.active_dm;
            }
            self.switch_conversation(None);
        } else if pane == Pane::Messages && !self.main.get_drill() {
            // Room for both: the conversation last open there.
            let last = self
                .session
                .chat
                .last_dm
                .filter(|u| self.session.chat.dm_order.contains(u));
            if let Some(user) = last {
                self.switch_conversation(Some(user));
            }
        }
    }

    /// From the pane back to the channel list, on a narrow window.
    pub(super) fn pane_back(&mut self) {
        self.main.global::<State>().set_pane_open(false);
    }

    /// The connection begins: the server's chat, and on a phone the
    /// channels first.
    pub(super) fn reset_place(&mut self) {
        let s = self.main.global::<State>();
        s.set_pane(Pane::Chat);
        s.set_pane_open(false);
        s.set_narrow_chat_open(false);
    }

    /// A conversation picked in the inbox: beside it where there is
    /// room, over it where there is not.
    pub(super) fn dm_opened(&mut self, user: client::UserId) {
        self.switch_conversation(Some(user));
        self.main.global::<State>().set_narrow_chat_open(true);
    }

    /// A DM came on screen, however it was opened (the inbox, a menu's
    /// Message, `/dm`, a notice): the pane goes to Messages.
    pub(super) fn panel_follows(&mut self, key: Option<client::UserId>) {
        let Some(user) = key else {
            return;
        };
        self.session.chat.last_dm = Some(user);
        let s = self.main.global::<State>();
        s.set_pane(Pane::Messages);
        s.set_pane_open(true);
        s.set_narrow_chat_open(true);
    }

    /// We joined a voice channel ourselves: Channel view shows the call,
    /// except over the list of a narrow desktop window, which has the
    /// call's card.
    pub(super) fn joined_voice(&mut self) {
        self.show_pane(Pane::Call);
        if crate::app::SINGLE_WINDOW_HOST {
            self.main.global::<State>().set_pane_open(true);
        }
    }

    /// Back in the lobby: there is no call to show.
    pub(super) fn left_voice(&mut self) {
        if self.main.global::<State>().get_pane() == Pane::Call {
            self.show_pane(Pane::Chat);
            if crate::app::SINGLE_WINDOW_HOST {
                self.pane_back();
            }
            self.chat_seen();
        }
    }

    /// Whether the person can see `from`'s conversation, or the inbox,
    /// right now (the window aside): what a DM from them does not chime
    /// for.
    pub(super) fn messages_on_screen(&self, from: client::UserId) -> bool {
        self.place() == Some(Pane::Messages)
            && (!self.main.get_drill()
                || !self.main.global::<State>().get_narrow_chat_open()
                || self.session.chat.active_dm == Some(from))
    }

    // ── Channel view ────────────────────────────────────────────────

    /// The tiles, from the roster's rows of our channel: everyone else
    /// in roster order, then us, as many as the picker says. Called with
    /// every roster rebuild.
    pub(super) fn rebuild_stage(&mut self) {
        let ours = self.our_channel().filter(|_| !self.in_lobby());
        let mut rows: Vec<(usize, UserRow)> = Vec::new();
        if let Some(channel) = ours {
            rows = (0..self.users_model.row_count())
                .filter_map(|i| Some((i, self.users_model.row_data(i)?)))
                .filter(|(_, row)| {
                    !row.is_channel && u16::try_from(row.channel_id).ok() == Some(channel)
                })
                .collect();
            // Us last; the sort keeps everyone else in roster order.
            rows.sort_by_key(|(_, row)| row.is_us);
        }
        let id_of = |row: &UserRow| roster::join_id(row.client_id_lo, row.client_id_hi);
        let picked = self.pick_tiles(rows.iter().map(|(_, row)| row));
        let find = |id: &u64| rows.iter().find(|(_, row)| id_of(row) == *id);
        let tiles: Vec<StageTile> = picked
            .tiles
            .iter()
            .filter_map(find)
            .map(|(i, row)| self.tile_of(row, *i))
            .collect();
        let s = self.main.global::<State>();
        s.set_stage_more_line(if picked.more.is_empty() {
            "".into()
        } else {
            t!("stage-more", "count" => picked.more.len()).into()
        });
        self.session.stage.picked = picked;
        // A tile that already shows a camera keeps its last picture,
        // wherever it moved to; the next frame replaces it.
        let frames: Vec<slint::Image> = tiles
            .iter()
            .map(|t| {
                let id = roster::join_id(t.client_id_lo, t.client_id_hi);
                if t.camera {
                    self.session
                        .stage
                        .tiles
                        .get(&id)
                        .and_then(|i| self.stage_frames.row_data(*i))
                        .unwrap_or_default()
                } else {
                    slint::Image::default()
                }
            })
            .collect();
        self.session.stage.tiles = tiles
            .iter()
            .enumerate()
            .map(|(i, t)| (roster::join_id(t.client_id_lo, t.client_id_hi), i))
            .collect();
        if tiles.len() == self.stage_model.row_count() {
            for (i, tile) in tiles.into_iter().enumerate() {
                if self.stage_model.row_data(i).as_ref() != Some(&tile) {
                    self.stage_model.set_row_data(i, tile);
                }
            }
            for (i, frame) in frames.into_iter().enumerate() {
                if self.stage_frames.row_data(i).as_ref() != Some(&frame) {
                    self.stage_frames.set_row_data(i, frame);
                }
            }
        } else {
            self.stage_model.set_vec(tiles);
            self.stage_frames.set_vec(frames);
        }
        self.refresh_stage_header();
        // A camera that lost its tile is not decoded, and one that got
        // one is.
        self.sync_camera_watch();
    }

    /// Ask the picker who shows, and come back when it would answer
    /// differently with nobody saying a word: one timer, for that moment.
    fn pick_tiles<'a>(&mut self, rows: impl Iterator<Item = &'a UserRow>) -> app_core::stage::Pick {
        let stage = &mut self.session.stage;
        let people: Vec<app_core::stage::Person> = rows
            .map(|row| {
                let id = roster::join_id(row.client_id_lo, row.client_id_hi);
                app_core::stage::Person {
                    id,
                    sharing: row.sharing,
                    camera: stage.cameras.contains(&id) || (row.is_us && stage.sending),
                    speaking: row.speaking,
                }
            })
            .collect();
        let now = Instant::now();
        let pick = stage.picker.pick(&people, stage.capacity.max(1), now);
        // Nobody looking: the next look picks again.
        match pick.again_at.filter(|_| stage.shown) {
            Some(at) => self.stage_timer.start(
                slint::TimerMode::SingleShot,
                at.saturating_duration_since(now) + Duration::from_millis(5),
                || with_current(AppState::repick_tiles),
            ),
            None => self.stage_timer.stop(),
        }
        pick
    }

    /// Speech, or its end: the tiles change only if who shows does.
    pub(super) fn repick_tiles(&mut self) {
        let ours = self.our_channel().filter(|_| !self.in_lobby());
        let mut rows: Vec<UserRow> = (0..self.users_model.row_count())
            .filter_map(|i| self.users_model.row_data(i))
            .filter(|row| {
                !row.is_channel && ours.is_some() && u16::try_from(row.channel_id).ok() == ours
            })
            .collect();
        rows.sort_by_key(|row| row.is_us);
        let pick = self.pick_tiles(rows.iter());
        let shown = &self.session.stage.picked;
        if (&pick.tiles, &pick.more) != (&shown.tiles, &shown.more) {
            self.rebuild_stage();
        }
    }

    /// How many tiles there is room for changed.
    pub(super) fn stage_capacity(&mut self, count: i32) {
        let count = usize::try_from(count).unwrap_or(1).max(1);
        if std::mem::replace(&mut self.session.stage.capacity, count) != count {
            self.rebuild_stage();
        }
    }

    /// A tile clicked: a sharer's opens their stream, or brings it back
    /// to the front; anyone else's opens their menu, and ours nothing.
    pub(super) fn tile_activated(&mut self, index: i32, x: f32, y: f32) {
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|i| self.users_model.row_data(i))
            .filter(|row| !row.is_us)
        else {
            return;
        };
        if row.sharing {
            self.handle_watch_peer(roster::join_id(row.client_id_lo, row.client_id_hi));
        } else {
            self.open_user_menu(index, x, y);
        }
    }

    /// Enter on a row of the channel list: join the channel, or open the
    /// person's menu.
    pub(super) fn roster_activated(&mut self, index: i32, x: f32, y: f32) {
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|i| self.users_model.row_data(i))
        else {
            return;
        };
        if !row.is_channel {
            self.open_user_menu(index, x, y);
        } else if !row.is_our_channel
            && let Ok(channel) = u16::try_from(row.channel_id)
        {
            self.channel_clicked(channel);
        }
    }

    fn tile_of(&self, row: &UserRow, index: usize) -> StageTile {
        let id = roster::join_id(row.client_id_lo, row.client_id_hi);
        // Watching their stream, their camera is in its window and the
        // tile shows their picture (1.5.2).
        let watching = row.sharing && self.viewers.contains_key(&id);
        let pictured = (self.session.stage.pictured.contains(&id) && !watching)
            || (row.is_us && self.session.stage.self_view);
        StageTile {
            name: row.name.clone(),
            index: i32::try_from(index).unwrap_or(-1),
            client_id_lo: row.client_id_lo,
            client_id_hi: row.client_id_hi,
            avatar: row.avatar.clone(),
            has_avatar: row.has_avatar,
            initial: row.initial.clone(),
            // With a picture, its own color (1.5.2); without, the
            // name's.
            tile_tint: row
                .has_avatar
                .then(|| ui::convert::picture_tint(&row.avatar))
                .flatten()
                .unwrap_or(row.tile_tint),
            name_color: row.name_color,
            has_name_color: row.has_name_color,
            speaking: row.speaking,
            self_muted: row.self_muted,
            self_deafened: row.self_deafened,
            sharing: row.sharing,
            not_recorded: row.not_recorded,
            watching,
            is_us: row.is_us,
            camera: pictured,
            role: row.role,
            role_icon: row.role_icon.clone(),
            role_color: row.role_color,
            has_role_color: row.has_role_color,
            level_short: self
                .session
                .users
                .get(&id)
                .filter(|u| u.level > 0)
                .map(|u| t!("tile-level", "level" => u32::from(u.level)))
                .unwrap_or_default()
                .into(),
            xp_pct: row.xp_pct,
        }
    }

    /// The header above the grid: our channel's name, timer and
    /// recording state, as its roster row has them.
    pub(super) fn refresh_stage_header(&self) {
        let s = self.main.global::<State>();
        let Some(channel) = self.our_channel().filter(|_| !self.in_lobby()) else {
            s.set_stage_channel(-1);
            s.set_stage_name("".into());
            s.set_stage_timer("".into());
            s.set_stage_recording(false);
            s.set_stage_can_stop(false);
            s.set_stage_rec_tip("".into());
            return;
        };
        let mut row = UserRow::default();
        self.decorate_channel_row(&mut row, channel);
        s.set_stage_channel(i32::from(channel));
        s.set_stage_name(self.channel_name(channel).into());
        s.set_stage_timer(row.timer_label);
        s.set_stage_recording(row.recording);
        s.set_stage_can_stop(row.can_stop_recording);
        s.set_stage_rec_tip(row.rec_tip);
    }

    /// A speaking or audio-state edge, on its tile alone.
    pub(super) fn refresh_stage_tile(
        &mut self,
        client_id: u64,
        speaking: bool,
        muted: bool,
        deafened: bool,
    ) {
        if let Some(&i) = self.session.stage.tiles.get(&client_id)
            && let Some(mut tile) = self.stage_model.row_data(i)
            && (tile.speaking, tile.self_muted, tile.self_deafened) != (speaking, muted, deafened)
        {
            tile.speaking = speaking;
            tile.self_muted = muted;
            tile.self_deafened = deafened;
            self.stage_model.set_row_data(i, tile);
        }
        self.session
            .stage
            .picker
            .hears(client_id, speaking, Instant::now());
        // Only a room where someone has no tile can change by speech.
        if self.session.stage.shown && !self.session.stage.picked.more.is_empty() {
            self.repick_tiles();
        }
    }

    // ── Cameras ─────────────────────────────────────────────────────

    /// A stream's window opened or closed (1.5.2): the sharer's camera
    /// moves between it and their tile, and the tile's badge between
    /// Live and Watching.
    pub(crate) fn viewers_changed(&mut self) {
        self.sync_camera_watch();
        self.rebuild_stage();
    }

    /// Close the viewer of `client_id`'s stream, if one is open.
    pub(crate) fn close_viewer(&mut self, client_id: u64) {
        if let Some(viewer) = self.viewers.remove(&client_id) {
            viewer.close();
            self.viewers_changed();
        }
    }

    /// Channel view came on screen or left it: cameras are watched
    /// only while it can be seen.
    pub(super) fn stage_shown(&mut self, shown: bool) {
        if self.session.stage.shown != shown && !self.session.stage.cameras.is_empty() {
            info!(
                "Channel view {}: cameras {}",
                if shown { "on screen" } else { "out of sight" },
                if shown { "watched" } else { "let go" }
            );
        }
        self.session.stage.shown = shown;
        if shown {
            self.repick_tiles();
        } else {
            self.stage_timer.stop();
        }
        self.sync_camera_watch();
        self.sync_self_view();
    }

    pub(super) fn take_camera_started(&mut self, client_id: u64, width: u16, height: u16) {
        if Some(client_id) == self.session.our_client_id {
            return;
        }
        info!(
            "{} turned their camera on ({width}x{height})",
            self.username_of(client_id)
        );
        self.session.stage.cameras.insert(client_id);
        // The decoder is ready before any frame can come.
        self.screen
            .tx
            .send(ScreenControl::PeerStartedSharing {
                client_id: stream_of(client_id),
            })
            .ok();
        self.sync_camera_watch();
    }

    pub(super) fn take_camera_stopped(&mut self, client_id: u64) {
        // Ours, ended by the server: a move, the lobby, a permission
        // taken away. The thread stops too. Only a camera the server
        // was told of is ended by it: after a quick off and on, the
        // echo of the off stopped the new one.
        if Some(client_id) == self.session.our_client_id {
            if self.session.stage.announced {
                self.session.stage.announced = false;
                self.stop_own_camera(false);
            }
            return;
        }
        if !self.session.stage.cameras.remove(&client_id) {
            return;
        }
        // The server let go of our subscription itself.
        self.session.stage.watching.remove(&client_id);
        self.drop_camera(client_id);
    }

    pub(super) fn take_camera_denied(
        &mut self,
        target_id: Option<u64>,
        reason: client::protocol::DenyReason,
    ) {
        // Watching one was refused: the tile keeps the picture.
        if let Some(target) = target_id {
            info!("camera of {target:#x} refused: {}", reason.describe());
            if self.session.stage.watching.remove(&target) {
                self.screen
                    .tx
                    .send(ScreenControl::StopWatching {
                        client_id: stream_of(target),
                    })
                    .ok();
            }
        } else {
            info!("our camera refused: {}", reason.describe());
            self.session.stage.announced = false;
            self.stop_own_camera(false);
            self.show_toast(ToastKind::Warning, &t!("camera-denied"));
        }
    }

    /// We moved: the cameras of the room we left are no longer ours
    /// to see (the server already ended those we watched); the new
    /// room's arrive as `CameraStarted`.
    pub(super) fn cameras_after_our_move(&mut self) {
        // In the lobby our own camera stops here, not at the server's
        // word: one still opening when we left had not been announced,
        // so no word came and it ran on.
        if self.in_lobby() && self.session.stage.sending {
            self.stop_own_camera(true);
        }
        let ours = self.our_channel();
        let gone: Vec<u64> = self
            .session
            .stage
            .cameras
            .iter()
            .copied()
            .filter(|id| self.session.users.get(id).map(|u| u.channel_id) != ours)
            .collect();
        for id in gone {
            self.session.stage.cameras.remove(&id);
            self.session.stage.watching.remove(&id);
            self.drop_camera(id);
        }
        self.sync_camera_watch();
    }

    /// Watch every camera of our channel while Channel view is seen,
    /// and the camera of anyone whose stream we watch (it shows in the
    /// stream's window, 1.5.2); let the rest go.
    /// A viewer hid its sharer's camera box or showed it again: watch
    /// the camera only while some place shows it.
    pub(crate) fn viewer_camera_shown(&mut self, id: u64, shown: bool) {
        if let Some(viewer) = self.viewers.get_mut(&id) {
            if viewer.camera_shown == shown {
                return;
            }
            viewer.camera_shown = shown;
        }
        self.sync_camera_watch();
    }

    /// How large the cameras are drawn: a few tiles fill the window,
    /// and each is decoded for that; in a crowd they are small. Said when
    /// it changes.
    fn size_cameras(&mut self) {
        let stage = &mut self.session.stage;
        let lines = app_core::stage::camera_lines(if stage.shown {
            stage.picked.tiles.len()
        } else {
            // The box over a stream, or the preview in Settings.
            3
        });
        if std::mem::replace(&mut stage.camera_lines, lines) != lines {
            self.camera.shared.set_preview_lines(lines);
            self.screen.tx.send(ScreenControl::CameraLines(lines)).ok();
        }
    }

    pub(super) fn sync_camera_watch(&mut self) {
        self.size_cameras();
        let wanted: HashSet<u64> = if self.in_lobby() {
            HashSet::new()
        } else {
            let ours = self.our_channel();
            let shown = self.session.stage.shown;
            // A stream's page keeps its sharer's camera, but not a phone
            // app in the background: 1.7 Mbit/s came down there for
            // nobody, dropped undecoded. The desktop's viewer
            // windows are always "visible" to the host.
            let page_seen = crate::app::host_visible();
            self.session
                .stage
                .cameras
                .iter()
                .copied()
                .filter(|id| {
                    ((shown && self.session.stage.picked.tiles.contains(id))
                        || (page_seen && self.viewers.get(id).is_some_and(|v| v.camera_shown)))
                        && self.session.users.get(id).map(|u| u.channel_id) == ours
                        && !self.client_blocked(*id)
                })
                .collect()
        };
        let start: Vec<u64> = wanted
            .difference(&self.session.stage.watching)
            .copied()
            .collect();
        let stop: Vec<u64> = self
            .session
            .stage
            .watching
            .difference(&wanted)
            .copied()
            .collect();
        for id in start {
            info!("watching {}'s camera", self.username_of(id));
            self.session.stage.watching.insert(id);
            // The screen thread first, so the frames are wanted before
            // the server sends any.
            self.screen
                .tx
                .send(ScreenControl::Watch {
                    client_id: stream_of(id),
                })
                .ok();
            self.network
                .tx
                .send(NetworkControl::Send(ClientMessage::SubscribeCamera {
                    target_id: id,
                }))
                .ok();
        }
        for id in stop {
            info!("no longer watching {}'s camera", self.username_of(id));
            self.session.stage.watching.remove(&id);
            self.session.stage.pictured.remove(&id);
            self.screen
                .tx
                .send(ScreenControl::StopWatching {
                    client_id: stream_of(id),
                })
                .ok();
            self.network
                .tx
                .send(NetworkControl::Send(ClientMessage::UnsubscribeCamera {
                    target_id: id,
                }))
                .ok();
            self.clear_tile_picture(id);
        }
        // A viewer whose sharer's camera is on but not watched (the box
        // hidden, the page out of sight) still offers the button.
        for (id, viewer) in &self.viewers {
            if !self.session.stage.watching.contains(id) {
                viewer.set_camera(self.session.stage.cameras.contains(id), None);
            }
        }
    }

    /// A camera is gone: its decoder, and its tile goes back to the
    /// picture.
    fn drop_camera(&mut self, client_id: u64) {
        self.screen
            .tx
            .send(ScreenControl::PeerStoppedSharing {
                client_id: stream_of(client_id),
            })
            .ok();
        self.session.stage.pictured.remove(&client_id);
        self.clear_tile_picture(client_id);
    }

    fn clear_tile_picture(&self, client_id: u64) {
        // In their stream's window, it goes from there too.
        if let Some(viewer) = self.viewers.get(&client_id) {
            viewer.set_camera(self.session.stage.cameras.contains(&client_id), None);
        }
        let Some(&i) = self.session.stage.tiles.get(&client_id) else {
            return;
        };
        if let Some(mut tile) = self.stage_model.row_data(i)
            && tile.camera
        {
            tile.camera = false;
            self.stage_model.set_row_data(i, tile);
            self.stage_frames.set_row_data(i, slint::Image::default());
        }
    }

    /// The session ends: every camera the screen thread was told of
    /// goes, as viewers do.
    pub(super) fn forget_cameras(&mut self) {
        if self.session.stage.sending {
            self.camera
                .tx
                .send(client::camera::CameraControl::Stop)
                .ok();
            self.main.global::<State>().set_camera_on(false);
            // Settings → Camera's preview shared that camera: it ends
            // with it, where it stayed "on" over a closed one.
            if crate::settingsui::camera_previewing(self) {
                crate::settingsui::camera_preview_ended(self);
            }
        }
        let ids: Vec<u64> = self.session.stage.cameras.iter().copied().collect();
        for id in ids {
            if self.session.stage.watching.contains(&id) {
                self.screen
                    .tx
                    .send(ScreenControl::StopWatching {
                        client_id: stream_of(id),
                    })
                    .ok();
            }
            self.screen
                .tx
                .send(ScreenControl::PeerStoppedSharing {
                    client_id: stream_of(id),
                })
                .ok();
        }
        self.session.stage = Stage::default();
        self.sync_self_view();
    }

    /// One prepared camera frame: into their stream's window when we
    /// watch it (1.5.2), else onto its sender's tile. True when it
    /// reached one.
    pub(super) fn camera_frame(&mut self, f: crate::present::PreparedFrame) -> bool {
        let sender = f.meta.client_id & !CAMERA_TRACK_BIT;
        if !self.session.stage.watching.contains(&sender) {
            return false;
        }
        self.session.stage.pictured.insert(sender);
        // A viewer that hid the box leaves the frames to the tile.
        if let Some(viewer) = self.viewers.get(&sender).filter(|v| v.camera_shown) {
            viewer.set_camera(true, Some(slint::Image::from_rgba8(f.buffer)));
            return true;
        }
        let Some(&i) = self.session.stage.tiles.get(&sender) else {
            return false;
        };
        let Some(mut tile) = self.stage_model.row_data(i) else {
            return false;
        };
        // The tile's row changes once, when its camera comes on; each
        // frame after that is a row of the frames' model.
        if !tile.camera {
            tile.camera = true;
            self.stage_model.set_row_data(i, tile);
        }
        self.stage_frames
            .set_row_data(i, slint::Image::from_rgba8(f.buffer));
        true
    }
}

// ── Our camera (1.5) ────────────────────────────────────────────────────

impl AppState {
    /// Whether the camera button is offered: a server that relays
    /// cameras, and the `camera` permission.
    pub(super) fn sync_camera_button(&self) {
        let can = self.session.stage.server_cameras
            && client::permissions::has(self.session.permissions, client::permissions::CAMERA);
        self.main.global::<State>().set_camera_available(can);
    }

    /// The camera button: on, or off.
    pub(crate) fn toggle_camera(&mut self) {
        if self.session.stage.sending {
            self.stop_own_camera(true);
            return;
        }
        if self.in_lobby() || self.our_channel().is_none() {
            self.show_toast(ToastKind::Info, &t!("camera-join-first"));
            return;
        }
        self.when_camera_allowed(Self::camera_answered);
    }

    /// Do `then` once the camera may be used: a phone asks at the first
    /// use, and says when it was not allowed; elsewhere the system asks
    /// as the camera opens.
    pub(crate) fn when_camera_allowed(&mut self, then: fn(&mut Self)) {
        if !crate::app::SINGLE_WINDOW_HOST {
            return then(self);
        }
        crate::host::ask_camera(Box::new(move |granted| {
            let _ = slint::invoke_from_event_loop(move || {
                with_current(move |app| {
                    if granted {
                        then(app);
                    } else {
                        app.show_toast(ToastKind::Warning, &t!("camera-not-allowed"));
                    }
                });
            });
        }));
    }

    /// The camera may be used. A phone's question may have been up for a
    /// while: we may be gone from the room.
    fn camera_answered(&mut self) {
        if !self.session.stage.sending
            && !self.in_lobby()
            && self.our_channel().is_some()
            && host_visible()
        {
            self.turn_camera_on();
        }
    }

    fn turn_camera_on(&mut self) {
        self.session.stage.sending = true;
        self.start_camera_thread(true);
        if crate::app::SINGLE_WINDOW_HOST {
            // Whether there is another to flip to.
            self.probe_camera(None);
        }
        // On at once, so a second press stops it; the server hears
        // when the first frame is encoded (`CameraEvent::Started`).
        self.main.global::<State>().set_camera_on(true);
    }

    /// Open the camera Settings → Camera names: sending, or for the
    /// preview alone.
    pub(crate) fn start_camera_thread(&self, send: bool) {
        let (device, mirror) = self.camera_and_mirror();
        self.camera
            .tx
            .send(client::camera::CameraControl::Start {
                device,
                encoder: video::EncoderPreference::from_key(&self.settings.share.encoder)
                    .unwrap_or_default(),
                send,
                mirror,
                quality: self.camera_quality(),
            })
            .ok();
    }

    /// The camera to open, and whether we see it as a mirror.
    fn camera_and_mirror(&self) -> (Option<String>, bool) {
        if crate::app::SINGLE_WINDOW_HOST {
            let (device, mirror) = self.phone_camera();
            (Some(device), mirror)
        } else {
            let cam = &self.settings.camera;
            (cam.device.clone(), cam.mirror)
        }
    }

    /// Which of a phone's cameras is on, and whether we see it as a
    /// mirror: only the one that looks at us.
    fn phone_camera(&self) -> (String, bool) {
        if self.session.stage.back {
            (client::camera::BACK.to_string(), false)
        } else {
            (
                client::camera::FRONT.to_string(),
                self.settings.camera.mirror,
            )
        }
    }

    /// Flip camera: a phone's other one, on the same tile.
    pub(super) fn flip_camera(&mut self) {
        if !self.session.stage.sending {
            return;
        }
        self.session.stage.back = !self.session.stage.back;
        let (device, mirror) = self.phone_camera();
        self.camera
            .tx
            .send(client::camera::CameraControl::Switch { device, mirror })
            .ok();
    }

    /// The app left the screen: a phone may not use its camera there.
    pub(super) fn pause_camera(&mut self) {
        if self.session.stage.sending {
            self.stop_own_camera(true);
            self.session.stage.paused_in = self.our_channel();
        }
    }

    /// Back on the screen: the camera too, if it was on and we are still
    /// in that room. Moved meanwhile, nobody there was shown it.
    pub(super) fn resume_camera(&mut self) {
        let was_in = self.session.stage.paused_in.take();
        if was_in.is_some() && was_in == self.our_channel() {
            self.camera_answered();
        }
    }

    /// The camera size Settings → Camera asks for.
    pub(crate) fn camera_quality(&self) -> video::Quality {
        video::Quality::from_key(&self.settings.camera.quality)
            .filter(|q| video::Quality::CAMERA.contains(q))
            .unwrap_or(video::Quality::CAMERA_DEFAULT)
    }

    /// Whether our camera is on in a call.
    pub(crate) fn session_camera_sending(&self) -> bool {
        self.session.stage.sending
    }

    /// Ask what a camera can deliver (`CameraEvent::Heights`).
    pub(crate) fn probe_camera(&self, device: Option<String>) {
        self.camera
            .tx
            .send(client::camera::CameraControl::Probe { device })
            .ok();
    }

    /// Settings → Camera's preview off, with no call sending.
    pub(crate) fn stop_camera_preview_thread(&self) {
        self.camera
            .tx
            .send(client::camera::CameraControl::Stop)
            .ok();
    }

    /// Settings → Camera's mirror or data saver changed: the open
    /// camera follows at once.
    pub(crate) fn camera_options_changed(&mut self) {
        self.camera
            .tx
            .send(client::camera::CameraControl::Options {
                mirror: self.camera_and_mirror().1,
                quality: self.camera_quality(),
            })
            .ok();
    }

    /// Our camera off: the thread, the room (if it was told), the tile.
    pub(super) fn stop_own_camera(&mut self, tell_server: bool) {
        if self.session.stage.sending {
            self.camera
                .tx
                .send(client::camera::CameraControl::Stop)
                .ok();
            crate::settingsui::camera_preview_ended(self);
        }
        if self.session.stage.announced {
            if tell_server {
                self.network.tx.send(NetworkControl::CameraStop).ok();
            }
            self.network
                .tx
                .send(NetworkControl::TelemetryEvent(
                    client::protocol::TelemetryEvent::CameraStopped,
                ))
                .ok();
        }
        self.session.stage.sending = false;
        self.session.stage.announced = false;
        self.session.stage.self_view = false;
        self.main.global::<State>().set_camera_on(false);
        if let Some(us) = self.session.our_client_id {
            self.clear_tile_picture(us);
        }
    }

    /// What the camera thread said.
    pub(super) fn handle_camera_event(&mut self, evt: client::camera::CameraEvent) {
        use client::camera::{CameraEvent, CameraFailure};
        match evt {
            CameraEvent::Started {
                width,
                height,
                camera,
                mode,
                encoder,
            } => {
                if !self.session.stage.sending {
                    return;
                }
                self.session.stage.announced = true;
                self.network
                    .tx
                    .send(NetworkControl::CameraStart { width, height })
                    .ok();
                // The camera's model for the server's telemetry (when
                // it is allowed, and the server reads it).
                self.network
                    .tx
                    .send(NetworkControl::TelemetryEvent(
                        client::protocol::TelemetryEvent::CameraStarted {
                            camera,
                            mode,
                            encoder,
                        },
                    ))
                    .ok();
            }
            // The camera closed: the self-view's buffers go with it.
            CameraEvent::Stopped => self.self_view.clear(),
            CameraEvent::Cameras(names) => {
                self.main
                    .global::<State>()
                    .set_camera_can_flip(crate::app::SINGLE_WINDOW_HOST && names.len() > 1);
                crate::settingsui::camera_list(self, names);
            }
            CameraEvent::Heights(heights) => {
                crate::settingsui::camera_heights(self, &heights);
            }
            CameraEvent::Error(failure) => {
                let was_on =
                    self.session.stage.sending || crate::settingsui::camera_previewing(self);
                self.stop_own_camera(true);
                crate::settingsui::camera_preview_ended(self);
                if was_on {
                    let key = match failure {
                        CameraFailure::NoCamera => "camera-none",
                        CameraFailure::NotAllowed => "camera-not-allowed",
                        CameraFailure::Unsupported | CameraFailure::NoEncoder => {
                            "camera-unsupported"
                        }
                        CameraFailure::Other(e) => {
                            warn!("camera failed: {e}");
                            "camera-failed"
                        }
                    };
                    self.show_toast(ToastKind::Warning, &t!(key));
                }
            }
        }
    }

    /// A viewer of ours asked for a keyframe; the relay's health line.
    pub(super) fn camera_keyframe_requested(&self) {
        self.camera
            .tx
            .send(client::camera::CameraControl::ForceKeyframe)
            .ok();
    }

    pub(super) fn camera_health(&self, worst_loss: f32, viewers: u16) {
        self.camera
            .tx
            .send(client::camera::CameraControl::Health {
                worst_loss,
                viewers,
            })
            .ok();
    }

    /// Tell the camera thread whether the self-view shows anywhere: on
    /// our tile while Channel view is on screen (as the others' cameras
    /// are watched only then), or as Settings → Camera's preview. It
    /// makes no picture while nothing does. Called wherever either one
    /// changes.
    pub(crate) fn sync_self_view(&self) {
        let wanted = self.session.stage.shown || crate::settingsui::camera_previewing(self);
        self.camera.shared.set_preview_wanted(wanted);
    }

    /// The self-view's newest picture onto our tile, if one came. One
    /// comes for every frame of the camera, so this allocates nothing:
    /// the picture is copied into one of a few buffers filled in turn,
    /// and the camera thread gets its own back for the next.
    pub(super) fn take_camera_preview(&mut self) {
        let Some((pixels, w, h)) = self.camera.shared.take_preview() else {
            return;
        };
        let picture = self.self_view.fill(&pixels, w, h);
        self.camera.shared.recycle(pixels);
        let Some(picture) = picture else {
            return;
        };
        let picture = slint::Image::from_rgba8(picture);
        crate::settingsui::camera_preview(self, &picture);
        if !self.session.stage.sending {
            return;
        }
        self.session.stage.self_view = true;
        let Some(us) = self.session.our_client_id else {
            return;
        };
        let Some(&i) = self.session.stage.tiles.get(&us) else {
            return;
        };
        if let Some(mut tile) = self.stage_model.row_data(i) {
            if !tile.camera {
                tile.camera = true;
                self.stage_model.set_row_data(i, tile);
            }
            self.stage_frames.set_row_data(i, picture);
        }
    }
}
