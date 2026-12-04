//! Profiles (spec §7.1) and the blobs that carry avatars (spec §7).
//!
//! A profile is how a name looks — color, style, picture — and lives
//! on the user row, so it follows the key. The server is the gate:
//! the contrast check, the gold band and the size cap run here, so a
//! gold name is trustworthy and nobody is unreadable.
//!
//! Blobs are the spec's §7 messages narrowed to what 1.1.2's first
//! half needs: avatar-sized images (`avatars.max_kb`), deduplicated by
//! hash, stored on disk next to the database when persistence is on
//! and in memory for the run when it is off. Files as cards ride the
//! same messages later.

use std::sync::Arc;
use std::time::Duration;

use log::{debug, info, warn};
use protocol::{
    features, permissions, AuthorInfo, BlobId, ClientId, Profile, ProfileDenyReason,
    RenameDenyReason, RestrictionKind, ServerMessage, UploadRejectReason, UserId,
};

use super::{fold_upload, ChatServer, Folded, Waiting};
use crate::persistence::{Answer, BlobRecord, Command, Outcome, Query};
use crate::policy::{BlobMeta, Restriction};

/// One profile change (and one rename) per this long, per user.
pub(super) const PROFILE_RATE: Duration = Duration::from_secs(30);
/// How long a blob read from disk may take before the fetcher is told
/// the blob is missing.
const BLOB_DEADLINE: Duration = Duration::from_secs(10);
/// Bytes of disk-backed blobs kept in memory for fetches: avatars and
/// small pictures, a few hundred at the default 256 KB cap each.
const BLOB_CACHE_BYTES: usize = 32 * 1024 * 1024;
/// The chat background every name color is checked against (spec
/// §7.1): `#1a1d21`.
const CHAT_BG: [u8; 3] = [0x1a, 0x1d, 0x21];
/// Minimum contrast of a name color against the background.
const MIN_CONTRAST: f64 = 3.0;

/// An upload the client announced and may now send chunks for.
pub(super) struct AnnouncedUpload {
    pub upload_id: u32,
    pub sha256: BlobId,
    pub size: u32,
    pub name: String,
    pub mime: String,
    /// A file (spec §7) rather than an avatar-sized image: the file
    /// cap applies, any type goes, the bytes stay on disk only.
    pub is_file: bool,
}

/// A display name for an upload: no control characters, never a path
/// (the last component only), length-capped, never empty.
pub(super) fn sanitize_file_name(name: &str) -> String {
    let last = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    let trimmed = last.trim();
    if trimmed.is_empty() {
        return "file".to_string();
    }
    protocol::truncate_on_char_boundary(trimmed, 120)
}

impl ChatServer {
    // ── Roster ──────────────────────────────────────────────────────

    /// The profile line for a session, for sessions that render it.
    pub(super) fn user_profile(&self, client: ClientId, user: &UserId) -> ServerMessage {
        ServerMessage::UserProfile {
            client_id: client,
            profile: self
                .policy
                .users
                .get(user)
                .map(|u| u.profile.clone())
                .unwrap_or_default(),
        }
    }

    // ── Authors (1.2) ───────────────────────────────────────────────

    /// What `Authors` says of an account: its name of record and its
    /// look. `None` for an account the server no longer has.
    fn author_info(&self, user: &UserId, client_id: Option<ClientId>) -> Option<AuthorInfo> {
        let record = self.policy.users.get(user)?;
        Some(AuthorInfo {
            user_id: *user,
            client_id,
            name: client_id
                .and_then(|c| self.usernames.get(&c).cloned())
                .unwrap_or_else(|| record.name.clone()),
            profile: record.profile.clone(),
        })
    }

    /// A post (text, picture, file, DM) by `sender` is about to reach
    /// `targets`. When nobody was told who that session is — it is in
    /// the lobby, or gone by the time a stored DM is delivered — its
    /// name and look go first to the targets that read `Authors`;
    /// otherwise the post would arrive from "User…".
    pub(super) fn introduce_author(
        &mut self,
        sender: ClientId,
        author: &UserId,
        targets: &[ClientId],
    ) {
        let announced = self
            .channel_of
            .get(&sender)
            .is_some_and(|c| *c != self.default_channel);
        if announced {
            return;
        }
        let Some(info) = self.author_info(author, Some(sender)) else {
            return;
        };
        let msg = ServerMessage::Authors {
            authors: vec![info],
        };
        let recipients: Vec<ClientId> = targets
            .iter()
            .copied()
            .filter(|peer| *peer != sender)
            .collect();
        self.send_to(&recipients, &msg);
    }

    /// Before a history page or a conversation list: the name and look
    /// of every account in it but the reader's own, for a session that
    /// reads `Authors` — so a picture shows for someone who is not
    /// online, or never was while the reader was.
    pub(super) fn send_authors(
        &mut self,
        client: ClientId,
        users: impl IntoIterator<Item = UserId>,
    ) {
        if !self.has_feature(client, features::SAFETY) {
            return;
        }
        let me = self.user_of.get(&client).copied();
        let mut seen = std::collections::HashSet::new();
        let authors: Vec<AuthorInfo> = users
            .into_iter()
            .filter(|u| Some(*u) != me && seen.insert(*u))
            .filter_map(|u| self.author_info(&u, None))
            .collect();
        // The client merges each batch into what it knows.
        for authors in protocol::split_to_fit(authors, protocol::LIST_ITEMS_BUDGET) {
            self.send_msg(client, &ServerMessage::Authors { authors });
        }
    }

    // ── SetProfile ──────────────────────────────────────────────────

    /// Validate and apply a session's profile (spec §7.1), then tell
    /// everyone. Refusals carry the reason; nothing is applied on one.
    pub(super) fn handle_set_profile(&mut self, client: ClientId, profile: Profile) {
        let Some(user) = self.user_of.get(&client).copied() else {
            return;
        };
        let now = self.wall_now();
        // The same look again is not a change: a client re-sends its
        // profile after every `Session`, and a log-out-and-back-in
        // inside the rate window used to earn a "one change every 30
        // seconds" refusal for changing nothing. Nothing to apply,
        // nothing to broadcast, nothing to count.
        if self
            .policy
            .users
            .get(&user)
            .is_some_and(|record| record.profile == profile)
        {
            return;
        }
        if self
            .policy
            .restriction_on(&user, RestrictionKind::Profile, now)
            .is_some()
        {
            self.deny_profile(client, ProfileDenyReason::Locked);
            return;
        }
        if self
            .profile_changed_at
            .get(&user)
            .is_some_and(|t| self.now.duration_since(*t) < PROFILE_RATE)
        {
            self.deny_profile(client, ProfileDenyReason::RateLimited);
            return;
        }
        if let Some(color) = profile.name_color {
            if contrast_on_chat_bg(color) < MIN_CONTRAST {
                self.deny_profile(client, ProfileDenyReason::LowContrast);
                return;
            }
            if is_gold(color) && !self.has_permission(client, permissions::GOLD_NAME) {
                self.deny_profile(client, ProfileDenyReason::ReservedColor);
                return;
            }
        }
        if let Some(blob) = profile.avatar
            && !self.is_avatar_blob(&blob)
        {
            self.deny_profile(client, ProfileDenyReason::BadAvatar);
            return;
        }
        self.apply_profile(&user, profile, now);
        self.profile_changed_at.insert(user, self.now);
    }

    fn deny_profile(&mut self, client: ClientId, reason: ProfileDenyReason) {
        info!(
            "{} ({client:#x}) profile refused: {}",
            self.username_of(client),
            reason.describe()
        );
        self.send_msg(client, &ServerMessage::ProfileDenied { reason });
    }

    /// Store a profile on the user row, keep the avatar references
    /// straight, persist, broadcast.
    fn apply_profile(&mut self, user: &UserId, profile: Profile, now: crate::clock::WallMs) {
        let Some(record) = self.policy.users.get_mut(user) else {
            return;
        };
        let old_avatar = record.profile.avatar;
        record.profile = profile.clone();
        if old_avatar != profile.avatar {
            if let Some(old) = old_avatar {
                self.blob_ref(&old, -1);
            }
            if let Some(new) = profile.avatar {
                self.blob_ref(&new, 1);
            }
        }
        self.persist.send(Command::SetProfile {
            user_id: *user,
            profile: profile.clone(),
            ts: now,
        });
        // `broadcast_msg` keeps it to the sessions that read it.
        self.broadcast_msg(&ServerMessage::ProfileUpdated {
            user_id: *user,
            profile,
        });
    }

    /// An admin cleared a profile (spec §7.1); with `lock`, a
    /// `profile` restriction keeps it cleared until lifted.
    pub(super) fn reset_profile(
        &mut self,
        actor: UserId,
        target: &UserId,
        lock: bool,
        actor_name: &str,
    ) {
        let now = self.wall_now();
        self.apply_profile(target, Profile::default(), now);
        self.audit(
            Some(actor),
            "profile.reset",
            Some(super::hex(&target[..8])),
            Some(if lock { "locked" } else { "cleared" }.to_string()),
        );
        if lock {
            self.restrict(
                Restriction {
                    id: 0,
                    user_id: Some(*target),
                    key_hash: None,
                    ip: None,
                    kind: RestrictionKind::Profile,
                    until: None,
                    reason: "profile locked by an admin".to_string(),
                    by: Some(actor),
                    created_at: now,
                },
                actor_name,
            );
        }
    }

    // ── SetNickname ─────────────────────────────────────────────────

    /// A new name for a live session: the rules of `Hello` (sanitize,
    /// unique among the users online, a guest cannot take an offline
    /// member's name), one per 30 s, then everyone's roster renames.
    pub(super) fn handle_set_nickname(&mut self, client: ClientId, name: &str) {
        let Some(user) = self.user_of.get(&client).copied() else {
            return;
        };
        let name = protocol::sanitize_username(name);
        if name.is_empty() {
            self.send_msg(
                client,
                &ServerMessage::RenameDenied {
                    reason: RenameDenyReason::Invalid,
                },
            );
            return;
        }
        if self
            .renamed_at
            .get(&client)
            .is_some_and(|t| self.now.duration_since(*t) < PROFILE_RATE)
        {
            self.send_msg(
                client,
                &ServerMessage::RenameDenied {
                    reason: RenameDenyReason::RateLimited,
                },
            );
            return;
        }
        let own_sessions = self.sessions_of(&user);
        let taken_online = self
            .usernames
            .iter()
            .any(|(c, existing)| !own_sessions.contains(c) && existing.eq_ignore_ascii_case(&name));
        let guest_takes_member = self.policy.rank_of(&user) == permissions::RANK_GUEST
            && self.policy.name_held_by_member(&name, &user);
        if taken_online || guest_takes_member {
            self.send_msg(
                client,
                &ServerMessage::RenameDenied {
                    reason: RenameDenyReason::Taken,
                },
            );
            return;
        }
        let old = self.username_of(client);
        info!("[{old}] is now [{name}]");
        for c in &own_sessions {
            self.usernames.insert(*c, name.clone());
        }
        if let Some(record) = self.policy.users.get_mut(&user) {
            record.name.clone_from(&name);
            let record = record.clone();
            self.persist.send(Command::UpsertUser {
                user_id: user,
                user: record,
            });
        }
        self.renamed_at.insert(client, self.now);
        let msg = ServerMessage::UserRenamed {
            client_id: client,
            name,
        };
        let recipients = self.audience_about(client);
        self.send_to(&recipients, &msg);
    }

    // ── Blobs: upload ───────────────────────────────────────────────

    /// A client announced an upload. Known hashes are acknowledged
    /// without transfer; otherwise the size and type are checked and
    /// the chunks may follow. One in flight per client.
    pub(super) fn handle_upload_begin(
        &mut self,
        client: ClientId,
        upload_id: u32,
        name: String,
        mime: String,
        size: u32,
        sha256: BlobId,
    ) {
        // A known hash is acknowledged without transfer only to whoever
        // may already post it: its uploader, or someone who sent the
        // same bytes before. Anyone else sends them once — the proof
        // that they hold the file — and may then post it too. Answering
        // "already here" to everyone left a second poster refused by
        // `SendFile` on every retry (review P0-4).
        let user = self.user_of.get(&client).copied();
        if let Some(known) = self.policy.blobs.get(&sha256)
            && user.is_some_and(|u| {
                known.created_by == Some(u) || self.proven_uploads.contains(&(u, sha256))
            })
        {
            self.send_msg(
                client,
                &ServerMessage::UploadAccept {
                    upload_id,
                    needed: false,
                },
            );
            return;
        }
        // Avatar-sized images are everyone's (spec §7.1); anything else
        // is a file and goes through the file rules (spec §7).
        let avatar_sized = is_picture_mime(&mime)
            && size != 0
            && usize::try_from(size).is_ok_and(|s| s <= self.avatar_cap());
        if !avatar_sized {
            // Where files are not a thing — an older client, or a
            // memory-mode server — the avatar rules are the only rules,
            // and an oversized picture is simply too large.
            let files_here =
                self.has_feature(client, features::FILES) && self.persist.is_persistent();
            if !files_here {
                let reason = if is_picture_mime(&mime) {
                    UploadRejectReason::TooLarge
                } else {
                    UploadRejectReason::BadType
                };
                self.reject_upload(client, upload_id, reason);
                return;
            }
            if let Err(reason) = self.admit_file_upload(client, size) {
                self.reject_upload(client, upload_id, reason);
                return;
            }
        }
        self.blob_uploads.remove(&client);
        self.announced_uploads.insert(
            client,
            AnnouncedUpload {
                upload_id,
                sha256,
                size,
                name: sanitize_file_name(&name),
                mime,
                is_file: !avatar_sized,
            },
        );
        self.send_msg(
            client,
            &ServerMessage::UploadAccept {
                upload_id,
                needed: true,
            },
        );
    }

    /// One slice of an announced upload; on completion the bytes are
    /// hashed, sniffed and stored.
    pub(super) fn handle_upload_chunk(
        &mut self,
        client: ClientId,
        upload_id: u32,
        index: u32,
        count: u32,
        data: Vec<u8>,
    ) {
        let Some(announced) = self.announced_uploads.get(&client) else {
            self.reject_upload(client, upload_id, UploadRejectReason::NotAnnounced);
            return;
        };
        if announced.upload_id != upload_id {
            self.reject_upload(client, upload_id, UploadRejectReason::NotAnnounced);
            return;
        }
        // No more than was announced: the hash and size are checked
        // only at the end, and a 1 KB announcement must not be able to
        // park 50 MB here first.
        let cap = if announced.is_file {
            self.file_cap()
        } else {
            self.avatar_cap()
        }
        .min(announced.size as usize);
        let max_chunks = cap.div_ceil(protocol::IMAGE_CHUNK_BYTES) as u32;
        let Some(folded) = fold_upload(
            &mut self.blob_uploads,
            client,
            upload_id,
            index,
            count,
            data,
            max_chunks,
            cap,
            self.now,
        ) else {
            return;
        };
        let (bytes, digest) = match folded {
            Folded::Complete(bytes, digest) => (bytes, digest),
            Folded::Malformed => {
                self.announced_uploads.remove(&client);
                self.reject_upload(client, upload_id, UploadRejectReason::Refused);
                return;
            }
            Folded::Oversized(_) => {
                self.announced_uploads.remove(&client);
                self.reject_upload(client, upload_id, UploadRejectReason::TooLarge);
                return;
            }
        };
        let Some(announced) = self.announced_uploads.remove(&client) else {
            return;
        };
        if digest != announced.sha256 || bytes.len() != announced.size as usize {
            self.reject_upload(client, upload_id, UploadRejectReason::HashMismatch);
            return;
        }
        // An image is what it sniffs as; any other file keeps a sane
        // declared type or becomes an octet stream.
        let sniffed = match sniff_picture_mime(&bytes) {
            Some(image) => image.to_string(),
            None if announced.is_file => Self::sanitize_mime_impl(&announced.mime),
            None => {
                self.reject_upload(client, upload_id, UploadRejectReason::BadType);
                return;
            }
        };
        let created_by = self.user_of.get(&client).copied();
        if announced.is_file
            && let Some(user) = created_by
        {
            self.note_upload(user, announced.size);
        }
        if self.policy.blobs.contains_key(&digest) {
            // The bytes of a file someone else uploaded first: proof of
            // possession. The record (and its first uploader) stays.
            if let Some(user) = created_by {
                self.proven_uploads.insert((user, digest));
            }
        } else {
            info!(
                "[{}] uploaded a {} blob ({} KB)",
                self.username_of(client),
                sniffed,
                bytes.len() / 1024
            );
            self.store_blob(
                digest,
                BlobMeta {
                    mime: sniffed,
                    size: announced.size,
                    name: announced.name,
                    created_by,
                    created_at: self.wall_now(),
                    refs: 0,
                },
                bytes,
                announced.is_file,
            );
        }
        self.send_msg(
            client,
            &ServerMessage::UploadDone {
                upload_id,
                blob_id: digest,
            },
        );
    }

    fn reject_upload(&mut self, client: ClientId, upload_id: u32, reason: UploadRejectReason) {
        debug!(
            "upload {upload_id} from {} rejected: {}",
            self.username_of(client),
            reason.describe()
        );
        self.send_msg(client, &ServerMessage::UploadRejected { upload_id, reason });
    }

    /// Keep a blob: metadata in the policy, on disk with persistence,
    /// and in memory for avatars (the only copy without persistence,
    /// a cache with it). A file's bytes live on disk only — a 50 MB
    /// download is read back through `Query::Blob`, not held.
    fn store_blob(&mut self, blob_id: BlobId, meta: BlobMeta, bytes: Vec<u8>, is_file: bool) {
        let record = BlobRecord {
            blob_id,
            mime: meta.mime.clone(),
            size: meta.size,
            name: meta.name.clone(),
            created_by: meta.created_by,
            created_at: meta.created_at,
            bytes,
        };
        let cached = if is_file {
            None
        } else {
            Some(Arc::new(record.bytes.clone()))
        };
        self.persist.send(Command::StoreBlob(Box::new(record)));
        self.policy.blobs.insert(blob_id, meta);
        if let Some(bytes) = cached {
            self.cache_blob(blob_id, bytes);
        }
    }

    /// Keep a blob's bytes in memory. Without persistence this is the
    /// only copy and stays. With it this is a cache of the disk, held
    /// to [`BLOB_CACHE_BYTES`]: the least recently served go first. It
    /// used to keep every small file ever fetched (review P2-12).
    pub(super) fn cache_blob(&mut self, blob_id: BlobId, bytes: Arc<Vec<u8>>) {
        self.blob_bytes.insert(blob_id, bytes);
        self.touch_blob(&blob_id);
        if !self.persist.is_persistent() {
            return;
        }
        let mut total: usize = self.blob_bytes.values().map(|b| b.len()).sum();
        while total > BLOB_CACHE_BYTES {
            let Some(coldest) = self
                .blob_bytes
                .keys()
                .filter(|id| **id != blob_id)
                .min_by_key(|id| self.blob_used.get(*id).copied().unwrap_or(0))
                .copied()
            else {
                break;
            };
            if let Some(gone) = self.blob_bytes.remove(&coldest) {
                total -= gone.len();
            }
            self.blob_used.remove(&coldest);
        }
    }

    fn touch_blob(&mut self, blob_id: &BlobId) {
        self.blob_clock += 1;
        self.blob_used.insert(*blob_id, self.blob_clock);
    }

    /// Drop everything held about a blob: its metadata, its cached
    /// bytes, and who proved they hold it. Returns the metadata.
    pub(super) fn forget_blob(&mut self, blob_id: &BlobId) -> Option<crate::policy::BlobMeta> {
        self.blob_bytes.remove(blob_id);
        self.blob_used.remove(blob_id);
        self.proven_uploads.retain(|(_, blob)| blob != blob_id);
        self.policy.blobs.remove(blob_id)
    }

    /// A declared MIME type worth keeping: `type/subtype` in printable
    /// ASCII, short; anything else is an octet stream.
    fn sanitize_mime_impl(mime: &str) -> String {
        let m = mime.trim().to_ascii_lowercase();
        let ok = m.len() <= 80
            && m.split_once('/').is_some_and(|(t, st)| {
                !t.is_empty()
                    && !st.is_empty()
                    && m.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'+')
                    })
            });
        if ok {
            m
        } else {
            "application/octet-stream".to_string()
        }
    }

    /// Adjust how many profiles and messages point at a blob; an
    /// unreferenced blob leaves memory (and, without persistence,
    /// existence) — on disk it stays until the cap or the retention
    /// window evicts it.
    pub(super) fn blob_ref(&mut self, blob_id: &BlobId, delta: i32) {
        let Some(meta) = self.policy.blobs.get_mut(blob_id) else {
            return;
        };
        meta.refs = if delta < 0 {
            meta.refs.saturating_sub(delta.unsigned_abs())
        } else {
            meta.refs.saturating_add(delta.unsigned_abs())
        };
        let refs = meta.refs;
        self.persist.send(Command::BlobRefs {
            blob_id: *blob_id,
            refs,
        });
        if refs == 0 {
            if self.persist.is_persistent() {
                self.blob_bytes.remove(blob_id);
                self.blob_used.remove(blob_id);
            } else {
                self.forget_blob(blob_id);
            }
        }
    }

    /// The avatar size cap in bytes (`avatars.max_kb`).
    fn avatar_cap(&self) -> usize {
        usize::try_from(self.config.persistence.avatars.max_kb)
            .unwrap_or(256)
            .saturating_mul(1024)
    }

    /// A blob the server holds, of an image type, within the avatar cap.
    fn is_avatar_blob(&self, blob_id: &BlobId) -> bool {
        let cap = self.avatar_cap();
        self.policy.blobs.get(blob_id).is_some_and(|meta| {
            is_avatar_mime(&meta.mime) && usize::try_from(meta.size).is_ok_and(|s| s <= cap)
        })
    }

    // ── Blobs: fetch ────────────────────────────────────────────────

    /// A client wants a blob's bytes: from memory at once; from disk
    /// through the persistence thread; `BlobMissing` otherwise.
    pub(super) fn handle_fetch_blob(&mut self, client: ClientId, blob_id: BlobId) {
        // A recording's file is its participants' alone (1.5).
        if !self.may_fetch(client, &blob_id) {
            self.send_msg(client, &ServerMessage::BlobMissing { blob_id });
            return;
        }
        if let Some(bytes) = self.blob_bytes.get(&blob_id).cloned() {
            self.touch_blob(&blob_id);
            self.send_blob(client, blob_id, &bytes);
            return;
        }
        if !self.policy.blobs.contains_key(&blob_id) || !self.persist.is_persistent() {
            self.send_msg(client, &ServerMessage::BlobMissing { blob_id });
            return;
        }
        // Whole, a file is read into memory and framed in one piece:
        // right up to the file cap. A recording is far larger (345 MB
        // an hour, gigabytes at `max_minutes`) and comes in parts
        // (`FetchBlobFrom`, what every app that shows recordings
        // sends). Asked for whole by anything else, it held the
        // persistence thread for the read and the hash, and the file
        // twice in memory.
        let too_large_whole = self.policy.blobs.get(&blob_id).is_some_and(|meta| {
            usize::try_from(meta.size).is_ok_and(|size| size > protocol::MAX_BLOB_BYTES)
        });
        if too_large_whole {
            self.send_msg(client, &ServerMessage::BlobMissing { blob_id });
            return;
        }
        // One read however many sessions want the file.
        if let Some(fetchers) = self.pending_blobs.get_mut(&blob_id) {
            fetchers.push(client);
            return;
        }
        let ask = self
            .persist
            .ask(Query::Blob { blob_id }, self.now + BLOB_DEADLINE);
        self.waiting.insert(ask, Waiting::Blob(blob_id));
        self.pending_blobs.insert(blob_id, vec![client]);
    }

    /// The persistence thread answered a blob read (or did not, in
    /// time): every waiting fetcher gets the bytes or `BlobMissing`.
    pub(super) fn resolve_blob_answer(&mut self, blob_id: BlobId, outcome: Outcome) {
        let Some(waiting) = self.pending_blobs.remove(&blob_id) else {
            return;
        };
        let bytes = match outcome {
            Outcome::Answered(Answer::Blob(Some(bytes))) => {
                let bytes = Arc::new(bytes);
                // Avatars are fetched by everyone and stay cached; a
                // file is read for one download and not kept.
                if bytes.len() <= self.avatar_cap() {
                    self.cache_blob(blob_id, bytes.clone());
                }
                Some(bytes)
            }
            Outcome::Answered(Answer::Failed(e)) => {
                warn!("blob read failed: {e}");
                None
            }
            _ => None,
        };
        for client in waiting {
            match &bytes {
                Some(bytes) => self.send_blob(client, blob_id, bytes),
                None => self.send_msg(client, &ServerMessage::BlobMissing { blob_id }),
            }
        }
    }

    /// Chunk a blob onto one paced Media stream to a client (the same
    /// path an image relay takes).
    fn send_blob(&mut self, client: ClientId, blob_id: BlobId, bytes: &[u8]) {
        let count = bytes.len().div_ceil(protocol::IMAGE_CHUNK_BYTES) as u32;
        let mut frames = Vec::with_capacity(count as usize);
        for (i, chunk) in bytes.chunks(protocol::IMAGE_CHUNK_BYTES).enumerate() {
            let msg = ServerMessage::BlobChunk {
                blob_id,
                index: i as u32,
                count,
                data: chunk.to_vec(),
            };
            let Some(encoded) = protocol::encode_server_message(&msg) else {
                warn!("blob chunk failed to encode; dropping fetch");
                return;
            };
            frames.push(protocol::Bytes::from(encoded));
        }
        self.stats.bytes_sent += bytes.len() as u64;
        if let Err(e) = self.driver.send_media(self.now, client, frames) {
            debug!("blob send to {client:#x} failed: {e}");
        }
    }
}

// ── Color rules (spec §7.1) ───────────────────────────────────────────

fn channel(byte: u8) -> f64 {
    let c = f64::from(byte) / 255.0;
    if c <= 0.039_28 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(rgb: [u8; 3]) -> f64 {
    0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
}

fn rgb_of(color: u32) -> [u8; 3] {
    let [_, r, g, b] = color.to_be_bytes();
    [r, g, b]
}

/// WCAG contrast ratio of a name color against the chat background.
pub(super) fn contrast_on_chat_bg(color: u32) -> f64 {
    let a = luminance(rgb_of(color));
    let b = luminance(CHAT_BG);
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// The gold band the server reserves for `GOLD_NAME`: hue 38°–65°,
/// saturation ≥ 0.35 (HSV).
pub(super) fn is_gold(color: u32) -> bool {
    let [r, g, b] = rgb_of(color).map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    if max <= 0.0 || delta <= 0.0 {
        return false;
    }
    let saturation = delta / max;
    // `max` *is* one of r, g, b (a `min`/`max` of them), so equality is
    // the intended test, not a tolerance question.
    #[expect(clippy::float_cmp)]
    let hue = if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    (38.0..=65.0).contains(&hue) && saturation >= 0.35
}

// ── Image sniffing ────────────────────────────────────────────────────

fn is_avatar_mime(mime: &str) -> bool {
    matches!(
        mime.trim().to_ascii_lowercase().as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/webp"
    )
}

/// The types a picture in chat may be: an avatar's, and GIF (the
/// desktop sends animated GIFs as they are). Pictures moved to the blob
/// path in 1.4 with the avatar's list, so a GIF up to the avatar cap
/// was refused as the wrong type, and a bigger one only went through
/// as a file. A GIF still never becomes an avatar (`ChatServer::is_avatar_blob`).
fn is_picture_mime(mime: &str) -> bool {
    is_avatar_mime(mime) || mime.trim().eq_ignore_ascii_case("image/gif")
}

/// The type the bytes say they are, for the types a picture may be
/// ([`is_picture_mime`]).
fn sniff_picture_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(&super::PNG_MAGIC) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_and_gold_follow_the_spec() {
        // The client's palette entries all read; near-background does not.
        assert!(contrast_on_chat_bg(0x00E0_6C75) >= 3.0);
        assert!(contrast_on_chat_bg(0x004A_9AE0) >= 3.0);
        assert!(contrast_on_chat_bg(0x0020_2020) < 3.0);
        // Gold: hue 38°–65°, saturation ≥ 0.35.
        assert!(is_gold(0x00E5_C158)); // the theme's gold
        assert!(is_gold(0x00FF_D700)); // pure gold
        assert!(!is_gold(0x00FF_8A3D)); // orange, hue ~22°
        assert!(!is_gold(0x00F5_F5DC)); // beige: too pale
        assert!(!is_gold(0x00C3_E88D)); // lime, hue ~86°
    }

    #[test]
    fn sniffing_admits_the_picture_types() {
        assert_eq!(
            sniff_picture_mime(&super::super::PNG_MAGIC),
            Some("image/png")
        );
        // A PNG needs the whole eight-byte signature, not just "PNG".
        assert_eq!(
            sniff_picture_mime(&[0x89, b'P', b'N', b'G', 0, 0, 0, 0]),
            None
        );
        assert_eq!(
            sniff_picture_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&[0, 0, 0, 0]);
        webp.extend_from_slice(b"WEBPVP8 ");
        assert_eq!(sniff_picture_mime(&webp), Some("image/webp"));
        assert_eq!(sniff_picture_mime(b"GIF89a"), Some("image/gif"));
        assert_eq!(sniff_picture_mime(b"GIF87a"), Some("image/gif"));
        assert_eq!(sniff_picture_mime(b"GIF8"), None);
    }

    #[test]
    fn a_gif_is_a_picture_but_never_an_avatar() {
        assert!(is_picture_mime("image/gif"));
        assert!(is_picture_mime(" IMAGE/GIF "));
        assert!(is_picture_mime("image/png"));
        assert!(!is_avatar_mime("image/gif"));
        assert!(!is_picture_mime("image/svg+xml"));
    }
}
