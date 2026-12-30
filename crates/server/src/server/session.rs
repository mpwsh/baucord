//! What the server keeps of one admitted connection, from its `Hello`
//! to its disconnect. One struct in one map (`ChatServer::sessions`):
//! a disconnect is one `remove`, and a new field cannot be forgotten
//! there.
//!
//! Not here: what `relay::Room` borrows for every voice packet
//! (`roster`, `channel_of`, `room_members`, `deafened`, `muted`,
//! `blocked_pairs`). Those stay plain maps and sets of the server's.

use std::time::Instant;

use protocol::UserId;
use transport::LinkStats;

use super::profiles::AnnouncedUpload;
use super::{IncomingUpload, UPLOAD_STALL};
use crate::link_stats::VoiceWindow;
use crate::policy::KeyHash;

pub(super) struct Session {
    /// The user it is logged in as.
    pub user: UserId,
    /// The device key it came in with.
    pub key: KeyHash,
    pub name: String,
    /// The negotiated feature bits.
    pub features: u64,
    /// Its latest self-reported (muted, deafened); `None` until it
    /// reports one.
    pub audio_state: Option<(bool, bool)>,
    /// Chat rate limit (`limits.chat`): tokens left and when they were
    /// last topped up. A full bucket until the first message.
    pub chat_tokens: Option<(f64, Instant)>,
    /// Spoke since the last progress minute.
    pub spoke: bool,
    /// Last activity (chat, speaking, joining, sharing), for auto-AFK
    /// (spec §5).
    pub last_activity: Instant,
    /// The last rename, for its rate limit (spec §7.1).
    pub renamed_at: Option<Instant>,
    /// (time, bytes) of recently *accepted* chat images, pruned to the
    /// last minute: the sliding window behind
    /// `limits.max_transfer_kb_per_minute`.
    pub image_bytes: Vec<(Instant, usize)>,
    /// The same for stored files (`Transfer::File`): a bucket of their
    /// own, so a large file does not hold up every picture.
    pub file_bytes: Vec<(Instant, usize)>,
    /// The image being uploaded, at most one: a chunk with a fresh
    /// `upload_id` abandons the old partial.
    pub image_upload: Option<IncomingUpload>,
    /// The blob being uploaded (spec §7), announced first.
    pub announced_upload: Option<AnnouncedUpload>,
    pub blob_upload: Option<IncomingUpload>,
    /// The log being uploaded, and when the last one was complete.
    pub log_upload: Option<IncomingUpload>,
    pub last_log_upload: Option<Instant>,
    /// The transport's counters at the last `link:` line: the line
    /// covers everything since, not the last 2 s.
    pub link_baseline: LinkStats,
    /// Voice counts since that line, summed over the 2 s report
    /// windows in between.
    pub link_voice: VoiceWindow,
}

impl Session {
    pub fn new(user: UserId, key: KeyHash, name: String, features: u64, now: Instant) -> Self {
        Self {
            user,
            key,
            name,
            features,
            audio_state: None,
            chat_tokens: None,
            spoke: false,
            last_activity: now,
            renamed_at: None,
            image_bytes: Vec::new(),
            file_bytes: Vec::new(),
            image_upload: None,
            announced_upload: None,
            blob_upload: None,
            log_upload: None,
            last_log_upload: None,
            link_baseline: LinkStats::default(),
            link_voice: VoiceWindow::default(),
        }
    }

    /// Forget the uploads whose sender stopped mid-way (crashed, gave
    /// up, vanished). Files are the largest partials of all, up to
    /// `files.max_mb` each.
    pub fn drop_stalled_uploads(&mut self, now: Instant) {
        let stalled = |u: &mut IncomingUpload| now.duration_since(u.last) >= UPLOAD_STALL;
        self.image_upload.take_if(stalled);
        self.log_upload.take_if(stalled);
        if self.blob_upload.take_if(stalled).is_some() {
            self.announced_upload = None;
        }
    }
}
