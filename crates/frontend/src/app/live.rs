//! What changes by the second in a voice channel (1.5): the channel
//! timer, recordings, and the "Server" conversation the recordings
//! arrive in.
//!
//! The server sends a channel timer's elapsed time on each edge and a
//! recording's on start; this side counts on from its own monotonic
//! clock. One 1 s timer rewrites the channel rows' timer text in place,
//! and runs only while a timer runs and the main screen is drawn.
//!
//! A recording the user was in arrives from Server: a file card in a
//! conversation of its own, pinned first among the DMs. Its Save is a
//! streamed download written to disk as it comes, not a blob held in
//! memory — an hour is a third of a gigabyte.
//!
//! A transcribed recording's transcript (1.7.0) follows as three more
//! cards under it — text, JSON and captions — saved the same way. The
//! server sends a listed recording's transcript before the list, so its
//! cards land right under their recording; a live one, written after
//! the WAV, lands at the end.
//!
//! A child of `app`: everything private to `AppState` is in reach
//! through `super::*`, so these are the same methods, only filed.

use app_core::chat::{ChatItem, FileMeta};
use client::protocol::recording::{
    clock_label, RecordingDenyReason, RecordingItem, RecordingStopReason, TranscriptFile,
};

#[allow(clippy::wildcard_imports)]
use super::*;

/// The "Server" conversation's key: no account has it.
pub(crate) const SERVER_CONV_KEY: client::UserId = [0xFE; 32];

/// Set in a transcript card's id: no recording's id is this high.
const TRANSCRIPT_CARD: u64 = 1 << 62;

/// A transcript card's id in the "Server" conversation: apart from the
/// recordings' own ids (their `rec_id`).
fn transcript_card_id(rec_id: u64, index: usize) -> u64 {
    TRANSCRIPT_CARD | (rec_id << 2) | (index as u64 & 3)
}

/// The rows a page of older recordings could take: for each, its line,
/// a day divider and its card, the transcript's line and three cards.
const PAGE_ROOM: u16 = 175;

/// How long the "Load earlier" row waits for a page before it can be
/// asked for again: a server whose store did not answer says nothing.
const PAGE_WAIT: Duration = Duration::from_secs(10);

/// The oldest recording in the "Server" conversation, which an older
/// page goes on from.
fn oldest_recording(rows: &[ChatItem]) -> Option<u64> {
    rows.iter()
        .filter_map(ChatItem::message_id)
        .filter(|id| id & TRANSCRIPT_CARD == 0)
        .min()
}

/// What a recording is, on the line over its card.
fn recording_line(item: &RecordingItem) -> String {
    t!(
        "recording-card",
        "channel" => item.channel.as_str(),
        "duration" => clock_label(item.duration_ms),
        "name" => item.started_by.as_str()
    )
}

/// A row of the "Server" conversation, `id`, about a recording started
/// at `started_at`.
fn server_meta(id: u64, started_at: u64) -> Meta {
    Meta {
        id,
        ts: format_wall_time(started_at),
        ts_ms: started_at,
        day: local_day(started_at),
        user: t!("server"),
        author: None,
        own: false,
        pending: false,
    }
}

fn recording_file(item: &RecordingItem) -> FileMeta {
    FileMeta {
        blob: item.blob_id,
        name: item.file_name.clone(),
        mime: "audio/wav".to_string(),
        size: u32::try_from(item.size).unwrap_or(u32::MAX),
    }
}

fn transcript_file(file: &TranscriptFile) -> FileMeta {
    FileMeta {
        blob: file.blob_id,
        name: file.file_name.clone(),
        mime: file.mime.clone(),
        size: u32::try_from(file.size).unwrap_or(u32::MAX),
    }
}

/// A page of older recordings, each with its transcript, as rows to put
/// in front: what `push_recording_card` and `push_transcript_cards`
/// append for a newer one, oldest first.
fn page_rows(page: &[(&RecordingItem, Vec<TranscriptFile>)]) -> Vec<ChatItem> {
    let mut rows = Vec::new();
    let mut day = None;
    for (item, transcript) in page {
        let meta = server_meta(item.rec_id, item.started_at);
        // Before the line, which belongs to the card under it.
        if day != Some(meta.day) {
            day = Some(meta.day);
            rows.push(ChatItem::DayMarker {
                label: day_label(meta.day),
                day: meta.day,
            });
        }
        rows.push(ChatItem::System {
            body: recording_line(item),
        });
        rows.push(ChatItem::File {
            meta,
            file: recording_file(item),
        });
        if transcript.is_empty() {
            continue;
        }
        rows.push(ChatItem::System {
            body: t!("recording-transcript-card", "channel" => item.channel.as_str()),
        });
        for (i, file) in transcript.iter().enumerate() {
            rows.push(ChatItem::File {
                meta: server_meta(transcript_card_id(item.rec_id, i), item.started_at),
                file: transcript_file(file),
            });
        }
    }
    rows
}

/// A recording running in a channel, as this session knows it.
#[derive(Debug, Clone)]
pub(crate) struct Running {
    pub since: Instant,
    pub by: String,
    /// Its people are under this in [`Live::recorded`].
    pub rec_id: u64,
}

/// The per-session state of this module.
#[derive(Debug, Default)]
pub(crate) struct Live {
    /// When each occupied channel's timer started, on our clock.
    pub clocks: HashMap<u16, Instant>,
    /// Recordings running, by channel.
    pub recording: HashMap<u16, Running>,
    /// The server fixes who is recorded when it starts
    /// (`features::FIXED_RECORDINGS`).
    pub fixed_recordings: bool,
    /// Whom each recording is of, by its id: a new channel list clears
    /// `recording`, and the server names what runs again without this.
    /// Unknown when it ran before we connected, and on a server that
    /// adds whoever joins.
    pub recorded: HashMap<u64, HashSet<client::UserId>>,
    /// Our recordings, by their file.
    pub items: HashMap<[u8; 32], RecordingItem>,
    /// An older page is asked for (`load_older_recordings`), counted so
    /// that its timeout ends no later one.
    page_asked: Option<u32>,
    pages_asked: u32,
    /// Streamed downloads in progress: the file and where its card is.
    pub downloads: HashMap<[u8; 32], (String, u64)>,
    /// Transcript files shown, by their blob: their recording, name and
    /// size (1.7.0).
    pub transcript_files: HashMap<[u8; 32], (u64, String, u64)>,
    /// Transcripts that came before their recording's card.
    pub waiting_transcripts: HashMap<u64, Vec<TranscriptFile>>,
}

fn since(elapsed_ms: u64) -> Instant {
    let now = Instant::now();
    now.checked_sub(Duration::from_millis(elapsed_ms))
        .unwrap_or(now)
}

fn ms_since(at: Instant) -> u64 {
    u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl AppState {
    // ── The channel timer ───────────────────────────────────────────

    pub(super) fn take_channel_clock(&mut self, channel_id: u16, running_ms: Option<u64>) {
        match running_ms {
            Some(ms) => {
                self.session.live.clocks.insert(channel_id, since(ms));
            }
            None => {
                self.session.live.clocks.remove(&channel_id);
            }
        }
        self.update_user_list();
        self.sync_clock_timer();
    }

    /// A channel's timer text, `HH:MM:SS`, or nothing.
    pub(super) fn timer_label(&self, channel_id: u16) -> String {
        self.session
            .live
            .clocks
            .get(&channel_id)
            .map(|at| clock_label(ms_since(*at)))
            .unwrap_or_default()
    }

    /// What a channel's row shows of this module: its timer, whether
    /// it is recording, and what we may do about that.
    pub(super) fn decorate_channel_row(&self, row: &mut UserRow, channel_id: u16) {
        row.timer_label = self.timer_label(channel_id).into();
        let may_record =
            client::permissions::has(self.session.permissions, client::permissions::RECORD);
        match self.session.live.recording.get(&channel_id) {
            Some(rec) => {
                row.recording = true;
                row.can_stop_recording = may_record;
                row.rec_tip = t!(
                    "recording-tip",
                    "name" => rec.by.as_str(),
                    "elapsed" => clock_label(ms_since(rec.since))
                )
                .into();
            }
            None => {
                row.can_record = may_record
                    && self.our_channel() == Some(channel_id)
                    && !self.in_lobby()
                    && !self
                        .session
                        .channels
                        .iter()
                        .any(|c| c.id == channel_id && c.is_afk);
            }
        }
    }

    /// Run the 1 s timer while there is a count to show and someone to
    /// see it; stop it otherwise.
    pub(super) fn sync_clock_timer(&mut self) {
        let wanted = (!self.session.live.clocks.is_empty()
            || !self.session.live.recording.is_empty())
            && self.main_on_screen();
        if wanted == self.clock_timer.running() {
            return;
        }
        if wanted {
            self.clock_timer
                .start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
                    with_current(AppState::tick_clocks)
                });
        } else {
            self.clock_timer.stop();
        }
    }

    /// Once a second: the channel rows' timer text and recording tips,
    /// in place; nothing else is rebuilt.
    fn tick_clocks(&mut self) {
        if !self.main_on_screen() {
            self.sync_clock_timer();
            return;
        }
        for i in 0..self.users_model.row_count() {
            let Some(mut row) = self.users_model.row_data(i) else {
                continue;
            };
            if !row.is_channel {
                continue;
            }
            let Ok(channel_id) = u16::try_from(row.channel_id) else {
                continue;
            };
            let before = row.clone();
            self.decorate_channel_row(&mut row, channel_id);
            if row != before {
                self.users_model.set_row_data(i, row);
            }
        }
        self.refresh_stage_header();
    }

    // ── Recordings in channels ──────────────────────────────────────

    pub(super) fn take_recording_started(
        &mut self,
        rec_id: u64,
        channel_id: u16,
        elapsed_ms: u64,
        by_name: &str,
    ) {
        let fresh = elapsed_ms < 5_000;
        // The server says 0 only to the people there at the start.
        if elapsed_ms == 0 && self.session.live.fixed_recordings {
            let people = self
                .session
                .users
                .iter()
                .filter(|(_, u)| u.channel_id == channel_id)
                .filter_map(|(id, _)| self.account_of(*id))
                .collect();
            self.session.live.recorded.insert(rec_id, people);
        }
        let name = self.channel_name(channel_id);
        self.session.live.recording.insert(
            channel_id,
            Running {
                since: since(elapsed_ms),
                by: by_name.to_string(),
                rec_id,
            },
        );
        if fresh {
            self.push_activity(&t!(
                "activity-recording-started",
                "name" => by_name,
                "channel" => name.as_str()
            ));
            if self.our_channel() == Some(channel_id) {
                self.play_chime(SoundType::RecordingStarted);
            }
        }
        self.update_user_list();
        self.sync_clock_timer();
        // A recording hears us even alone: the microphone sends now.
        self.sync_voice_room();
    }

    pub(super) fn take_recording_stopped(
        &mut self,
        channel_id: u16,
        duration_ms: u64,
        reason: RecordingStopReason,
        by_name: Option<String>,
    ) {
        self.session.live.recording.remove(&channel_id);
        let name = self.channel_name(channel_id);
        let duration = clock_label(duration_ms);
        let line = if let (RecordingStopReason::Stopped, Some(by)) = (reason, by_name) {
            t!(
                "activity-recording-stopped-by",
                "name" => by.as_str(),
                "channel" => name.as_str(),
                "duration" => duration.as_str()
            )
        } else {
            t!(
                "activity-recording-ended",
                "channel" => name.as_str(),
                "duration" => duration.as_str(),
                "why" => stop_reason(reason)
            )
        };
        self.push_activity(&line);
        if self.our_channel() == Some(channel_id) {
            self.play_chime(SoundType::RecordingStopped);
        }
        self.update_user_list();
        self.sync_clock_timer();
        self.sync_voice_room();
    }

    /// `client_id` came into a room after its recording started, and the
    /// people being recorded should not take their words for kept.
    pub(super) fn not_recorded(&self, client_id: u64, channel_id: u16) -> bool {
        self.session
            .live
            .recording
            .get(&channel_id)
            .and_then(|rec| self.session.live.recorded.get(&rec.rec_id))
            .zip(self.account_of(client_id))
            .is_some_and(|(people, user)| !people.contains(&user))
    }

    pub(super) fn take_recording_denied(&mut self, channel_id: u16, reason: RecordingDenyReason) {
        // We pressed Record in a room whose recording we are not in: we
        // may still stop it, as from anywhere.
        if reason == RecordingDenyReason::AlreadyRecording
            && !self.session.live.recording.contains_key(&channel_id)
        {
            self.ask_stop_recording(channel_id);
            return;
        }
        self.show_toast(ToastKind::Warning, &t!(deny_reason_key(reason)));
    }

    /// We moved into `channel_id`: say so if it is recording.
    pub(super) fn arrived_in(&mut self, channel_id: u16) {
        if self.session.live.recording.contains_key(&channel_id) {
            self.show_toast(ToastKind::Info, &t!("recording-joined-toast"));
            self.play_chime(SoundType::RecordingStarted);
        }
    }

    /// The record button, the menu entry, `/record`.
    pub(super) fn start_recording(&mut self, channel_id: u16) {
        self.network
            .tx
            .send(NetworkControl::Send(ClientMessage::StartRecording {
                channel_id,
            }))
            .ok();
    }

    /// The REC label's stop, the menu entry: asked first. `/record stop`
    /// is not (it was typed).
    pub(super) fn ask_stop_recording(&mut self, channel_id: u16) {
        let name = self.channel_name(channel_id);
        let live = &self.session.live;
        let body = match live.recording.get(&channel_id) {
            None => t!("recording-stop-body-outside"),
            Some(running) => match live.recorded.get(&running.rec_id) {
                Some(people) => t!("recording-stop-body", "count" => people.len()),
                None => t!("recording-stop-body-unknown"),
            },
        };
        self.ask(
            Confirm::StopRecording { channel_id },
            &Question {
                title: t!("recording-stop-title", "channel" => name.as_str()),
                body,
                label: t!("recording-stop"),
                keep: Some(t!("recording-keep")),
                grave: false,
            },
        );
    }

    pub(super) fn stop_recording(&mut self, channel_id: u16) {
        self.network
            .tx
            .send(NetworkControl::Send(ClientMessage::StopRecording {
                channel_id,
            }))
            .ok();
    }

    /// `/record`, `/record stop`: in our channel.
    pub(super) fn handle_record_command(&mut self, args: &str) {
        let Some(channel_id) = self.our_channel().filter(|_| !self.in_lobby()) else {
            self.push_command_output(&t!("recording-join-first"));
            return;
        };
        if args.trim().eq_ignore_ascii_case("stop") {
            self.stop_recording(channel_id);
        } else {
            self.start_recording(channel_id);
        }
    }

    // ── The "Server" conversation ───────────────────────────────────

    /// Its row exists, first among the DMs, never fetched from the DM
    /// store.
    pub(super) fn ensure_server_conv(&mut self) {
        self.session
            .chat
            .dm_meta
            .entry(SERVER_CONV_KEY)
            .or_insert_with(|| DmMeta {
                name: t!("server"),
                unread: 0,
                last_ts: 0,
                last_msg_id: 0,
                fetched: true,
                ..Default::default()
            });
        if !self.session.chat.dm_order.contains(&SERVER_CONV_KEY) {
            self.session.chat.dm_order.insert(0, SERVER_CONV_KEY);
            self.with_conversation(Some(SERVER_CONV_KEY), |app| {
                app.push_system_here(&t!("server-conv-lead"));
            });
        }
    }

    fn push_recording_card(&mut self, item: &RecordingItem) {
        let meta = server_meta(item.rec_id, item.started_at);
        let file = recording_file(item);
        self.session.live.items.insert(item.blob_id, item.clone());
        if let Some(conv) = self.session.chat.dm_meta.get_mut(&SERVER_CONV_KEY)
            && item.started_at >= conv.last_ts
        {
            conv.last_ts = item.started_at;
            conv.preview = item.file_name.clone();
            conv.preview_mine = false;
        }
        self.with_conversation(Some(SERVER_CONV_KEY), |app| {
            // Before the line, which belongs to the card under it.
            app.mark_day(meta.day);
            app.push_system_here(&recording_line(item));
            app.push_file_here(&meta, file);
        });
        if let Some(files) = self.session.live.waiting_transcripts.remove(&item.rec_id) {
            self.push_transcript_cards(item, &files);
        }
    }

    /// A recording's transcript files, as cards under a line saying
    /// what they are.
    fn push_transcript_cards(&mut self, item: &RecordingItem, files: &[TranscriptFile]) {
        let fresh: Vec<&TranscriptFile> = files
            .iter()
            .filter(|f| !self.session.live.transcript_files.contains_key(&f.blob_id))
            .collect();
        if fresh.is_empty() {
            return;
        }
        for f in &fresh {
            self.session
                .live
                .transcript_files
                .insert(f.blob_id, (item.rec_id, f.file_name.clone(), f.size));
        }
        let rec_id = item.rec_id;
        let started_at = item.started_at;
        let channel = item.channel.clone();
        self.with_conversation(Some(SERVER_CONV_KEY), |app| {
            app.mark_day(local_day(started_at));
            app.push_system_here(&t!(
                "recording-transcript-card",
                "channel" => channel.as_str()
            ));
            for (i, f) in fresh.iter().enumerate() {
                let meta = server_meta(transcript_card_id(rec_id, i), started_at);
                app.push_file_here(&meta, transcript_file(f));
            }
        });
    }

    /// A recording's transcript (1.7.0): under its card, or kept until
    /// the card comes (a listed recording's is sent before the list).
    pub(super) fn take_recording_transcript(&mut self, rec_id: u64, files: Vec<TranscriptFile>) {
        let item = self
            .session
            .live
            .items
            .values()
            .find(|i| i.rec_id == rec_id)
            .cloned();
        let Some(item) = item else {
            self.session.live.waiting_transcripts.insert(rec_id, files);
            return;
        };
        let known = files
            .iter()
            .all(|f| self.session.live.transcript_files.contains_key(&f.blob_id));
        self.push_transcript_cards(&item, &files);
        if !known {
            let notice = t!("recording-transcript-ready", "channel" => item.channel.as_str());
            self.show_toast(ToastKind::Success, &notice);
        }
    }

    fn note_unseen(&mut self, items: &[RecordingItem]) {
        let unseen = u32::try_from(items.iter().filter(|i| !i.seen).count()).unwrap_or(0);
        let newest = items.iter().map(|i| i.rec_id).max().unwrap_or(0);
        let open = self.session.chat.active_dm == Some(SERVER_CONV_KEY);
        if let Some(meta) = self.session.chat.dm_meta.get_mut(&SERVER_CONV_KEY) {
            meta.last_msg_id = meta.last_msg_id.max(newest);
            if !open {
                meta.unread += unseen;
            }
        }
        if open && unseen > 0 {
            self.mark_recordings_seen(newest);
        }
        self.rebuild_dms_model();
    }

    /// Our recordings, newest first: after `Session`, or an older page
    /// (`load_older_recordings`).
    pub(super) fn take_recordings(&mut self, items: &[RecordingItem], more: bool) {
        self.older_page_done();
        if items.is_empty() && !self.session.chat.dm_order.contains(&SERVER_CONV_KEY) {
            return;
        }
        self.ensure_server_conv();
        // Older than everything shown: in front. Told by the ids, not by
        // having asked, so a page that comes late still goes there.
        let oldest = self.with_conversation(Some(SERVER_CONV_KEY), |app| {
            app.session.chat.history_more = more;
            oldest_recording(app.history.rows())
        });
        if self.session.chat.active_dm == Some(SERVER_CONV_KEY) {
            self.main.global::<State>().set_history_more(more);
        }
        if oldest.is_some_and(|oldest| items.iter().all(|i| i.rec_id < oldest)) {
            self.prepend_recordings(items);
        } else {
            for item in items.iter().rev() {
                if !self.session.live.items.contains_key(&item.blob_id) {
                    self.push_recording_card(item);
                }
            }
        }
        self.note_unseen(items);
    }

    /// An older page, in front of what the conversation shows but for
    /// its first line, which says what the conversation is.
    fn prepend_recordings(&mut self, items: &[RecordingItem]) {
        let live = &mut self.session.live;
        let mut page = Vec::with_capacity(items.len());
        for item in items.iter().rev() {
            live.items.insert(item.blob_id, item.clone());
            let transcript = live
                .waiting_transcripts
                .remove(&item.rec_id)
                .unwrap_or_default();
            for f in &transcript {
                live.transcript_files
                    .insert(f.blob_id, (item.rec_id, f.file_name.clone(), f.size));
            }
            page.push((item, transcript));
        }
        let mut rows = page_rows(&page);
        if rows.is_empty() {
            return;
        }
        let lead = ChatItem::System {
            body: t!("server-conv-lead"),
        };
        let last_day = rows.iter().rev().find_map(ChatItem::day);
        self.with_conversation(Some(SERVER_CONV_KEY), |app| {
            let has_lead = matches!(
                (app.history.rows().first(), &lead),
                (Some(ChatItem::System { body: first }), ChatItem::System { body }) if first == body
            );
            if has_lead {
                rows.insert(0, lead);
            }
            let inserted = app.history.prepend_rows(rows);
            app.sync_prepend(inserted);
            if has_lead && let Some(delta) = app.history.remove_row(inserted) {
                app.sync_range(&delta);
            }
            // The divider that used to come first is one too many when
            // the page ends on the same day.
            let redundant = matches!(
                app.history.rows().get(inserted),
                Some(ChatItem::DayMarker { day, .. }) if Some(*day) == last_day
            );
            if redundant && let Some(delta) = app.history.remove_row(inserted) {
                app.sync_range(&delta);
            }
        });
    }

    /// "Load earlier" in the Server conversation: the recordings before
    /// the oldest one shown.
    pub(super) fn load_older_recordings(&mut self) {
        if self.session.live.page_asked.is_some() {
            return;
        }
        if !self.history.room_for_page(PAGE_ROOM) {
            self.push_system_here(&t!("chat-earlier-limit"));
            return;
        }
        let before = oldest_recording(self.history.rows());
        self.session.live.pages_asked += 1;
        let page = self.session.live.pages_asked;
        self.session.live.page_asked = Some(page);
        self.main.global::<State>().set_history_loading(true);
        self.network
            .tx
            .send(NetworkControl::Send(ClientMessage::FetchRecordings {
                before,
            }))
            .ok();
        slint::Timer::single_shot(PAGE_WAIT, move || {
            with_current(|app| {
                if app.session.live.page_asked == Some(page) {
                    app.older_page_done();
                }
            });
        });
    }

    fn older_page_done(&mut self) {
        if self.session.live.page_asked.take().is_some()
            && self.session.chat.active_dm == Some(SERVER_CONV_KEY)
        {
            self.main.global::<State>().set_history_loading(false);
        }
    }

    /// The Server conversation's older page is on its way.
    pub(super) fn older_page_asked(&self) -> bool {
        self.session.live.page_asked.is_some()
    }

    /// A recording we were in is ready.
    pub(super) fn take_recording_ready(&mut self, item: &RecordingItem) {
        self.ensure_server_conv();
        self.push_recording_card(item);
        self.note_unseen(std::slice::from_ref(item));
        let notice = t!("recording-ready", "channel" => item.channel.as_str());
        self.show_toast(ToastKind::Success, &notice);
    }

    pub(super) fn mark_recordings_seen(&mut self, up_to: u64) {
        self.network
            .tx
            .send(NetworkControl::Send(ClientMessage::MarkRecordingsSeen {
                up_to,
            }))
            .ok();
    }

    /// "Remove recording…" on a card: asked first, since a recording
    /// off the list has no way back onto it.
    pub(super) fn ask_remove_recording(&mut self, blob: [u8; 32]) {
        self.ask(
            Confirm::RemoveRecording { blob },
            &Question {
                title: t!("recording-remove-title"),
                body: t!("recording-remove-body"),
                label: t!("remove"),
                keep: None,
                grave: true,
            },
        );
    }

    /// Off our list, from the recording's card or from its transcript's:
    /// the two go together.
    pub(super) fn remove_recording(&mut self, blob: [u8; 32]) {
        let blob = match self.session.live.transcript_files.get(&blob) {
            Some(&(rec_id, _, _)) => {
                let Some(wav) = self
                    .session
                    .live
                    .items
                    .values()
                    .find(|i| i.rec_id == rec_id)
                    .map(|i| i.blob_id)
                else {
                    return;
                };
                wav
            }
            None => blob,
        };
        let Some(item) = self.session.live.items.remove(&blob) else {
            return;
        };
        let transcript: Vec<[u8; 32]> = self
            .session
            .live
            .transcript_files
            .iter()
            .filter(|(_, (rec, _, _))| *rec == item.rec_id)
            .map(|(b, _)| *b)
            .collect();
        for b in &transcript {
            self.session.live.transcript_files.remove(b);
        }
        let card_ids: Vec<u64> = (0..transcript.len())
            .map(|i| transcript_card_id(item.rec_id, i))
            .collect();
        self.with_conversation(Some(SERVER_CONV_KEY), |app| {
            for id in card_ids {
                if let Some(delta) = app.history.delete_message(id) {
                    app.sync_range(&delta);
                }
            }
        });
        self.network
            .tx
            .send(NetworkControl::Send(ClientMessage::RemoveRecording {
                rec_id: item.rec_id,
            }))
            .ok();
        self.with_conversation(Some(SERVER_CONV_KEY), |app| {
            if let Some(delta) = app.history.delete_message(item.rec_id) {
                app.sync_range(&delta);
            }
        });
    }

    /// The file a chat row on screen carries, if it is a card.
    pub(super) fn file_blob_of_row(&self, row_id: i32) -> Option<[u8; 32]> {
        let index = (0..self.chat_model.row_count()).find(|&i| {
            self.chat_model
                .row_data(i)
                .is_some_and(|r| r.row_id == row_id)
        })?;
        self.history.file_at(index).map(|f| f.blob)
    }

    /// Whether `blob` is one of our recordings or one of their
    /// transcripts' files (its card saves through a streamed download).
    pub(super) fn is_recording(&self, blob: &[u8; 32]) -> bool {
        self.session.live.items.contains_key(blob)
            || self.session.live.transcript_files.contains_key(blob)
    }

    // ── Streamed saves ──────────────────────────────────────────────

    /// A recording card's Save: written to a partial file as it comes,
    /// then moved into Downloads.
    pub(super) fn save_recording(
        &mut self,
        blob: [u8; 32],
        conv: Option<client::UserId>,
        msg_id: u64,
    ) {
        let Some((name, size)) = self
            .session
            .live
            .items
            .get(&blob)
            .map(|i| (i.file_name.clone(), i.size))
            .or_else(|| {
                self.session
                    .live
                    .transcript_files
                    .get(&blob)
                    .map(|(_, name, size)| (name.clone(), *size))
            })
        else {
            return;
        };
        if self.session.live.downloads.contains_key(&blob) {
            return;
        }
        let path = client::config::partial_downloads_dir().join(format!("{}.part", hex(&blob)));
        self.session
            .live
            .downloads
            .insert(blob, (name.clone(), msg_id));
        self.session
            .transfers
            .pending_downloads
            .insert(blob, PendingDownload { name, conv, msg_id });
        self.set_transfer(conv, msg_id, Some((2, 0)));
        self.network
            .tx
            .send(NetworkControl::DownloadBlob {
                blob_id: blob,
                size,
                path,
            })
            .ok();
    }

    pub(super) fn download_progress(&mut self, blob: [u8; 32], pct: u8) {
        if let Some(p) = self.session.transfers.pending_downloads.get(&blob) {
            let (conv, msg_id) = (p.conv, p.msg_id);
            self.set_transfer(conv, msg_id, Some((2, i32::from(pct))));
        }
    }

    pub(super) fn download_done(&mut self, blob: [u8; 32], path: std::path::PathBuf) {
        self.session.live.downloads.remove(&blob);
        let Some(PendingDownload { name, conv, msg_id }) =
            self.session.transfers.pending_downloads.remove(&blob)
        else {
            std::fs::remove_file(&path).ok();
            return;
        };
        self.set_transfer(conv, msg_id, Some((2, 100)));
        let shown_name = name.clone();
        let spawned = std::thread::Builder::new()
            .name("save-download".into())
            .spawn(move || {
                let result = media::move_into_downloads(&name, &path);
                let _ = slint::invoke_from_event_loop(move || {
                    with_current(|app| app.download_saved(blob, &name, conv, msg_id, result));
                });
            });
        if let Err(e) = spawned {
            log::warn!("saving {shown_name}: no thread: {e}");
            self.show_error(&t!("file-save-error", "name" => shown_name.as_str()));
        }
    }

    pub(super) fn download_failed(&mut self, blob: [u8; 32]) {
        self.session.live.downloads.remove(&blob);
        if let Some(PendingDownload { name, conv, msg_id }) =
            self.session.transfers.pending_downloads.remove(&blob)
        {
            self.set_transfer(conv, msg_id, None);
            self.show_toast(
                ToastKind::Error,
                &t!("download-failed", "name" => name.as_str()),
            );
        }
        let path = client::config::partial_downloads_dir().join(format!("{}.part", hex(&blob)));
        std::fs::remove_file(path).ok();
    }
}

/// Which of its sentences `activity-recording-ended` is.
fn stop_reason(reason: RecordingStopReason) -> &'static str {
    match reason {
        RecordingStopReason::Stopped => "stopped",
        RecordingStopReason::Empty => "empty",
        RecordingStopReason::TimeLimit => "time-limit",
        RecordingStopReason::StorageFull => "storage",
        RecordingStopReason::ChannelGone => "channel-gone",
        RecordingStopReason::ServerRestart => "restart",
        RecordingStopReason::Interrupted => "interrupted",
    }
}

fn deny_reason_key(reason: RecordingDenyReason) -> &'static str {
    match reason {
        RecordingDenyReason::NoPermission => "recording-denied-permission",
        RecordingDenyReason::NotInChannel => "recording-join-first",
        RecordingDenyReason::AlreadyRecording => "recording-denied-already",
        RecordingDenyReason::NotRecording => "recording-denied-not-recording",
        RecordingDenyReason::Unavailable => "recording-denied-unavailable",
        RecordingDenyReason::Busy => "recording-denied-busy",
        RecordingDenyReason::StorageFull => "recording-denied-storage",
        RecordingDenyReason::OldClients => "recording-denied-old-clients",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording(rec_id: u64) -> RecordingItem {
        RecordingItem {
            rec_id,
            channel: "Lounge".into(),
            started_at: 1_790_000_000_000,
            duration_ms: 60_000,
            started_by: "Ana".into(),
            reason: RecordingStopReason::Stopped,
            blob_id: [rec_id as u8; 32],
            file_name: format!("{rec_id}.wav"),
            size: 1024,
            sample_rate: 48_000,
            seen: true,
        }
    }

    fn transcript(blob: u8) -> TranscriptFile {
        TranscriptFile {
            blob_id: [blob; 32],
            file_name: "t.txt".into(),
            mime: "text/plain".into(),
            size: 10,
        }
    }

    #[test]
    fn an_older_page_starts_below_the_oldest_recording_shown() {
        let (old, new) = (recording(7), recording(9));
        let rows = page_rows(&[(&old, vec![transcript(1)]), (&new, Vec::new())]);
        // A transcript's id is not a recording's, whatever its value.
        assert_eq!(oldest_recording(&rows), Some(7));
        assert_eq!(oldest_recording(&[]), None);
    }

    #[test]
    fn a_page_reads_oldest_first_with_each_transcript_under_its_recording() {
        let (old, new) = (recording(7), recording(9));
        let rows = page_rows(&[
            (&old, vec![transcript(1), transcript(2)]),
            (&new, Vec::new()),
        ]);
        let ids: Vec<u64> = rows.iter().filter_map(ChatItem::message_id).collect();
        assert_eq!(
            ids,
            [7, transcript_card_id(7, 0), transcript_card_id(7, 1), 9]
        );
        // One divider: both are of the same day.
        let days = rows
            .iter()
            .filter(|r| matches!(r, ChatItem::DayMarker { .. }))
            .count();
        assert_eq!(days, 1);
    }

    #[test]
    fn a_day_starts_over_the_line_of_its_first_recording() {
        let old = recording(7);
        let new = RecordingItem {
            started_at: old.started_at + 86_400_000,
            ..recording(9)
        };
        let rows = page_rows(&[(&old, Vec::new()), (&new, Vec::new())]);
        let kinds: String = rows
            .iter()
            .map(|r| match r {
                ChatItem::DayMarker { .. } => 'd',
                ChatItem::System { .. } => 'l',
                ChatItem::File { .. } => 'f',
                _ => '?',
            })
            .collect();
        // The line says what the card under it is: nothing between them.
        assert_eq!(kinds, "dlfdlf");
    }

    #[test]
    fn a_page_of_recordings_fits_the_room_asked_for_it() {
        // The server's page is 50 recordings (`LIST_PAGE`), each with up
        // to three transcript files.
        let items: Vec<RecordingItem> = (1..=50)
            .map(|id| RecordingItem {
                started_at: 1_790_000_000_000 + id * 86_400_000,
                ..recording(id)
            })
            .collect();
        let page: Vec<_> = items
            .iter()
            .map(|i| (i, vec![transcript(1), transcript(2), transcript(3)]))
            .collect();
        assert!(page_rows(&page).len() <= 2 * usize::from(PAGE_ROOM));
    }
}
