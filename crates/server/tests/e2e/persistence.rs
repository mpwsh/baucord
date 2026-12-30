//! What a restart keeps, and what a stalled disk may not touch (spec §1).

use std::sync::Arc;
use std::time::Duration;

use protocol::permissions::{self, ROLE_MEMBER};
use protocol::{Auth, ClientMessage, Lane, ServerMessage};
use transport::ClientKey;

use crate::common::{
    open_channel, persistent_config, poll_real, test_config, wait_for_rows, TempDir, World,
};
use crate::db::stored_message_count;

#[test]
fn policy_survives_a_restart_with_persistence_on() {
    let dir = TempDir::new("policy");
    let key = Arc::new(ClientKey::generate());
    let user_id = key.user_id();
    {
        let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
        let code = w.invite(ROLE_MEMBER);
        let a = w.connect_with_key("alice", Auth::Invite { code }, Arc::clone(&key));
        assert!(a.session().expect("session").2, "persistent: true");
        wait_for_rows(&mut w);
    }
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    assert_eq!(w.server().policy().users[&user_id].name, "alice");
    let again = w.connect_with_key("alice", Auth::Key, key);
    let (id, perms, persistent) = again.session().expect("session");
    assert_eq!(id, user_id);
    assert_eq!(perms, permissions::MEMBER_PERMISSIONS);
    assert!(persistent);
}

/// The persistence thread stalls — a slow disk — and nothing on the
/// media or delivery path notices: voice is relayed, every chat is
/// delivered, and the inserts that did not fit the queue are dropped
/// and counted rather than waited for. Once the disk is back, what was
/// queued lands.
#[test]
fn a_stalled_persistence_thread_never_touches_the_media_path() {
    let dir = TempDir::new("stall");
    let mut config = persistent_config(vec![open_channel("Lobby", true)], &dir);
    // A short queue so the overflow shows with a handful of messages.
    config.persistence.write_queue = 8;
    let mut w = World::new(config);
    let mut a = w.connect("alice");
    let mut b = w.connect("bob");
    // Let the admission rows land first, so the queue holds chats only
    // and no write is in flight when the disk stalls: the queue is
    // empty *and* the written count sat still for a moment.
    let mut written_before = w.server().persistence().stats().written;
    poll_real("admission rows never landed", || {
        std::thread::sleep(Duration::from_millis(20));
        let stats = w.server().persistence().stats();
        let quiet = stats.queued == 0 && stats.written == written_before;
        written_before = stats.written;
        quiet.then_some(())
    });

    // The disk stalls. The thread is real; give it a moment to park.
    let stalled = w.server().persistence().stall();
    std::thread::sleep(Duration::from_millis(50));
    let at_stall = w.server().persistence().stats();

    // 20 chats: what the queue has room for is queued, the rest is
    // dropped and counted — every one of them still delivered. (Other
    // writes may ride along; the chats' own share is the delta.)
    for i in 0..20 {
        a.send(&mut w, &ClientMessage::Chat(format!("m{i}")));
    }
    for i in 0..20 {
        let wanted = format!("m{i}");
        b.wait_for(&mut w, &mut [&mut a], |m| {
            matches!(m, ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == wanted).then_some(())
        });
    }
    let stats = w.server().persistence().stats();
    let attempted = u64::try_from(stats.queued - at_stall.queued).unwrap_or(0)
        + (stats.dropped_writes - at_stall.dropped_writes);
    assert!(attempted >= 20, "{stats}");
    assert_eq!(stats.queued, 8, "the queue is full: {stats}");
    assert!(stats.dropped_writes >= 12, "{stats}");
    assert_eq!(stats.written, written_before, "{stats}");

    // Voice keeps flowing while the disk is stuck.
    let mut got_b = 0u32;
    for seq in 0..50u32 {
        let pkt = protocol::pack_voice(seq, seq * 20, &[0xAB; 60]).expect("voice");
        let now = w.net.now();
        w.net
            .driver(a.node)
            .send(now, a.peer, Lane::Voice, &pkt)
            .expect("send voice");
        w.settle(&mut [&mut a, &mut b], Duration::from_millis(20));
        while w.net.driver(b.node).recv(b.peer, Lane::Voice).is_some() {
            got_b += 1;
        }
    }
    w.settle(&mut [&mut a, &mut b], Duration::from_secs(1));
    while w.net.driver(b.node).recv(b.peer, Lane::Voice).is_some() {
        got_b += 1;
    }
    assert_eq!(got_b, 50, "voice must not wait for the disk");

    // The disk comes back: what was queued lands, what was dropped is
    // gone for good.
    let queued = u64::try_from(w.server().persistence().stats().queued).unwrap_or(0);
    drop(stalled);
    poll_real("queued writes never landed", || {
        let written = w.server().persistence().stats().written;
        (written >= written_before + queued).then_some(())
    });
    drop(w);
    let stored = stored_message_count(&dir);
    assert!((1..=8).contains(&stored), "{stored} messages stored");
}

/// Message ids are rebased on the database's watermark at startup, so
/// history stays uniquely keyed across restarts.
#[test]
fn message_ids_continue_across_restarts_with_persistence_on() {
    let dir = TempDir::new("restart");
    let key = Arc::new(ClientKey::generate());
    let last_id = {
        let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
        let code = w.guest_code.clone();
        let mut a = w.connect_with_key("alice", Auth::Invite { code }, Arc::clone(&key));
        let mut last = 0;
        for i in 0..3 {
            a.send(&mut w, &ClientMessage::Chat(format!("first run {i}")));
            last = a.wait_for(&mut w, &mut [], |m| match m {
                ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. }
                    if c.text == format!("first run {i}") =>
                {
                    Some(c.id)
                }
                _ => None,
            });
        }
        poll_real("writes never landed", || {
            (stored_message_count(&dir) >= 3).then_some(())
        });
        last
    };
    assert_eq!(stored_message_count(&dir), 3);

    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    // The key is known now: it is the login.
    let mut a = w.connect_with_key("alice", Auth::Key, key);
    a.send(&mut w, &ClientMessage::Chat("second run".to_string()));
    let id = a.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. }
            if c.text == "second run" =>
        {
            Some(c.id)
        }
        _ => None,
    });
    assert_eq!(id, last_id + 1, "ids continue after a restart");
}

/// With persistence off, chat is live only: no database is created.
#[test]
fn persistence_off_writes_nothing_to_disk() {
    let dir = TempDir::new("off");
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.persistence.path = dir.join("baucord.db").to_string_lossy().into_owned();
    let mut w = World::new(config);
    let mut a = w.connect("alice");
    a.send(&mut w, &ClientMessage::Chat("hello".to_string()));
    a.wait_for(&mut w, &mut [], |m| {
        matches!(m, ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == "hello").then_some(())
    });
    let stats = w.server().persistence().stats();
    assert!(!stats.persistent);
    assert_eq!(stats.dropped_writes, 0);
    drop(w);
    assert!(
        !dir.join("baucord.db").exists(),
        "memory mode must not create a database"
    );
}
