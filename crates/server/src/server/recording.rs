//! Voice channel recording on the tick (1.5): start, stop, who was
//! recorded, and delivery by Server.
//!
//! The tick decides and announces; the recorder thread
//! ([`crate::recorder`]) does the decoding and the disk. A recording is
//! kept by its channel's *name*, the one thing a renumbering list change
//! keeps. Its participants are the people in the channel when it starts,
//! and nobody else (2.0): only their voices reach the recorder, only
//! they see that it runs, and only they get the file. Each has an
//! access row at once (so a crash loses nobody); when the file is ready each participant online is sent `RecordingReady`, and
//! the others find it in their list on their next visit. The file's
//! bytes are served to its participants alone
//! ([`ChatServer::may_fetch`]).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use log::{info, warn};
use protocol::recording::{
    RecordingDenyReason, RecordingItem, RecordingStopReason, TranscriptFile,
};
use protocol::{permissions, BlobId, ClientId, ServerMessage, UserId};

use super::{ChatServer, Waiting};
use crate::persistence::{Command, Query, RecordingEnd, RecordingFile, RecordingRow};
use crate::policy::BlobMeta;
use crate::recorder::RecEvent;

/// How long a recordings list may take to read.
const LIST_DEADLINE: Duration = Duration::from_secs(2);
/// Recordings in one page of the list.
const LIST_PAGE: u16 = 50;

/// A recording running in a channel.
#[derive(Debug, Clone)]
pub(super) struct ActiveRecording {
    pub rec_id: u64,
    /// The channel's name now: the key across renumbering. A rename
    /// moves it (`apply_channel_list`).
    pub channel: String,
    /// The channel's name when it started: what its row in the store
    /// says, and so its file and its card.
    pub started_as: String,
    pub started: Instant,
    pub started_wall: u64,
    pub by: UserId,
    pub by_name: String,
    /// Who was in the channel when it started. Users, not sessions:
    /// someone who leaves and comes back is still one of them.
    pub participants: HashSet<UserId>,
    /// Their sessions, by name: whose voice the recorder is given, and
    /// who the transcript names.
    pub voices: HashMap<ClientId, (String, UserId)>,
    /// What it is being transcribed with (`recording.transcribe`), as
    /// set when it started; `None`: no transcript.
    pub speech: Option<crate::config::Speech>,
}

/// A recording that ended and waits for its file.
#[derive(Debug, Clone)]
pub(super) struct FinishingRecording {
    pub channel: String,
    pub started_wall: u64,
    pub by_name: String,
    pub duration_ms: u64,
    pub reason: RecordingStopReason,
    pub stopped_by: Option<UserId>,
    pub participants: HashSet<UserId>,
}

impl ChatServer {
    /// The wire id of the channel named `name`, if it is still listed.
    fn channel_id_named(&self, name: &str) -> Option<u16> {
        self.channel_list
            .iter()
            .position(|c| c.name.trim() == name)
            .and_then(|i| u16::try_from(i).ok())
    }

    /// Borrowed: `recording_in` runs per recorded voice packet, and
    /// made a `String` each time.
    fn channel_name_of(&self, channel_id: u16) -> Option<&str> {
        self.channel_list
            .get(usize::from(channel_id))
            .map(|c| c.name.trim())
    }

    /// The recording running in `channel_id`, if any.
    pub(super) fn recording_in(&self, channel_id: u16) -> Option<&ActiveRecording> {
        let name = self.channel_name_of(channel_id)?;
        self.recordings.values().find(|r| r.channel == name)
    }

    /// The wire ids of the channels recording now: the relay's tap.
    pub(super) fn refresh_recording_tap(&mut self) {
        self.tapped.clear();
        let ids: Vec<u16> = self
            .recordings
            .values()
            .filter_map(|r| self.channel_id_named(&r.channel))
            .collect();
        self.tapped.extend(ids);
    }

    fn deny_recording(&mut self, client: ClientId, channel_id: u16, reason: RecordingDenyReason) {
        info!(
            "{} ({client:#x}): recording in channel {channel_id} refused: {}",
            self.username_of(client),
            reason.describe()
        );
        self.send_msg(
            client,
            &ServerMessage::RecordingDenied { channel_id, reason },
        );
    }

    /// The bytes recordings hold on disk now.
    fn recording_bytes(&self) -> u64 {
        self.recording_access
            .keys()
            .filter_map(|b| self.policy.blobs.get(b))
            .map(|b| u64::from(b.size))
            .sum()
    }

    /// Why `client` may not start recording `channel_id`, if it may not.
    fn start_refusal(&self, client: ClientId, channel_id: u16) -> Option<RecordingDenyReason> {
        let cfg = self.config.recording;
        if !cfg.enabled || !self.persist.is_persistent() || self.spool_dir.is_none() {
            return Some(RecordingDenyReason::Unavailable);
        }
        if !self.has_permission(client, permissions::RECORD) {
            return Some(RecordingDenyReason::NoPermission);
        }
        if self.channel_of.get(&client) != Some(&channel_id)
            || channel_id == self.default_channel
            || self.afk_channel() == Some(channel_id)
        {
            return Some(RecordingDenyReason::NotInChannel);
        }
        if self.recording_in(channel_id).is_some() {
            return Some(RecordingDenyReason::AlreadyRecording);
        }
        if self.recordings.len() >= usize::try_from(cfg.max_concurrent).unwrap_or(usize::MAX) {
            return Some(RecordingDenyReason::Busy);
        }
        if self.recording_bytes() >= u64::from(cfg.total_cap_gb) << 30 {
            return Some(RecordingDenyReason::StorageFull);
        }
        None
    }

    /// `StartRecording`.
    pub(super) fn handle_start_recording(&mut self, client: ClientId, by: UserId, channel_id: u16) {
        if let Some(reason) = self.start_refusal(client, channel_id) {
            self.deny_recording(client, channel_id, reason);
            return;
        }
        let cfg = self.config.recording;
        let members: Vec<ClientId> = self
            .room_members
            .get(&channel_id)
            .cloned()
            .unwrap_or_default();
        let Some(channel) = self.channel_name_of(channel_id).map(str::to_string) else {
            return;
        };
        let Some(spool) = self.spool_dir.clone() else {
            return;
        };
        let rec_id = self.next_rec_id;
        self.next_rec_id += 1;
        let by_name = self.username_of(client);
        let started_wall = self.wall_now();
        let participants: HashSet<UserId> =
            members.iter().filter_map(|m| self.user_of(*m)).collect();
        let voices: HashMap<ClientId, (String, UserId)> = members
            .iter()
            .filter_map(|m| self.sessions.get(m).map(|s| (*m, (s.name.clone(), s.user))))
            .collect();
        let speech = cfg.speech();
        self.persist.begin_group();
        self.persist.send(Command::InsertRecording(RecordingRow {
            rec_id,
            channel: channel.clone(),
            started_at: started_wall,
            started_by: Some(by),
            starter: by_name.clone(),
            sample_rate: cfg.sample_rate_hz,
        }));
        self.persist.send(Command::GrantRecording {
            rec_id,
            users: participants.iter().copied().collect(),
        });
        self.persist.end_group();
        self.recorder.open(
            rec_id,
            crate::recorder::spool_path(&spool, rec_id),
            cfg.sample_rate_hz,
            self.now,
            speech,
        );
        info!(
            "{by_name} ({client:#x}) started recording '{channel}' (#{rec_id}, {} Hz, {} people{})",
            cfg.sample_rate_hz,
            participants.len(),
            if speech.is_some() {
                ", transcribed"
            } else {
                ""
            }
        );
        self.recordings.insert(
            rec_id,
            ActiveRecording {
                rec_id,
                channel: channel.clone(),
                started_as: channel.clone(),
                started: self.now,
                started_wall,
                by,
                by_name: by_name.clone(),
                participants,
                voices,
                speech,
            },
        );
        self.refresh_recording_tap();
        self.audit(
            Some(by),
            "recording.start",
            Some(channel),
            Some(format!("#{rec_id}")),
        );
        let msg = ServerMessage::RecordingStarted {
            channel_id,
            rec_id,
            elapsed_ms: 0,
            by,
            by_name,
        };
        // Everyone in the channel, since that is who is recorded, and
        // their other sessions.
        let recorded = self
            .recordings
            .get(&rec_id)
            .map(|r| self.sessions_among(&r.participants))
            .unwrap_or_default();
        self.send_to(&recorded, &msg);
    }

    /// The sessions online of `people`.
    fn sessions_among(&self, people: &HashSet<UserId>) -> Vec<ClientId> {
        self.roster
            .iter()
            .filter(|c| self.user_of(**c).is_some_and(|u| people.contains(&u)))
            .copied()
            .collect()
    }

    /// `StopRecording`: any holder of `record`, from anywhere, whether
    /// or not they are being recorded.
    pub(super) fn handle_stop_recording(&mut self, client: ClientId, by: UserId, channel_id: u16) {
        if !self.has_permission(client, permissions::RECORD) {
            self.deny_recording(client, channel_id, RecordingDenyReason::NoPermission);
            return;
        }
        let Some(rec_id) = self.recording_in(channel_id).map(|r| r.rec_id) else {
            self.deny_recording(client, channel_id, RecordingDenyReason::NotRecording);
            return;
        };
        let name = self.username_of(client);
        let outside = self
            .recordings
            .get(&rec_id)
            .is_some_and(|r| !r.participants.contains(&by));
        self.end_recording(
            rec_id,
            RecordingStopReason::Stopped,
            Some((by, name.clone())),
        );
        // Whoever stopped a recording they are not in is told as well:
        // otherwise nothing would answer them.
        if outside && let Some(done) = self.finishing.get(&rec_id) {
            let msg = ServerMessage::RecordingStopped {
                channel_id,
                rec_id,
                duration_ms: done.duration_ms,
                reason: done.reason,
                by_name: Some(name),
            };
            self.send_msg(client, &msg);
        }
    }

    /// End a running recording: the tap goes, its people are told, and the
    /// recorder finishes the file (or, at shutdown, parks it).
    pub(super) fn end_recording(
        &mut self,
        rec_id: u64,
        reason: RecordingStopReason,
        by: Option<(UserId, String)>,
    ) {
        let Some(rec) = self.recordings.remove(&rec_id) else {
            return;
        };
        self.refresh_recording_tap();
        let duration_ms =
            u64::try_from(self.now.duration_since(rec.started).as_millis()).unwrap_or(u64::MAX);
        let parking = reason == RecordingStopReason::ServerRestart;
        let transcript = (rec.speech.is_some() && !parking)
            .then(|| self.transcript_order(&rec, duration_ms))
            .flatten();
        self.recorder.close(
            rec_id,
            self.now,
            if parking {
                None
            } else {
                self.blobs_dir.clone()
            },
            transcript,
        );
        info!(
            "recording #{rec_id} of '{}' ended after {} ({}{})",
            rec.channel,
            protocol::recording::clock_label(duration_ms),
            reason.describe(),
            by.as_ref()
                .map_or(String::new(), |(_, n)| format!(", by {n}"))
        );
        self.audit(
            by.as_ref().map(|(u, _)| *u),
            "recording.stop",
            Some(rec.channel.clone()),
            Some(format!(
                "#{rec_id}, {}, {}",
                protocol::recording::clock_label(duration_ms),
                reason.describe()
            )),
        );
        if parking {
            // The next start finishes the file from its spool, under
            // this reason (`repair_recordings`).
            self.persist
                .send(Command::FinishRecording(Box::new(RecordingEnd {
                    rec_id,
                    duration_ms,
                    stopped_by: by.as_ref().map(|(u, _)| *u),
                    reason,
                    file: None,
                })));
        }
        if let Some(channel_id) = self.channel_id_named(&rec.channel) {
            let msg = ServerMessage::RecordingStopped {
                channel_id,
                rec_id,
                duration_ms,
                reason,
                by_name: by.as_ref().map(|(_, n)| n.clone()),
            };
            let recorded = self.sessions_among(&rec.participants);
            self.send_to(&recorded, &msg);
        }
        self.finishing.insert(
            rec_id,
            FinishingRecording {
                channel: rec.started_as,
                started_wall: rec.started_wall,
                by_name: rec.by_name,
                duration_ms,
                reason,
                stopped_by: by.map(|(u, _)| u),
                participants: rec.participants,
            },
        );
    }

    /// A session was placed in `channel_id`. If a recording runs there
    /// and they were in it when it started, their voice is recorded
    /// again; anyone else's is not.
    pub(super) fn note_recording_participant(&mut self, client: ClientId, channel_id: u16) {
        let Some(user) = self.user_of(client) else {
            return;
        };
        let Some(name) = self.channel_name_of(channel_id).map(str::to_string) else {
            return;
        };
        let speaker = self.username_of(client);
        let Some(rec) = self.recordings.values_mut().find(|r| r.channel == name) else {
            return;
        };
        if rec.participants.contains(&user) {
            rec.voices.entry(client).or_insert((speaker, user));
        }
    }

    /// What the transcriber needs to write `rec`'s transcript: its
    /// speakers by name, the blob store, and the files' name (the
    /// recording's). `None` without a blob store.
    fn transcript_order(
        &self,
        rec: &ActiveRecording,
        duration_ms: u64,
    ) -> Option<crate::recorder::TranscriptOrder> {
        use crate::recorder::transcript::{About, Speaker};
        let spool = self.spool_dir.clone()?;
        let blobs = self.blobs_dir.clone()?;
        let file = protocol::recording::file_name(&rec.started_as, rec.started_wall, duration_ms);
        let stem = file.strip_suffix(".wav").unwrap_or(&file).to_string();
        let mut speakers: Vec<Speaker> = rec
            .voices
            .iter()
            .map(|(client, (name, user_id))| Speaker {
                client: *client,
                name: name.clone(),
                user_id: *user_id,
            })
            .collect();
        speakers.sort_by_key(|s| s.name.to_lowercase());
        Some(crate::recorder::TranscriptOrder {
            about: About {
                rec_id: rec.rec_id,
                server: self.config.server.name.clone(),
                channel: rec.started_as.clone(),
                started_at: rec.started_wall,
                duration_ms,
                model: transcript_model(rec.speech),
            },
            speakers,
            blobs,
            spool,
            stem,
        })
    }

    /// After membership or the list changed: a recording whose channel
    /// emptied or went away ends.
    pub(super) fn check_recordings(&mut self) {
        if self.recordings.is_empty() {
            return;
        }
        let ended: Vec<(u64, RecordingStopReason)> = self
            .recordings
            .values()
            .filter_map(|r| match self.channel_id_named(&r.channel) {
                None => Some((r.rec_id, RecordingStopReason::ChannelGone)),
                // None of the people it records is left, whoever else is.
                Some(id)
                    if !self.room_members.get(&id).is_some_and(|m| {
                        m.iter().any(|c| {
                            self.user_of(*c)
                                .is_some_and(|u| r.participants.contains(&u))
                        })
                    }) =>
                {
                    Some((r.rec_id, RecordingStopReason::Empty))
                }
                Some(_) => None,
            })
            .collect();
        for (rec_id, reason) in ended {
            self.end_recording(rec_id, reason, None);
        }
        self.refresh_recording_tap();
    }

    /// Once a second: the time limit.
    pub(super) fn sweep_recordings(&mut self) {
        let limit = Duration::from_secs(u64::from(self.config.recording.max_minutes) * 60);
        let over: Vec<u64> = self
            .recordings
            .values()
            .filter(|r| self.now.duration_since(r.started) >= limit)
            .map(|r| r.rec_id)
            .collect();
        for rec_id in over {
            self.end_recording(rec_id, RecordingStopReason::TimeLimit, None);
        }
    }

    /// Every tick: the relay's copies to the recorder, and the
    /// recorder's news.
    pub(super) fn pump_recordings(&mut self) {
        let tapped = std::mem::take(&mut self.voice.tapped);
        for (channel_id, sender, bytes) in tapped {
            // Only the voices of whoever was there when it started.
            let rec_id = self
                .recording_in(channel_id)
                .filter(|r| r.voices.contains_key(&sender))
                .map(|r| r.rec_id);
            if let Some(rec_id) = rec_id {
                self.recorder.packet(rec_id, sender, self.now, bytes);
            }
        }
        if !self.recorder.running() {
            return;
        }
        for event in self.recorder.poll() {
            self.recorder_event(event);
        }
    }

    pub(super) fn recorder_event(&mut self, event: RecEvent) {
        match event {
            RecEvent::Finished {
                rec_id,
                blob_id,
                size,
                duration_ms,
            } => self.deliver_recording(rec_id, blob_id, size, duration_ms),
            RecEvent::WriteFailed { rec_id, error } => {
                warn!("recording #{rec_id}: writing failed ({error}); it ends here");
                self.end_recording(rec_id, RecordingStopReason::StorageFull, None);
            }
            RecEvent::Failed { rec_id, error } => {
                warn!("recording #{rec_id} failed: {error}");
                self.audit(
                    None,
                    "recording.fail",
                    None,
                    Some(format!("#{rec_id}: {error}")),
                );
                if self.recordings.contains_key(&rec_id) {
                    self.end_recording(rec_id, RecordingStopReason::StorageFull, None);
                }
                if let Some(f) = self.finishing.remove(&rec_id) {
                    self.persist
                        .send(Command::FinishRecording(Box::new(RecordingEnd {
                            rec_id,
                            duration_ms: f.duration_ms,
                            stopped_by: f.stopped_by,
                            reason: f.reason,
                            file: None,
                        })));
                }
            }
            RecEvent::Parked { .. } => {}
            RecEvent::Transcript { rec_id, files } => {
                // After its WAV, so a card is there for it to join.
                if self.finishing.contains_key(&rec_id) {
                    self.early_transcripts.insert(rec_id, files);
                } else {
                    self.deliver_transcript(rec_id, files);
                }
            }
        }
    }

    /// A recording's transcript is in the blob store (1.7.0): recorded,
    /// fetchable by the recording's people alone, and sent to those
    /// online. A recording whose WAV never came (it failed) keeps its
    /// transcript's rows, listed to nobody.
    fn deliver_transcript(&mut self, rec_id: u64, files: Vec<TranscriptFile>) {
        let people: HashSet<UserId> = self
            .recording_blob_of
            .get(&rec_id)
            .and_then(|b| self.recording_access.get(b))
            .cloned()
            .unwrap_or_default();
        let created_at = self.wall_now();
        self.persist.send(Command::AddRecordingFiles {
            rec_id,
            files: files.clone(),
            created_at,
        });
        for file in &files {
            let meta = self
                .policy
                .blobs
                .entry(file.blob_id)
                .or_insert_with(|| BlobMeta {
                    mime: file.mime.clone(),
                    size: u32::try_from(file.size).unwrap_or(u32::MAX),
                    name: file.file_name.clone(),
                    created_by: None,
                    created_at,
                    refs: 0,
                });
            meta.refs = meta.refs.saturating_add(1);
            self.recording_access
                .entry(file.blob_id)
                .or_default()
                .extend(people.iter().copied());
        }
        info!(
            "recording #{rec_id}: transcript ready ({} files); sent to {} people",
            files.len(),
            people.len()
        );
        self.recording_files.insert(rec_id, files.clone());
        let msg = ServerMessage::RecordingTranscript { rec_id, files };
        let sessions: Vec<ClientId> = people.iter().flat_map(|u| self.sessions_of(u)).collect();
        self.send_to(&sessions, &msg);
    }

    /// The file is in the blob store: its row closes, its people may
    /// fetch it, and those online hear from Server.
    fn deliver_recording(&mut self, rec_id: u64, blob_id: BlobId, size: u64, duration_ms: u64) {
        let Some(f) = self.finishing.remove(&rec_id) else {
            return;
        };
        let file_name = protocol::recording::file_name(&f.channel, f.started_wall, duration_ms);
        self.persist
            .send(Command::FinishRecording(Box::new(RecordingEnd {
                rec_id,
                duration_ms,
                stopped_by: f.stopped_by,
                reason: f.reason,
                file: Some(RecordingFile {
                    blob_id,
                    size,
                    name: file_name.clone(),
                    created_at: self.wall_now(),
                }),
            })));
        let meta = self
            .policy
            .blobs
            .entry(blob_id)
            .or_insert_with(|| BlobMeta {
                mime: "audio/wav".to_string(),
                size: u32::try_from(size).unwrap_or(u32::MAX),
                name: file_name.clone(),
                created_by: None,
                created_at: self.clock.wall_ms(self.now),
                refs: 0,
            });
        meta.refs = meta.refs.saturating_add(1);
        self.recording_access
            .entry(blob_id)
            .or_default()
            .extend(f.participants.iter().copied());
        self.recording_blob_of.insert(rec_id, blob_id);
        info!(
            "recording #{rec_id} of '{}' is ready ({}); sent to {} people",
            f.channel,
            crate::server::files::human_size(size),
            f.participants.len()
        );
        let item = RecordingItem {
            rec_id,
            channel: f.channel,
            started_at: f.started_wall,
            duration_ms,
            started_by: f.by_name,
            reason: f.reason,
            blob_id,
            file_name,
            size,
            sample_rate: self.config.recording.sample_rate_hz,
            seen: false,
        };
        let msg = ServerMessage::RecordingReady { item };
        let sessions: Vec<ClientId> = f
            .participants
            .iter()
            .flat_map(|u| self.sessions_of(u))
            .collect();
        self.send_to(&sessions, &msg);
        if let Some(files) = self.early_transcripts.remove(&rec_id) {
            self.deliver_transcript(rec_id, files);
        }
    }

    /// Whether `client` may have `blob_id`'s bytes: anything but a
    /// recording; a recording only for its participants.
    pub(super) fn may_fetch(&self, client: ClientId, blob_id: &BlobId) -> bool {
        let Some(allowed) = self.recording_access.get(blob_id) else {
            return true;
        };
        self.user_of(client).is_some_and(|u| allowed.contains(&u))
    }

    // ── The list in the "Server" conversation ───────────────────────

    /// After `Session`, and on `FetchRecordings`: a page of this user's
    /// recordings.
    pub(super) fn handle_fetch_recordings(
        &mut self,
        client: ClientId,
        user: UserId,
        before: Option<u64>,
    ) {
        if !self.persist.is_persistent() {
            return;
        }
        let ask = self.persist.ask(
            Query::Recordings {
                user,
                before,
                limit: LIST_PAGE,
            },
            self.now + LIST_DEADLINE,
        );
        self.waiting.insert(ask, Waiting::Recordings(client));
    }

    /// The store answered a list.
    pub(super) fn resolve_recordings(
        &mut self,
        client: ClientId,
        mut items: Vec<RecordingItem>,
        more: bool,
    ) {
        let kept = items.len();
        protocol::keep_prefix_that_fits(&mut items, protocol::LIST_ITEMS_BUDGET);
        let more = more || items.len() < kept;
        let transcripts: Vec<ServerMessage> = items
            .iter()
            .filter_map(|i| {
                self.recording_files.get(&i.rec_id).map(|files| {
                    ServerMessage::RecordingTranscript {
                        rec_id: i.rec_id,
                        files: files.clone(),
                    }
                })
            })
            .collect();
        // Each listed recording's transcript first (1.7.0): the app
        // keeps it until the recording's card comes, and shows it right
        // under it.
        for msg in &transcripts {
            self.send_msg(client, msg);
        }
        self.send_msg(client, &ServerMessage::Recordings { items, more });
    }

    /// `RemoveRecording`: off this user's list, and out of their reach.
    pub(super) fn handle_remove_recording(&mut self, user: UserId, rec_id: u64) {
        let blobs = self
            .recording_blob_of
            .get(&rec_id)
            .into_iter()
            .copied()
            .chain(
                self.recording_files
                    .get(&rec_id)
                    .into_iter()
                    .flatten()
                    .map(|f| f.blob_id),
            )
            .collect::<Vec<_>>();
        for blob in &blobs {
            if let Some(set) = self.recording_access.get_mut(blob) {
                set.remove(&user);
            }
        }
        self.persist
            .send(Command::RemoveRecordingAccess { rec_id, user });
        // Nobody left who may fetch it: the store deletes it and its
        // files, and it is forgotten here on the same rule.
        let unreachable = !blobs.is_empty()
            && blobs
                .iter()
                .all(|b| self.recording_access.get(b).is_none_or(HashSet::is_empty));
        if unreachable {
            for blob in &blobs {
                self.recording_access.remove(blob);
                // The store took the recording's reference off; the
                // count here follows without writing it back.
                match self.policy.blobs.get_mut(blob) {
                    Some(meta) if meta.refs > 1 => meta.refs -= 1,
                    Some(_) => {
                        self.forget_blob(blob);
                    }
                    None => {}
                }
            }
            self.recording_blob_of.remove(&rec_id);
            self.recording_files.remove(&rec_id);
        }
    }

    /// `MarkRecordingsSeen`.
    pub(super) fn handle_recordings_seen(&mut self, user: UserId, up_to: u64) {
        self.persist.send(Command::RecordingsSeen { user, up_to });
    }

    /// After `Init` and a new channel list: the recordings `client` is
    /// in, for the REC labels.
    pub(super) fn send_recordings_running(&mut self, client: ClientId) {
        let Some(user) = self.user_of(client) else {
            return;
        };
        let running: Vec<ServerMessage> = self
            .recordings
            .values()
            .filter(|r| r.participants.contains(&user))
            .filter_map(|r| {
                Some(ServerMessage::RecordingStarted {
                    channel_id: self.channel_id_named(&r.channel)?,
                    rec_id: r.rec_id,
                    elapsed_ms: u64::try_from(self.now.duration_since(r.started).as_millis())
                        .unwrap_or(u64::MAX),
                    by: r.by,
                    by_name: r.by_name.clone(),
                })
            })
            .collect();
        for msg in &running {
            self.send_msg(client, msg);
        }
    }

    /// The server is stopping: every recording ends, parked for the
    /// next start to finish.
    pub(super) fn park_recordings(&mut self) {
        let ids: Vec<u64> = self.recordings.keys().copied().collect();
        for rec_id in ids {
            self.end_recording(rec_id, RecordingStopReason::ServerRestart, None);
        }
    }
}

/// What made a transcript, for its JSON.
fn transcript_model(speech: Option<crate::config::Speech>) -> String {
    #[cfg(feature = "transcribe")]
    {
        speech.map_or_else(|| "none".to_string(), crate::config::Speech::label)
    }
    #[cfg(not(feature = "transcribe"))]
    {
        let _ = speech;
        "none".to_string()
    }
}
