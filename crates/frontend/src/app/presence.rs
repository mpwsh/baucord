//! Who is here: `Init`, arrivals and departures, channel moves and
//! rebuilds, permissions, roles and ranks. (Not `roster`: that name is
//! app-core's module, imported by the parent and used all over.)
//!
//! A child of `app`: everything private to `AppState` is in reach
//! through `super::*`, so these are the same methods, only filed.

// A child module of `app`: its parent's private items and imports are
// its own, which is the whole point of the file split.
#[allow(clippy::wildcard_imports)]
use super::*;

impl AppState {
    pub(super) fn handle_init_client(
        &mut self,
        client_id: u64,
        users: &HashMap<u64, String>,
        server_name: &str,
        greeting: &str,
        channels: &[client::ChannelInfo],
        memberships: &HashMap<u64, u16>,
    ) {
        // Fresh chat per connection — same semantics as the old
        // rebuild-the-main-view path.
        self.history.clear();
        self.chat_model.set_vec(Vec::new());
        crate::pictures::clear();
        self.gifs.clear();
        self.reset_chat_flow();

        let s = self.main.global::<State>();
        s.set_dm_filter("".into());
        s.set_phase(Phase::Main);
        self.reset_place();

        self.session.our_client_id = Some(client_id);
        self.server_name = server_name.to_string();
        // The lobby is wherever the server put us on arrival.
        self.lobby_name = memberships
            .get(&client_id)
            .and_then(|ch| channels.iter().find(|c| c.id == *ch))
            .map(|c| c.name.clone());
        // `ChannelDetails` follow, one per channel, and are keyed by
        // these ids — a stale set from an earlier list must not leak.
        self.session.channel_infos = channels.to_vec();
        self.session.channel_details.clear();
        self.rebuild_channels();
        self.session.pending_channel_join = None;
        let default_audio = PeerAudioSettings::default();
        for (&id, name) in users {
            let audio = peer_audio_from(
                self.settings
                    .peer_settings
                    .get(&peer_key(name))
                    .unwrap_or(&default_audio),
            );
            let channel_id = memberships.get(&id).copied().unwrap_or_default();
            self.session
                .users
                .insert(id, UserState::new(name.clone(), audio, channel_id));
        }

        // Start voice engine. We arrive in the lobby, where no
        // microphone is open (ANDROID-SPEC.md D53) — unless Settings is
        // showing its meter, which then stays on this device. Not read
        // from the roster: a list without us in it must not open a
        // microphone. `update_user_list` below settles the rest.
        self.voice_in_room = self.mic_previewing();
        self.sync_mic_local();
        // Streams play on the voice output.
        self.sync_stream_output();
        self.voice
            .tx
            .send(VoiceControl::Start {
                config: Box::new(self.engine_config()),
                our_client_id: Some(client_id),
                in_room: self.voice_in_room,
            })
            .ok();
        // Connected: stay connected off screen too (Android's foreground
        // service and its notification, D34, typed for the lobby or a
        // room, D63; nothing on the desktop).
        self.kept_alive = None;
        // A new connection starts out watched.
        self.waiting = false;
        self.sync_keep_alive(false);
        // Join ding, queued behind Start on the same channel so it
        // plays on the freshly started (or still-running) engine — for
        // a voice room only (1.5): connecting puts us in the lobby,
        // silent, and the ding is for joining voice. A reconnect that
        // puts us straight back in our room still dings.
        if !self.in_lobby() {
            self.play_chime(SoundType::UserJoined);
        }

        // Sync per-user audio settings to voice engine
        for (&id, user) in &self.session.users {
            self.voice.tx.send(VoiceControl::AddPeer(id)).ok();
            self.voice
                .tx
                .send(VoiceControl::SetPeerAudio(id, peer_audio_to(user.audio)))
                .ok();
        }

        // The name is the sidebar's title and the greeting the General
        // header's second line: neither repeats in chat on every login.
        let s = self.main.global::<State>();
        s.set_server_name(server_name.into());
        s.set_greeting(greeting.into());
        self.update_user_list();
        // The window is not brought forward: connecting changes what
        // it shows, wherever it is — in the tray after "start
        // minimized" with auto-connect, or behind a game when a
        // reconnect lands.
        // An automatic reconnect lands in the lobby like any connect;
        // go back to the room the drop took us out of (a saved
        // password serves, a missing one asks).
        if let Some(name) = self.rejoin_channel.take()
            && let Some(id) = self
                .session
                .channels
                .iter()
                .find(|c| c.name == name)
                .map(|c| c.id)
        {
            self.channel_clicked(id);
        }
    }

    /// Now that we know who a session is: the volume and mute saved
    /// for that person, whatever they were called when it was saved.
    /// (At the join only the name is known, and only an entry still
    /// filed under a name can be found by it — review P2-24.)
    pub(super) fn apply_saved_peer_audio(&mut self, client_id: u64, user_id: &client::UserId) {
        if Some(client_id) == self.session.our_client_id {
            return;
        }
        let Some(name) = self
            .session
            .users
            .get(&client_id)
            .map(|u| u.username.clone())
        else {
            return;
        };
        let (saved, moved) = self.settings.claim_peer_audio(user_id, &name);
        if moved {
            self.save_settings();
        }
        let Some(saved) = saved else {
            return;
        };
        if let Some(user) = self.session.users.get_mut(&client_id) {
            user.audio = peer_audio_from(&saved);
        }
        self.voice
            .tx
            .send(VoiceControl::SetPeerAudio(client_id, saved))
            .ok();
    }

    pub(super) fn handle_user_joined(&mut self, client_id: u64, username: String, channel_id: u16) {
        let saved = self
            .settings
            .peer_settings
            .get(&peer_key(&username))
            .cloned()
            .unwrap_or_default();

        self.voice.tx.send(VoiceControl::AddPeer(client_id)).ok();
        self.voice
            .tx
            .send(VoiceControl::SetPeerAudio(client_id, saved.clone()))
            .ok();

        let channel = self.channel_name(channel_id);
        self.push_activity(&t!(
            "chat-user-joined-channel",
            "name" => username.as_str(),
            "channel" => channel.as_str()
        ));
        self.rebuild_dms_model();
        // Off screen on a phone, the first voice into empty rooms is
        // news: someone is starting a call.
        self.alert_first_join(client_id, &username, channel_id);
        let mut user = UserState::new(username, peer_audio_from(&saved), channel_id);
        // `UserDetails` normally follows `UserJoined`; if it got here
        // first (a replaced session's details), honor it.
        if let Some((_, roles)) = self.session.details.get(&client_id) {
            user.role = role_of(roles);
        }
        self.session.users.insert(client_id, user);
        // Join ding only for arrivals into *our* channel — like the
        // classics, other rooms come and go silently.
        if Some(channel_id) == self.our_channel() {
            self.play_chime(SoundType::UserJoined);
        }
        self.update_user_list();
    }

    pub(super) fn handle_user_left(&mut self, client_id: u64, username: &str) {
        if let Some((user, _)) = self.session.details.remove(&client_id)
            && self.session.account_sessions.get(&user) == Some(&client_id)
        {
            // Online elsewhere still? That session stands for them.
            match self.session.details.iter().find(|(_, (u, _))| *u == user) {
                Some((other, _)) => {
                    self.session.account_sessions.insert(user, *other);
                }
                None => {
                    self.session.account_sessions.remove(&user);
                }
            }
        }
        self.session.telemetry_notes.remove(&client_id);
        self.session.profiles.remove(&client_id);
        self.rebuild_dms_model();
        self.voice.tx.send(VoiceControl::RemovePeer(client_id)).ok();
        let was_in_our_channel = self
            .session
            .users
            .remove(&client_id)
            .is_some_and(|u| Some(u.channel_id) == self.our_channel());
        self.session.active_sharers.remove(&client_id);

        // Close viewer if we were watching this user
        self.close_viewer(client_id);

        self.push_activity(&t!("chat-user-left", "name" => username));
        if was_in_our_channel {
            self.play_chime(SoundType::UserLeft);
        }
        self.update_user_list();
    }

    /// In the lobby: connected, but in no room yet (DECISIONS.md S15).
    pub(super) fn in_lobby(&self) -> bool {
        self.our_channel()
            .map(|c| self.channel_name(c))
            .is_some_and(|name| Some(name) == self.lobby_name)
    }

    /// Where voice is wanted: a voice room — not the lobby, not the AFK
    /// room, where the relay drops it — or a microphone
    /// test or Settings' meter, which need it anywhere.
    pub(super) fn voice_room_wanted(&self) -> bool {
        self.mic_previewing() || !self.out_of_voice()
    }

    /// In the lobby or the AFK room: connected where the relay drops
    /// voice.
    pub(super) fn out_of_voice(&self) -> bool {
        let afk = self.our_channel().is_some_and(|id| {
            self.session
                .channel_details
                .get(&id)
                .is_some_and(|f| f.is_afk)
                || self.session.channels.iter().any(|c| c.id == id && c.is_afk)
        });
        self.in_lobby() || afk
    }

    /// In a voice room: a session, and a room in it that carries voice.
    pub(super) fn in_voice_room(&self) -> bool {
        self.session.our_client_id.is_some() && !self.out_of_voice()
    }

    /// The tray's icon and menu, after anything they show may have
    /// moved (the desktop with the `tray` feature; nothing elsewhere).
    pub(super) fn sync_tray(&self) {
        #[cfg(feature = "tray")]
        super::tray::sync(self);
    }

    /// The channel we are currently in, per server echo.
    pub(super) fn our_channel(&self) -> Option<u16> {
        self.session
            .our_client_id
            .and_then(|id| self.session.users.get(&id))
            .map(|u| u.channel_id)
    }

    /// Whether `client_id` is in the channel we are in (us included).
    pub(super) fn in_our_channel(&self, client_id: u64) -> bool {
        self.session
            .users
            .get(&client_id)
            .is_some_and(|u| Some(u.channel_id) == self.our_channel())
    }

    pub(super) fn channel_name(&self, channel_id: u16) -> String {
        self.session
            .channels
            .iter()
            .find(|c| c.id == channel_id)
            .map_or_else(|| format!("#{channel_id}"), |c| c.name.clone())
    }

    pub(super) fn handle_user_moved(&mut self, client_id: u64, channel_id: u16) {
        let our_channel_before = self.our_channel();
        let old = if let Some(user) = self.session.users.get_mut(&client_id) {
            let old = user.channel_id;
            user.channel_id = channel_id;
            Some(old)
        } else {
            None
        };

        if Some(client_id) == self.session.our_client_id {
            // Our own move confirmed — close the prompt if it drove
            // this, and ding into the new room. Back into the lobby
            // (an admin's move, a kick) there is no room to ding
            // into: the banner says where we are.
            let asked = self.session.pending_channel_join.take() == Some(channel_id);
            let from_lobby =
                our_channel_before.is_none_or(|c| Some(self.channel_name(c)) == self.lobby_name);
            self.close_channel_prompt();
            self.main.global::<State>().set_channel_password("".into());
            if self.in_lobby() {
                // Out of a voice room (Leave call, an admin's move): the
                // leave chime, as hanging up sounds.
                if our_channel_before.is_some_and(|c| Some(self.channel_name(c)) != self.lobby_name)
                {
                    self.play_chime(SoundType::UserLeft);
                }
                self.update_user_list();
                self.left_voice();
                return;
            }
            let channel = self.channel_name(channel_id);
            self.push_activity(&t!("chat-you-moved", "channel" => channel.as_str()));
            // The streams for the room first (a phone opens them only
            // now, D53), then the ding — on the new output, not the old.
            self.sync_voice_room();
            self.play_chime(SoundType::UserJoined);
            // Into a call by our own hand, or out of the lobby: Channel
            // view shows it.
            if asked || from_lobby {
                self.joined_voice();
            }
        } else {
            let name = self.username_of(client_id);
            let channel = self.channel_name(channel_id);
            self.push_activity(&t!(
                "chat-user-moved",
                "name" => name.as_str(),
                "channel" => channel.as_str()
            ));
            // Out of the AFK room into empty rooms: a call starting too.
            if old.is_some_and(|room| self.is_quiet_room(room)) {
                self.alert_first_join(client_id, &name, channel_id);
            }
            if Some(channel_id) == our_channel_before {
                // Someone stepped into our room.
                self.play_chime(SoundType::UserJoined);
            } else if old.is_some() && old == our_channel_before {
                // Someone stepped out of our room.
                self.play_chime(SoundType::UserLeft);
            }
        }
        self.update_user_list();
    }

    /// The server hot-reloaded its channel list: resync wholesale.
    /// Ids are renumbered, so an open password prompt is re-targeted by
    /// channel *name* (and closed if that channel is gone). Deliberately
    /// no join/leave sounds — an admin edit shouldn't set off a chorus.
    pub(super) fn handle_channels_updated(
        &mut self,
        channels: &[client::ChannelInfo],
        memberships: &HashMap<u64, u16>,
    ) {
        let pending_name = self.session.pending_channel_join.and_then(|id| {
            self.session
                .channels
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.name.clone())
        });

        // Ids are renumbered: the facts keyed by the old ids are void
        // until the server's fresh `ChannelDetails` land.
        self.session.channel_infos = channels.to_vec();
        self.session.channel_details.clear();
        self.rebuild_channels();
        for (id, channel_id) in memberships {
            if let Some(user) = self.session.users.get_mut(id) {
                user.channel_id = *channel_id;
            }
        }

        self.session.pending_channel_join = pending_name
            .as_ref()
            .and_then(|name| self.session.channels.iter().find(|c| &c.name == name))
            .map(|c| c.id);
        if pending_name.is_some() && self.session.pending_channel_join.is_none() {
            // The channel the prompt was for no longer exists.
            self.channel_password_cancel();
        }

        let server = self.server_name.clone();
        self.push_activity(&t!("chat-channels-updated", "server" => server.as_str()));
        // The list the server just sent is the answer to a create or
        // an edit the dialog is waiting on.
        if self
            .session
            .chat
            .channel_dialog
            .as_ref()
            .is_some_and(|d| d.pending)
        {
            self.channel_dialog_cancel();
        }
        // An edit left open names its channel by an id, a place in the
        // list that just changed: it follows the channel by the name it
        // was opened with, as the password prompt does, and closes when
        // that channel is gone. Left alone, its Save went to whichever
        // channel had taken the place.
        let open_edit = self
            .session
            .chat
            .channel_dialog
            .as_ref()
            .filter(|d| d.editing.is_some())
            .map(|d| d.name.clone());
        if let Some(name) = open_edit {
            let now = channels.iter().find(|c| c.name == name).map(|c| c.id);
            if now.is_none() {
                self.channel_dialog_cancel();
            } else if let Some(dialog) = self.session.chat.channel_dialog.as_mut() {
                dialog.editing = now;
            }
        }
        self.update_user_list();
    }

    /// Derive the sidebar's channel list from the wire list, the
    /// per-channel facts and what this session may see (DECISIONS.md S7: a
    /// `min_role` above our rank hides the channel; `MANAGE_CHANNELS`
    /// sees everything).
    pub(super) fn rebuild_channels(&mut self) {
        let our_rank = self.our_rank();
        let sees_all = client::permissions::has(
            self.session.permissions,
            client::permissions::MANAGE_CHANNELS,
        );
        self.session.channels = self
            .session
            .channel_infos
            .iter()
            .map(|c| {
                let facts = self.session.channel_details.get(&c.id);
                let gate_rank = facts.and_then(|f| f.min_role).and_then(builtin_rank);
                ChannelMeta {
                    id: c.id,
                    name: c.name.clone(),
                    locked: c.has_password,
                    user_limit: c.user_limit,
                    members_only: facts.is_some_and(|f| f.min_role.is_some()),
                    temporary: facts.is_some_and(|f| !f.permanent),
                    is_afk: facts.is_some_and(|f| f.is_afk),
                    owned: facts
                        .and_then(|f| f.owner)
                        .is_some_and(|owner| Some(owner) == self.session.our_user_id),
                    // Config channels have no owner and stable id 0.
                    from_config: facts.is_none_or(|f| f.stable_id == 0),
                    // A gate we cannot rank (a custom role) is left to
                    // the server: the channel stays visible and
                    // `JoinChannel` says no. The lobby is nowhere:
                    // its row and its members (us, until we pick a
                    // room) stay out entirely.
                    hidden: (!sees_all && gate_rank.is_some_and(|needed| needed > our_rank))
                        || self.lobby_name.as_deref() == Some(c.name.as_str()),
                }
            })
            .collect();
    }

    /// What this session may do, as the bools the UI draws from
    /// (spec §8: the server decides; the client renders).
    pub(super) fn push_permissions(&mut self) {
        use client::permissions as p;
        let has = |bit: u64| p::has(self.session.permissions, bit);
        let s = self.main.global::<State>();
        s.set_perm_move(has(p::MANAGE_CHANNELS));
        s.set_perm_create_channels(has(p::CREATE_CHANNELS));
        s.set_perm_create_invites(has(p::CREATE_INVITES));
        s.set_perm_manage_invites(has(p::MANAGE_INVITES));
        s.set_perm_panel(crate::adminui::any_section(self.session.permissions));
        s.set_server_persistent(self.session.server_persistent);
        self.sync_camera_button();
        crate::settingsui::refresh_role_line(self);
        crate::adminui::permissions_changed(self);
    }

    /// Does a message name us — the nickname as a whole word, or
    /// `@nickname`? Case-insensitive.
    pub(super) fn mentions_us(&self, text: &str) -> bool {
        let nick = self.settings.user.nickname.trim().to_lowercase();
        if nick.is_empty() {
            return false;
        }
        text.to_lowercase()
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '@'))
            .any(|word| word.trim_start_matches('@') == nick)
    }

    /// The chat preferences the rows read (Settings → General → Chat).
    pub fn push_ui_prefs(&self) {
        let s = self.main.global::<State>();
        s.set_show_timestamps(self.settings.ui.show_timestamps);
        s.set_compact_rows(self.settings.ui.compact_rows);
        s.set_sidebar_width(f32::from(self.settings.ui.sidebar_width.clamp(220, 480)));
    }

    /// The sidebar's edge was let go: keep the width.
    pub(super) fn sidebar_resized(&mut self, width: f32) {
        let width = width.clamp(220.0, 480.0).round() as u16;
        if width != self.settings.ui.sidebar_width {
            self.settings.ui.sidebar_width = width;
            self.save_settings();
        }
    }

    /// Push-to-talk on or off: tell the engine, and the mic button
    /// what to say.
    pub fn apply_push_to_talk(&self) {
        let on = self.settings.audio.push_to_talk;
        self.voice.tx.send(VoiceControl::SetPushToTalk(on)).ok();
        let bind = self.settings.bind_for(BindableAction::PushToTalk);
        let s = self.main.global::<State>();
        s.set_ptt_mode(on);
        s.set_ptt_held(false);
        s.set_ptt_tooltip(
            if bind.is_empty() {
                t!("ptt-tooltip-unbound")
            } else {
                t!("ptt-tooltip", "key" => bind)
            }
            .into(),
        );
    }

    /// The byte budget an outgoing image is shrunk to fit: the setting,
    /// never above the wire cap.
    pub fn image_budget(&self) -> usize {
        let wanted = usize::try_from(self.settings.ui.image_max_kb)
            .unwrap_or(usize::MAX)
            .saturating_mul(1024);
        wanted.clamp(64 * 1024, client::MAX_CHAT_IMAGE_BYTES)
    }

    /// The join / leave chime, unless the settings silence it.
    pub(super) fn play_chime(&self, sound: SoundType) {
        if self.settings.sounds.join_leave_on() {
            self.voice.tx.send(VoiceControl::PlaySound(sound)).ok();
        }
    }

    /// The name the server knows this session by, while connected.
    pub fn session_name(&self) -> Option<&str> {
        if !self.connected {
            return None;
        }
        self.session
            .our_client_id
            .and_then(|id| self.session.users.get(&id))
            .map(|u| u.username.as_str())
    }

    /// Our role badge and level as the roster knows them (for the
    /// profile tab).
    pub fn our_role_and_level(&self) -> (Role, u16) {
        self.session
            .our_client_id
            .and_then(|id| self.session.users.get(&id))
            .map_or((Role::Unknown, 0), |u| (u.role, u.level))
    }

    /// The role table's ids in rank order (the panel's lists and the
    /// Role dropdown share it).
    pub(crate) fn role_table_in_rank_order(&self) -> Vec<client::RoleId> {
        let mut ids: Vec<(u16, client::RoleId)> = self
            .session
            .roles
            .values()
            .map(|r| (r.rank, r.id))
            .collect();
        ids.sort_unstable();
        ids.into_iter().map(|(_, id)| id).collect()
    }

    /// A role's name for people: the built-ins localized, a custom one
    /// as the table has it, `role N` for one we never heard of.
    pub(crate) fn role_name_of(&self, role: client::RoleId) -> String {
        match Role::from_int(i32::try_from(role).unwrap_or(0)) {
            Some(builtin) if builtin != Role::Unknown => role_name(builtin),
            _ => self
                .session
                .roles
                .get(&role)
                .map_or_else(|| format!("role {role}"), |r| r.name.clone()),
        }
    }

    /// A role as typed in `/grant`: any name in the table
    /// (case-insensitive) or an id.
    pub(super) fn parse_role_name(&self, text: &str) -> Option<client::RoleId> {
        let lower = text.trim().to_ascii_lowercase();
        self.session
            .roles
            .values()
            .find(|r| r.name == lower)
            .map(|r| r.id)
            .or_else(|| lower.parse().ok())
    }

    /// A client's highest-ranked role, as the table knows it (the
    /// badge and its color come from it); `None` for a built-in
    /// without a style, or no entry.
    pub(super) fn top_role_info(&self, client_id: u64) -> Option<&client::protocol::RoleInfo> {
        self.session
            .details
            .get(&client_id)
            .and_then(|(_, roles)| {
                roles
                    .iter()
                    .filter_map(|r| self.session.roles.get(r))
                    .max_by_key(|info| (info.rank, info.id))
            })
            .filter(|info| !info.icon.is_empty() || info.color != 0)
    }

    /// The name of a client's highest-ranked role, for the card.
    pub(super) fn top_role_name(&self, client_id: u64) -> String {
        let top = self
            .session
            .details
            .get(&client_id)
            .and_then(|(_, roles)| {
                roles
                    .iter()
                    .filter_map(|r| self.session.roles.get(r).map(|info| (info.rank, *r)))
                    .max()
            })
            .map(|(_, id)| id);
        match top {
            Some(id) => self.role_name_of(id),
            None => self
                .session
                .users
                .get(&client_id)
                .map_or_else(String::new, |u| role_name(u.role)),
        }
    }

    /// Push Settings → Appearance to every window: the main one, which
    /// has Settings and the admin panel in it, and each stream's.
    pub fn apply_look(&self) {
        let look = crate::look::Look::of(&self.settings);
        look.push(&self.main.global::<ui::Theme>());
        for viewer in self.viewers.values() {
            viewer.apply_look(look);
        }
    }

    /// A session's highest rank across its roles — from the server's
    /// table, so a custom role counts for the rank rule (a rank-29
    /// steward outranks organizers); a guest's until its details
    /// arrive.
    pub(super) fn rank_of_client(&self, client_id: u64) -> client::permissions::Rank {
        self.session.details.get(&client_id).map_or(
            client::permissions::RANK_GUEST,
            |(_, roles)| {
                roles
                    .iter()
                    .filter_map(|r| {
                        self.session
                            .roles
                            .get(r)
                            .map(|info| info.rank)
                            .or_else(|| builtin_rank(*r))
                    })
                    .max()
                    .unwrap_or(client::permissions::RANK_GUEST)
            },
        )
    }

    /// Our highest built-in rank, from our roles; a guest's when the
    /// details have not arrived yet.
    pub(super) fn our_rank(&self) -> client::permissions::Rank {
        self.session
            .our_client_id
            .map_or(client::permissions::RANK_GUEST, |id| {
                self.rank_of_client(id)
            })
    }

    /// Who a session is: their account, their roles, their level.
    pub(super) fn on_user_details(
        &mut self,
        client_id: u64,
        user_id: client::UserId,
        roles: &[client::RoleId],
        level: u16,
    ) {
        let before = self
            .session
            .details
            .insert(client_id, (user_id, roles.to_vec()));
        self.session.account_sessions.insert(user_id, client_id);
        if let Some(user) = self.session.users.get_mut(&client_id) {
            user.role = role_of(roles);
            user.level = level;
        }
        self.apply_saved_peer_audio(client_id, &user_id);
        if self.session.chat.dm_meta.contains_key(&user_id) {
            self.rebuild_dms_model();
        }
        if Some(client_id) == self.session.our_client_id {
            // Our own rank decides which gated channels we see
            // and which roles the menu may hand out.
            self.rebuild_channels();
            self.push_permissions();
        }
        self.update_user_list();
        if Some(client_id) == self.session.our_client_id
            && let Some((_, old)) = before
            && old != roles
        {
            let names: Vec<String> = roles.iter().map(|r| self.role_name_of(*r)).collect();
            let what = t!(
                "chat-your-roles-changed",
                "count" => names.len(),
                "roles" => names.join(", ")
            );
            self.push_activity(&what);
            self.show_toast(ToastKind::Info, &what);
        }
    }

    /// The server has another channel list, with ids of its own.
    pub(super) fn on_channel_list(
        &mut self,
        channels: &[client::ChannelInfo],
        memberships: &HashMap<u64, u16>,
    ) {
        // A channel's menu holds its wire id, which a reload on
        // the server can give to another channel: close it
        // rather than act on the wrong one.
        if matches!(self.menu_target, Some(MenuTarget::Channel(_))) {
            self.close_menu();
        }
        // Ids renumbered: the server sends the timers and the
        // recordings again, by their new ids (1.5).
        self.session.live.clocks.clear();
        self.session.live.recording.clear();
        self.handle_channels_updated(channels, memberships);
        crate::adminui::channels_changed(self);
    }
}
