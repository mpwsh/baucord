//! Voice, screen shares and cameras through the relay.

use std::time::Duration;

use protocol::{
    AdminCommand, AdminTarget, Auth, ChannelSpec, ClientMessage, Lane, RestrictionKind,
    ServerMessage, ShareScope,
};
use transport::sim::LinkSpec;
use transport::{VideoItem, OWN_TRACK};

use crate::common::{open_channel, test_config, TestClient, World, WAIT};

#[test]
fn voice_is_relayed_within_the_channel_and_reported_back() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        open_channel("Other", false),
    ]));
    let mut a = w.connect("alice");
    let mut b = w.connect("bob");
    let mut c = w.connect("carol");
    c.join(&mut w, 1, None);
    c.wait_for(&mut w, &mut [&mut a, &mut b], |m| {
        matches!(m, ServerMessage::UserMovedChannel { channel_id: 1, .. }).then_some(())
    });

    // 100 voice packets at 20 ms from alice.
    let mut got_b = 0u32;
    let mut got_c = 0u32;
    for seq in 0..100u32 {
        let pkt = protocol::pack_voice(seq, seq * 20, &[0xAB; 60]).expect("voice");
        let now = w.net.now();
        w.net
            .driver(a.node)
            .send(now, a.peer, Lane::Voice, &pkt)
            .expect("send voice");
        w.settle(&mut [&mut a, &mut b, &mut c], Duration::from_millis(20));
        while let Some(d) = w.net.driver(b.node).recv(b.peer, Lane::Voice) {
            let (sender, payload) = protocol::split_sender(&d).expect("envelope");
            assert_eq!(sender, a.id);
            assert!(protocol::parse_voice(payload).is_some());
            got_b += 1;
        }
        while w.net.driver(c.node).recv(c.peer, Lane::Voice).is_some() {
            got_c += 1;
        }
    }
    w.settle(&mut [&mut a, &mut b, &mut c], Duration::from_secs(3));
    while w.net.driver(b.node).recv(b.peer, Lane::Voice).is_some() {
        got_b += 1;
    }
    assert_eq!(got_b, 100, "same-channel listener gets every packet");
    assert_eq!(got_c, 0, "other channel hears nothing");

    // Alice got receiver reports covering her packets.
    let reports: Vec<(u32, u32)> = a
        .inbox
        .iter()
        .filter_map(|m| match m {
            ServerMessage::VoiceReceiverReport {
                received, expected, ..
            } => Some((*received, *expected)),
            _ => None,
        })
        .collect();
    assert!(!reports.is_empty(), "no receiver reports");
    let received: u32 = reports.iter().map(|(r, _)| r).sum();
    let expected: u32 = reports.iter().map(|(_, e)| e).sum();
    assert_eq!(received, 100);
    assert_eq!(expected, 100);
}

/// Voice the relay drops on purpose still arrived: a
/// muted stretch must not show up as loss in the sender's report once
/// the mute lifts.
#[test]
fn voice_dropped_for_a_mute_is_not_reported_as_lost() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    let alice_user = alice.key.user_id();

    let talk = |w: &mut World,
                alice: &mut TestClient,
                bob: &mut TestClient,
                admin: &mut TestClient,
                seqs: std::ops::Range<u32>| {
        for seq in seqs {
            let pkt = protocol::pack_voice(seq, seq * 20, &[0xAB; 60]).expect("voice");
            let now = w.net.now();
            w.net
                .driver(alice.node)
                .send(now, alice.peer, Lane::Voice, &pkt)
                .expect("send voice");
            w.settle(&mut [alice, bob, admin], Duration::from_millis(20));
        }
        w.settle(&mut [alice, bob, admin], Duration::from_millis(500));
        let mut got = 0;
        while w.net.driver(bob.node).recv(bob.peer, Lane::Voice).is_some() {
            got += 1;
        }
        got
    };
    assert_eq!(talk(&mut w, &mut alice, &mut bob, &mut admin, 0..20), 20);

    admin.admin_ok(
        &mut w,
        &mut [&mut alice, &mut bob],
        AdminCommand::Restrict {
            target: AdminTarget::User(alice_user),
            kind: RestrictionKind::Voice,
            duration_secs: Some(30 * 60),
            reason: "hot mic".to_string(),
        },
    );
    assert_eq!(talk(&mut w, &mut alice, &mut bob, &mut admin, 20..40), 0);

    w.advance_wall(Duration::from_mins(31));
    alice.wait_for(&mut w, &mut [&mut admin, &mut bob], |m| {
        matches!(
            m,
            ServerMessage::RestrictionLifted {
                kind: RestrictionKind::Voice
            }
        )
        .then_some(())
    });
    assert_eq!(talk(&mut w, &mut alice, &mut bob, &mut admin, 40..60), 20);
    w.settle(
        &mut [&mut alice, &mut bob, &mut admin],
        Duration::from_secs(3),
    );

    let (mut received, mut expected, mut lost) = (0, 0, 0);
    for m in &alice.inbox {
        if let ServerMessage::VoiceReceiverReport {
            received: r,
            expected: e,
            lost: l,
            ..
        } = m
        {
            received += r;
            expected += e;
            lost += l;
        }
    }
    assert_eq!(
        (received, expected, lost),
        (60, 60, 0),
        "all sixty packets arrived, the muted twenty included"
    );
}

/// A session that sends no voice is sent no report of it — once it
/// has said it can do without (`QUIET_REPORTS`): a report of nothing
/// every two seconds kept a phone's radio up for as long as it sat in
/// the lobby. A client from before the bit reads a missing report as a
/// stalled link, and keeps getting them.
#[test]
fn a_silent_session_is_sent_no_voice_report_if_it_can_do_without() {
    let reports = |c: &TestClient| {
        c.inbox
            .iter()
            .filter(|m| matches!(m, ServerMessage::VoiceReceiverReport { .. }))
            .count()
    };
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        open_channel("Room", false),
    ]));
    let mut quiet = w.connect("quiet");
    w.settle(&mut [&mut quiet], Duration::from_secs(7));
    assert_eq!(reports(&quiet), 0, "nothing said, nothing reported");

    // It talks: the reports come, and stop again after the last
    // interval that held any of its voice.
    quiet.join(&mut w, 1, None);
    for seq in 0..150u32 {
        let pkt = protocol::pack_voice(seq, seq * 960, &[0xAB; 60]).expect("voice");
        let now = w.net.now();
        w.net
            .driver(quiet.node)
            .send(now, quiet.peer, Lane::Voice, &pkt)
            .expect("send");
        w.settle(&mut [&mut quiet], Duration::from_millis(20));
    }
    let while_talking = reports(&quiet);
    assert!(while_talking >= 1, "three seconds of voice, reported");
    w.settle(&mut [&mut quiet], Duration::from_secs(3));
    let after = reports(&quiet);
    w.settle(&mut [&mut quiet], Duration::from_secs(7));
    assert_eq!(reports(&quiet), after, "silent again, no more reports");
}

#[test]
fn video_groups_are_mirrored_to_subscribers_on_the_sharers_track() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut sharer = w.connect_member("sharer");
    let mut viewer = w.connect_member("viewer");
    let sharer_id = sharer.id;

    sharer.send(
        &mut w,
        &ClientMessage::ScreenShareStart {
            width: 640,
            height: 360,
            scope: ShareScope::Everyone,
        },
    );
    viewer.wait_for(&mut w, &mut [&mut sharer], |m| {
        matches!(m, ServerMessage::ScreenShareStarted { client_id, .. } if *client_id == sharer_id)
            .then_some(())
    });
    viewer.send(
        &mut w,
        &ClientMessage::SubscribeScreen {
            target_id: sharer_id,
        },
    );
    // Subscribing kicks the sharer for a keyframe.
    sharer.wait_for(&mut w, &mut [&mut viewer], |m| {
        matches!(m, ServerMessage::KeyframeRequested { .. }).then_some(())
    });

    // One group: a keyframe of 3 chunks, then two delta frames.
    let now = w.net.now();
    let drv = w.net.driver(sharer.node);
    drv.video_new_group(now, sharer.peer, OWN_TRACK);
    let key = protocol::pack_video_frame(1, true, 640, 360, 0, &[1; 3000]).expect("frame");
    for chunk in &key {
        drv.send(now, sharer.peer, Lane::Video, chunk)
            .expect("chunk");
    }
    for (seq, fill) in [(2u32, 2u8), (3, 3)] {
        let delta = protocol::pack_video_frame(seq, false, 640, 360, seq * 33, &[fill; 500])
            .expect("frame");
        for chunk in &delta {
            drv.send(now, sharer.peer, Lane::Video, chunk)
                .expect("chunk");
        }
    }
    drv.video_finish_group(now, sharer.peer, OWN_TRACK);

    let mut items = Vec::new();
    let deadline = w.net.now() + WAIT;
    while !matches!(items.last(), Some(VideoItem::GroupEnd)) {
        assert!(w.net.now() < deadline, "group never completed: {items:?}");
        w.pump(&mut [&mut sharer, &mut viewer]);
        while let Some((track, item)) = w.net.driver(viewer.node).recv_video(viewer.peer) {
            assert_eq!(track, sharer_id, "relayed groups ride the sharer's track");
            items.push(item);
        }
    }
    assert_eq!(items[0], VideoItem::GroupStart);
    let chunks: Vec<&protocol::Bytes> = items
        .iter()
        .filter_map(|i| match i {
            VideoItem::Chunk(b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(chunks.len(), 5, "3 keyframe chunks + 2 delta chunks");
    for chunk in chunks {
        let (sender, payload) = protocol::split_sender(chunk).expect("envelope");
        assert_eq!(sender, sharer_id);
        assert!(protocol::parse_video_header(payload).is_some());
    }
}

/// A viewer on a narrow link watches two streams: one busy, one that
/// has not sent a picture yet. Every group of the busy one is lost to
/// that viewer, and its sharer hears so in every report — a group is
/// two seconds long, so a one-second window read 0 % half the time —
/// while the quiet stream's sharer is not charged with losses that are
/// not its own.
#[test]
fn stream_health_is_per_stream_and_spans_whole_groups() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut busy = w.connect_member("busy");
    let mut quiet = w.connect_member("quiet");
    let mut viewer = w.connect_member("viewer");

    for sharer in [&mut busy, &mut quiet] {
        sharer.send(
            &mut w,
            &ClientMessage::ScreenShareStart {
                width: 640,
                height: 360,
                scope: ShareScope::Everyone,
            },
        );
    }
    for target_id in [busy.id, quiet.id] {
        viewer.wait_for(&mut w, &mut [&mut busy, &mut quiet], |m| {
            matches!(m, ServerMessage::ScreenShareStarted { client_id, .. } if *client_id == target_id)
                .then_some(())
        });
        viewer.send(&mut w, &ClientMessage::SubscribeScreen { target_id });
    }
    w.settle(
        &mut [&mut busy, &mut quiet, &mut viewer],
        Duration::from_millis(200),
    );
    busy.inbox.clear();
    quiet.inbox.clear();

    // The server reaches the viewer at 0.3 Mbit/s; the busy stream
    // offers well over a megabit.
    w.net.set_link_one_way(
        w.server,
        viewer.node,
        LinkSpec::clean(Duration::from_millis(20)).with_bandwidth(300_000, 100),
    );
    let start = w.net.now();
    let mut next_group = start;
    let mut next_frame = start;
    let mut seq = 0u32;
    let payload = vec![3u8; 20_000];
    while w.net.now() < start + Duration::from_secs(12) {
        let now = w.net.now();
        let drv = w.net.driver(busy.node);
        if now >= next_group {
            next_group = now + Duration::from_secs(2);
            drv.video_new_group(now, busy.peer, OWN_TRACK);
            next_frame = now;
        }
        if now >= next_frame {
            next_frame = now + Duration::from_millis(100);
            seq += 1;
            let frame = protocol::pack_video_frame(seq, false, 640, 360, seq * 100, &payload)
                .expect("frame");
            for chunk in &frame {
                let _ = drv.send(now, busy.peer, Lane::Video, chunk);
            }
        }
        w.pump(&mut [&mut busy, &mut quiet, &mut viewer]);
        while w.net.driver(viewer.node).recv_video(viewer.peer).is_some() {}
    }

    let health = |c: &TestClient| -> Vec<(f32, u16)> {
        c.inbox
            .iter()
            .filter_map(|m| match m {
                ServerMessage::StreamHealth {
                    worst_loss,
                    viewers,
                    ..
                } => Some((*worst_loss, *viewers)),
                _ => None,
            })
            .collect()
    };
    let busy_reports = health(&busy);
    let quiet_reports = health(&quiet);
    assert!(busy_reports.len() >= 10, "{busy_reports:?}");
    assert!(quiet_reports.len() >= 10, "{quiet_reports:?}");
    assert!(
        quiet_reports.iter().all(|r| *r == (0.0, 1)),
        "the quiet stream lost nothing: {quiet_reports:?}"
    );
    // The first group needs its half-second deadline to be given up
    // on; from then on no report reads clean.
    assert!(
        busy_reports[3..].iter().all(|(loss, _)| *loss > 0.0),
        "every later report shows the viewer behind: {busy_reports:?}"
    );
}

#[test]
fn a_camera_is_seen_by_its_channel_on_a_track_of_its_own() {
    let mut w = World::new(test_config(vec![
        open_channel("General", true),
        open_channel("Games", false),
    ]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let mut carol = w.connect_member("carol");
    let alice_id = alice.id;
    carol.join(&mut w, 1, None);
    w.settle(
        &mut [&mut alice, &mut bob, &mut carol],
        Duration::from_millis(500),
    );
    alice.send(
        &mut w,
        &ClientMessage::CameraStart {
            width: 640,
            height: 360,
        },
    );
    bob.wait_for(&mut w, &mut [&mut alice, &mut carol], |m| match m {
        ServerMessage::CameraStarted { client_id, .. } if *client_id == alice_id => Some(()),
        _ => None,
    });
    w.settle(
        &mut [&mut alice, &mut bob, &mut carol],
        Duration::from_millis(300),
    );
    assert!(!carol
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::CameraStarted { .. })));
    bob.send(
        &mut w,
        &ClientMessage::SubscribeCamera {
            target_id: alice.id,
        },
    );
    alice.wait_for(&mut w, &mut [&mut bob, &mut carol], |m| {
        matches!(m, ServerMessage::CameraKeyframeRequested { .. }).then_some(())
    });
    // A keyframe on the camera track reaches bob on alice's camera
    // track, not her screen's.
    let now = w.net.now();
    w.net.driver(alice.node).video_new_group(
        now,
        alice.peer,
        protocol::recording::CAMERA_UPLINK_TRACK,
    );
    let chunks = protocol::pack_video_frame(0, true, 640, 360, 0, &[7u8; 2000]).unwrap();
    for c in &chunks {
        let now = w.net.now();
        w.net
            .driver(alice.node)
            .send_video(now, alice.peer, protocol::recording::CAMERA_UPLINK_TRACK, c)
            .expect("send");
    }
    let mut tracks = Vec::new();
    let deadline = w.net.now() + Duration::from_secs(2);
    while w.net.now() < deadline && tracks.len() < chunks.len() {
        w.settle(
            &mut [&mut alice, &mut bob, &mut carol],
            Duration::from_millis(20),
        );
        while let Some((track, item)) = w.net.driver(bob.node).recv_video(bob.peer) {
            if matches!(item, VideoItem::Chunk(_)) {
                tracks.push(track);
            }
        }
    }
    assert_eq!(tracks.len(), chunks.len());
    assert!(tracks
        .iter()
        .all(|t| *t == alice.id | protocol::recording::CAMERA_TRACK_BIT));
    // Moving away turns it off for the room.
    alice.join(&mut w, 1, None);
    bob.wait_for(&mut w, &mut [&mut alice, &mut carol], |m| match m {
        ServerMessage::CameraStopped { client_id } if *client_id == alice_id => Some(()),
        _ => None,
    });
}

/// A channel deleted under someone on camera sends them to the lobby
/// without a move of their own: the camera goes off for them and for
/// whoever watched it. It stayed on (1.5): captured, uploaded and
/// relayed from the lobby.
#[test]
fn a_camera_goes_off_when_its_channel_is_deleted() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let org_code = w.invite(protocol::permissions::ROLE_ORGANIZER);
    let mut org = w.connect_as("org", Auth::Invite { code: org_code });
    let mut bob = w.connect_member("bob");
    let org_id = org.id;
    org.send(
        &mut w,
        &ClientMessage::CreateChannel(ChannelSpec {
            name: "Backroom".to_string(),
            password: None,
            user_limit: None,
            min_role: None,
            permanent: true,
            afk_after_min: None,
        }),
    );
    let backroom = org.wait_for(&mut w, &mut [&mut bob, &mut admin], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. } => {
            channels.iter().find(|c| c.name == "Backroom").map(|c| c.id)
        }
        _ => None,
    });
    bob.join(&mut w, backroom, None);
    w.settle(
        &mut [&mut org, &mut bob, &mut admin],
        Duration::from_millis(500),
    );
    assert_eq!(w.server().channel_of(org_id), Some(backroom));
    org.send(
        &mut w,
        &ClientMessage::CameraStart {
            width: 640,
            height: 360,
        },
    );
    bob.wait_for(&mut w, &mut [&mut org, &mut admin], |m| match m {
        ServerMessage::CameraStarted { client_id, .. } if *client_id == org_id => Some(()),
        _ => None,
    });
    bob.send(
        &mut w,
        &ClientMessage::SubscribeCamera { target_id: org_id },
    );
    org.wait_for(&mut w, &mut [&mut bob, &mut admin], |m| {
        matches!(m, ServerMessage::CameraKeyframeRequested { .. }).then_some(())
    });

    org.inbox.clear();
    bob.inbox.clear();
    admin.send(
        &mut w,
        &ClientMessage::DeleteChannel {
            channel_id: backroom,
        },
    );
    // The owner is told, so its app closes the camera; the viewer too.
    org.wait_for(&mut w, &mut [&mut bob, &mut admin], |m| match m {
        ServerMessage::CameraStopped { client_id } if *client_id == org_id => Some(()),
        _ => None,
    });
    bob.wait_for(&mut w, &mut [&mut org, &mut admin], |m| match m {
        ServerMessage::CameraStopped { client_id } if *client_id == org_id => Some(()),
        _ => None,
    });
}
