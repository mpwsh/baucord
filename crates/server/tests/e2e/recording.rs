//! Recordings, and their files as streamed downloads.

use std::sync::Arc;
use std::time::Duration;

use protocol::{Auth, ChannelSpec, ClientMessage, Lane, ServerMessage};
use transport::ClientKey;

use crate::common::{open_channel, persistent_config, TempDir, TestClient, World};

/// Fetches a recording's file in parts, as the app does.
fn download(
    w: &mut World,
    by: &mut TestClient,
    others: &mut [&mut TestClient],
    item: &protocol::recording::RecordingItem,
) -> Vec<u8> {
    by.send(
        w,
        &ClientMessage::FetchBlobFrom {
            blob_id: item.blob_id,
            offset: 0,
        },
    );
    let mut got = vec![0u8; usize::try_from(item.size).unwrap()];
    let mut filled = 0usize;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while filled < got.len() {
        assert!(
            std::time::Instant::now() < deadline,
            "download stalled at {filled}"
        );
        let mut all: Vec<&mut TestClient> = vec![&mut *by];
        all.extend(others.iter_mut().map(|c| &mut **c));
        w.settle(&mut all, Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(2));
        for m in by.inbox.drain(..) {
            if let ServerMessage::BlobPart {
                blob_id,
                offset,
                total,
                data,
            } = m
                && blob_id == item.blob_id
            {
                assert_eq!(total, item.size);
                let at = usize::try_from(offset).unwrap();
                got[at..at + data.len()].copy_from_slice(&data);
                filled += data.len();
            }
        }
    }
    got
}

#[test]
fn a_recording_reaches_the_people_in_it_and_nobody_else() {
    let dir = TempDir::new("recording");
    let (mut w, mut admin) = World::with_owner(persistent_config(
        vec![open_channel("General", true), open_channel("Games", false)],
        &dir,
    ));
    let mut alice = w.connect_member("alice");
    let mut guest = w.connect("guest");
    // Recording needs the permission: a guest is refused.
    guest.send(&mut w, &ClientMessage::StartRecording { channel_id: 0 });
    let why = guest.wait_for(&mut w, &mut [&mut admin, &mut alice], |m| match m {
        ServerMessage::RecordingDenied { reason, .. } => Some(*reason),
        _ => None,
    });
    assert_eq!(why, protocol::recording::RecordingDenyReason::NoPermission);
    // The guest steps out before it starts.
    guest.join(&mut w, 1, None);
    w.settle(
        &mut [&mut guest, &mut admin, &mut alice],
        Duration::from_millis(500),
    );

    admin.send(&mut w, &ClientMessage::StartRecording { channel_id: 0 });
    let rec_id = alice.wait_for(&mut w, &mut [&mut admin, &mut guest], |m| match m {
        ServerMessage::RecordingStarted {
            channel_id: 0,
            rec_id,
            by_name,
            ..
        } if by_name == "mpw" => Some(*rec_id),
        _ => None,
    });
    // A second start is refused.
    admin.send(&mut w, &ClientMessage::StartRecording { channel_id: 0 });
    admin.wait_for(&mut w, &mut [&mut alice, &mut guest], |m| match m {
        ServerMessage::RecordingDenied {
            reason: protocol::recording::RecordingDenyReason::AlreadyRecording,
            ..
        } => Some(()),
        _ => None,
    });
    // Real speech-like sound: a 440 Hz tone, encoded as the client
    // encodes, so the file can be checked for it (a silent frame let a
    // silent recording pass).
    let mut enc =
        opus::Encoder::new(48_000, opus::Channels::Mono, opus::Application::Voip).expect("encoder");
    let mut opus_buf = vec![0u8; 512];
    for seq in 0..50u32 {
        let pcm: Vec<f32> = (0..960)
            .map(|i| {
                let t = (seq * 960 + i) as f32 / 48_000.0;
                0.4 * (std::f32::consts::TAU * 440.0 * t).sin()
            })
            .collect();
        let n = enc.encode_float(&pcm, &mut opus_buf).expect("encode");
        let pkt = protocol::pack_voice(seq, seq * 960, &opus_buf[..n]).expect("voice");
        let now = w.net.now();
        w.net
            .driver(alice.node)
            .send(now, alice.peer, Lane::Voice, &pkt)
            .expect("send voice");
        w.settle(
            &mut [&mut alice, &mut admin, &mut guest],
            Duration::from_millis(20),
        );
    }
    admin.send(&mut w, &ClientMessage::StopRecording { channel_id: 0 });
    let (duration_ms, reason) =
        alice.wait_for(&mut w, &mut [&mut admin, &mut guest], |m| match m {
            ServerMessage::RecordingStopped {
                rec_id: id,
                duration_ms,
                reason,
                ..
            } if *id == rec_id => Some((*duration_ms, *reason)),
            _ => None,
        });
    assert_eq!(reason, protocol::recording::RecordingStopReason::Stopped);
    assert!(duration_ms >= 1_000, "{duration_ms}");

    // The file comes from Server to the two who were in it.
    let item = alice.wait_real(&mut w, &mut [&mut admin, &mut guest], |m| match m {
        ServerMessage::RecordingReady { item } => Some(item.clone()),
        _ => None,
    });
    assert_eq!(item.rec_id, rec_id);
    assert_eq!(item.channel, "General");
    assert!(std::path::Path::new(&item.file_name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wav")));
    assert!(!item.seen);
    // 48 kHz mono 16-bit: 96 bytes a millisecond, plus the header.
    let expected = 44 + duration_ms * 96;
    assert!(
        item.size.abs_diff(expected) <= 96 * 30,
        "{} vs {expected}",
        item.size
    );
    admin.wait_real(&mut w, &mut [&mut alice, &mut guest], |m| {
        matches!(m, ServerMessage::RecordingReady { .. }).then_some(())
    });
    w.settle(
        &mut [&mut alice, &mut admin, &mut guest],
        Duration::from_secs(1),
    );
    // The guest, in the other room when it started, is told nothing of it.
    assert!(!guest.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::RecordingStarted { .. }
            | ServerMessage::RecordingStopped { .. }
            | ServerMessage::RecordingReady { .. }
    )));

    // The guest knows the hash and still gets nothing.
    guest.send(
        &mut w,
        &ClientMessage::FetchBlob {
            blob_id: item.blob_id,
        },
    );
    guest.wait_for(&mut w, &mut [&mut admin, &mut alice], |m| match m {
        ServerMessage::BlobMissing { blob_id } if *blob_id == item.blob_id => Some(()),
        _ => None,
    });

    // Alice downloads it in parts, and it is the file.
    let got = download(&mut w, &mut alice, &mut [&mut admin, &mut guest], &item);
    assert_eq!(transport::sha256::digest(&got), item.blob_id);
    assert_eq!(&got[0..4], b"RIFF");
    // And it holds the tone, not silence.
    let samples: Vec<i16> = got[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    let loud = samples.iter().filter(|s| s.unsigned_abs() > 3_000).count();
    assert!(
        peak > 8_000 && loud > 48_000 / 4,
        "the recording is silent: peak {peak}, {loud} loud samples of {}",
        samples.len()
    );

    // Next visit, the list has it; removing it takes it off that list.
    let key = alice.key.clone();
    alice.leave(&mut w);
    let mut alice = w.connect_with_key("alice", Auth::Key, key.clone());
    let items = alice.wait_real(&mut w, &mut [&mut admin, &mut guest], |m| match m {
        ServerMessage::Recordings { items, .. } => Some(items.clone()),
        _ => None,
    });
    assert_eq!(items.len(), 1);
    alice.send(&mut w, &ClientMessage::RemoveRecording { rec_id });
    w.settle(
        &mut [&mut alice, &mut admin, &mut guest],
        Duration::from_secs(1),
    );
    alice.leave(&mut w);
    let mut alice = w.connect_with_key("alice", Auth::Key, key);
    let items = alice.wait_real(&mut w, &mut [&mut admin, &mut guest], |m| match m {
        ServerMessage::Recordings { items, .. } => Some(items.clone()),
        _ => None,
    });
    assert!(items.is_empty());
}

/// 2.0: a recording's people are those in the channel when it starts.
#[test]
fn a_late_joiner_is_not_recorded_and_is_told_nothing() {
    let dir = TempDir::new("recording-late");
    let (mut w, mut admin) = World::with_owner(persistent_config(
        vec![open_channel("General", true), open_channel("Games", false)],
        &dir,
    ));
    let mut alice = w.connect_member("alice");
    let mut late = w.connect_member("late");
    late.join(&mut w, 1, None);
    w.settle(
        &mut [&mut admin, &mut alice, &mut late],
        Duration::from_millis(500),
    );
    admin.send(&mut w, &ClientMessage::StartRecording { channel_id: 0 });
    let rec_id = alice.wait_for(&mut w, &mut [&mut admin, &mut late], |m| match m {
        ServerMessage::RecordingStarted { rec_id, .. } => Some(*rec_id),
        _ => None,
    });

    // The late one comes in and talks; the two who are recorded do not.
    late.join(&mut w, 0, None);
    w.settle(
        &mut [&mut admin, &mut alice, &mut late],
        Duration::from_millis(500),
    );
    let mut enc =
        opus::Encoder::new(48_000, opus::Channels::Mono, opus::Application::Voip).expect("encoder");
    let mut opus_buf = vec![0u8; 512];
    for seq in 0..50u32 {
        let pcm: Vec<f32> = (0..960)
            .map(|i| {
                let t = (seq * 960 + i) as f32 / 48_000.0;
                0.4 * (std::f32::consts::TAU * 440.0 * t).sin()
            })
            .collect();
        let n = enc.encode_float(&pcm, &mut opus_buf).expect("encode");
        let pkt = protocol::pack_voice(seq, seq * 960, &opus_buf[..n]).expect("voice");
        let now = w.net.now();
        w.net
            .driver(late.node)
            .send(now, late.peer, Lane::Voice, &pkt)
            .expect("send voice");
        w.settle(
            &mut [&mut admin, &mut alice, &mut late],
            Duration::from_millis(20),
        );
    }

    // Everyone who is recorded leaves, the late one stays: it ends. The
    // first of them comes back in between and is still told how it ends.
    alice.join(&mut w, 1, None);
    w.settle(
        &mut [&mut admin, &mut alice, &mut late],
        Duration::from_millis(500),
    );
    assert!(!alice
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::RecordingStopped { .. })));
    admin.join(&mut w, 1, None);
    let reason = alice.wait_for(&mut w, &mut [&mut admin, &mut late], |m| match m {
        ServerMessage::RecordingStopped {
            rec_id: id, reason, ..
        } if *id == rec_id => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, protocol::recording::RecordingStopReason::Empty);
    let item = alice.wait_real(&mut w, &mut [&mut admin, &mut late], |m| match m {
        ServerMessage::RecordingReady { item } => Some(item.clone()),
        _ => None,
    });
    w.settle(
        &mut [&mut admin, &mut alice, &mut late],
        Duration::from_secs(1),
    );
    assert!(!late.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::RecordingStarted { .. }
            | ServerMessage::RecordingStopped { .. }
            | ServerMessage::RecordingReady { .. }
    )));

    // Not a sample of what they said is in the file.
    let got = download(&mut w, &mut alice, &mut [&mut admin, &mut late], &item);
    let peak = got[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b).unsigned_abs())
        .max()
        .unwrap_or(0);
    assert!(peak < 100, "the late joiner was recorded: peak {peak}");
}

/// Whoever holds `record` can stop a recording they are not in, and is
/// answered; the people in it who come back are in it still.
#[test]
fn a_recording_can_be_stopped_from_outside_and_keeps_its_people() {
    let dir = TempDir::new("recording-outside");
    let (mut w, mut admin) = World::with_owner(persistent_config(
        vec![open_channel("General", true), open_channel("Games", false)],
        &dir,
    ));
    let mut alice = w.connect_member("alice");
    admin.send(&mut w, &ClientMessage::StartRecording { channel_id: 0 });
    let rec_id = alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::RecordingStarted { rec_id, .. } => Some(*rec_id),
        _ => None,
    });
    // Alice's app restarts: a new session of the same person.
    let key = alice.key.clone();
    alice.leave(&mut w);
    let mut alice = w.connect_with_key("alice", Auth::Key, key);
    alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::RecordingStarted { rec_id: id, .. } if *id == rec_id => Some(()),
        _ => None,
    });
    // Someone else who may record, and was not there.
    let recorder = w
        .server()
        .policy()
        .roles
        .iter()
        .find_map(|(id, role)| (role.name == "recorder").then_some(*id))
        .expect("the recorder role");
    let code = w.invite(recorder);
    let mut other = w.connect_lobby_with_key(
        "mod",
        Auth::Invite { code },
        Arc::new(ClientKey::generate()),
    );
    w.settle(
        &mut [&mut admin, &mut alice, &mut other],
        Duration::from_millis(500),
    );
    other.send(&mut w, &ClientMessage::StopRecording { channel_id: 0 });
    let by = other.wait_for(&mut w, &mut [&mut admin, &mut alice], |m| match m {
        ServerMessage::RecordingStopped {
            rec_id: id,
            by_name,
            ..
        } if *id == rec_id => Some(by_name.clone()),
        _ => None,
    });
    assert_eq!(by.as_deref(), Some("mod"));
    alice.wait_for(&mut w, &mut [&mut admin, &mut other], |m| match m {
        ServerMessage::RecordingStopped { rec_id: id, .. } if *id == rec_id => Some(()),
        _ => None,
    });
}

#[test]
fn a_recording_ends_when_the_last_person_it_records_leaves() {
    let dir = TempDir::new("recording-last");
    let (mut w, mut admin) = World::with_owner(persistent_config(
        vec![open_channel("General", true), open_channel("Games", false)],
        &dir,
    ));
    let mut late = w.connect_member("late");
    late.join(&mut w, 1, None);
    w.settle(&mut [&mut late, &mut admin], Duration::from_millis(500));
    admin.send(&mut w, &ClientMessage::StartRecording { channel_id: 0 });
    admin.wait_for(&mut w, &mut [&mut late], |m| {
        matches!(m, ServerMessage::RecordingStarted { channel_id: 0, .. }).then_some(())
    });
    late.join(&mut w, 0, None);
    w.settle(&mut [&mut late, &mut admin], Duration::from_millis(500));
    // The last of the people it records ends it by leaving.
    admin.join(&mut w, 1, None);
    let reason = admin.wait_for(&mut w, &mut [&mut late], |m| match m {
        ServerMessage::RecordingStopped { reason, .. } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, protocol::recording::RecordingStopReason::Empty);
}

/// The apps drop what they know by channel id when the list comes, and
/// wait for the server to say it again by the new ids. It said the
/// timers and not the recordings (1.5.0): the REC label went from every
/// screen at the first channel made, edited or expired, while the
/// server went on recording.
#[test]
fn a_recording_is_named_again_when_the_channel_list_changes() {
    let dir = TempDir::new("recording-list");
    let (mut w, mut admin) = World::with_owner(persistent_config(
        vec![open_channel("General", true), open_channel("Games", false)],
        &dir,
    ));
    let mut alice = w.connect_member("alice");
    let org_code = w.invite(protocol::permissions::ROLE_ORGANIZER);
    let mut org = w.connect_as("org", Auth::Invite { code: org_code });
    org.join(&mut w, 1, None);
    w.settle(
        &mut [&mut org, &mut admin, &mut alice],
        Duration::from_millis(500),
    );
    admin.send(&mut w, &ClientMessage::StartRecording { channel_id: 0 });
    let rec_id = alice.wait_for(&mut w, &mut [&mut admin, &mut org], |m| match m {
        ServerMessage::RecordingStarted {
            channel_id: 0,
            rec_id,
            ..
        } => Some(*rec_id),
        _ => None,
    });

    // Someone elsewhere makes a channel: the list goes to everyone.
    alice.inbox.clear();
    org.send(
        &mut w,
        &ClientMessage::CreateChannel(ChannelSpec {
            name: "Backroom".to_string(),
            password: None,
            user_limit: None,
            min_role: None,
            permanent: false,
            afk_after_min: None,
        }),
    );
    let general = alice.wait_for(&mut w, &mut [&mut admin, &mut org], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. } => {
            channels.iter().find(|c| c.name == "General").map(|c| c.id)
        }
        _ => None,
    });
    w.settle(
        &mut [&mut org, &mut admin, &mut alice],
        Duration::from_millis(300),
    );
    let list_at = alice
        .inbox
        .iter()
        .position(|m| matches!(m, ServerMessage::ChannelListUpdated { .. }))
        .expect("the list");
    assert!(
        alice.inbox[list_at..].iter().any(|m| matches!(
            m,
            ServerMessage::RecordingStarted { channel_id, rec_id: id, .. }
                if *channel_id == general && *id == rec_id
        )),
        "the recording is not named after the list: {:?}",
        &alice.inbox[list_at..]
    );
}
