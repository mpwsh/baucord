//! Chat, its replay and paging, and progress (spec §6, §9).

use std::time::Duration;

use protocol::{AdminCommand, ClientMessage, ConvRef, ServerMessage};

use crate::common::{open_channel, persistent_config, test_config, wait_for_rows, TempDir, World};
use crate::profiles::{profile_verdict, set_profile};

#[test]
fn history_replays_on_join_and_pages_back_through_the_store() {
    let dir = TempDir::new("history");
    let mut config = persistent_config(vec![open_channel("Lobby", true)], &dir);
    config.persistence.history.replay = 5;
    let mut w = World::new(config);
    let mut alice = w.connect("alice");
    for i in 0..12 {
        alice.send(&mut w, &ClientMessage::Chat(format!("line {i}")));
        alice.wait_for(&mut w, &mut [], |m| match m {
            ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. }
                if c.text == format!("line {i}") =>
            {
                Some(())
            }
            _ => None,
        });
    }

    // The newcomer gets the last five, oldest first, with the author's
    // name — and a `more` that leads further back.
    let mut bob = w.connect("bob");
    let (page, more) = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::History {
            conv: ConvRef::General,
            messages,
            more,
        } => Some((messages.clone(), *more)),
        _ => None,
    });
    assert_eq!(page.len(), 5);
    assert_eq!(page[0].text, "line 7");
    assert_eq!(page[4].text, "line 11");
    assert_eq!(page[0].name, "alice");
    assert!(page.iter().all(|m| m.user_id == alice.key.user_id()));
    assert!(more);

    // Paging back: the ring covers the rest of the session.
    bob.inbox.clear();
    bob.send(
        &mut w,
        &ClientMessage::FetchHistory {
            conv: ConvRef::General,
            before: Some(page[0].id),
            limit: 4,
        },
    );
    let older = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::History { messages, .. } => Some(messages.clone()),
        _ => None,
    });
    assert_eq!(
        older.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        ["line 3", "line 4", "line 5", "line 6"]
    );

    // After a restart the ring is primed from the database.
    wait_for_rows(&mut w);
    drop(w);
    let mut config = persistent_config(vec![open_channel("Lobby", true)], &dir);
    config.persistence.history.replay = 3;
    let mut w = World::new(config);
    let mut carol = w.connect("carol");
    let (page, more) = carol.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::History { messages, more, .. } => Some((messages.clone(), *more)),
        _ => None,
    });
    assert_eq!(
        page.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        ["line 9", "line 10", "line 11"]
    );
    assert!(more);
}

#[test]
fn a_stalled_store_answers_history_with_a_retry_hint() {
    let dir = TempDir::new("history-stall");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect("alice");
    let stalled = w.server().persistence().stall();
    std::thread::sleep(Duration::from_millis(50));
    // A page the ring cannot answer: before the oldest id there is.
    alice.send(
        &mut w,
        &ClientMessage::FetchHistory {
            conv: ConvRef::General,
            before: Some(1),
            limit: 10,
        },
    );
    let retry = alice.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::HistoryUnavailable { retry_secs, .. } => Some(*retry_secs),
        _ => None,
    });
    assert!(retry > 0);
    drop(stalled);
}

#[test]
fn authors_edit_and_delete_their_own_recent_messages() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    alice.send(&mut w, &ClientMessage::Chat("typo".to_string()));
    let id = alice.wait_for(&mut w, &mut [&mut bob, &mut admin], |m| match m {
        ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == "typo" => {
            Some(c.id)
        }
        _ => None,
    });

    // Bob cannot edit alice's message; alice can.
    bob.send(
        &mut w,
        &ClientMessage::EditMessage {
            msg_id: id,
            text: "hijack".to_string(),
        },
    );
    alice.send(
        &mut w,
        &ClientMessage::EditMessage {
            msg_id: id,
            text: "fixed".to_string(),
        },
    );
    let text = bob.wait_for(&mut w, &mut [&mut alice, &mut admin], |m| match m {
        ServerMessage::MessageEdited { msg_id, text } if *msg_id == id => Some(text.clone()),
        _ => None,
    });
    assert_eq!(text, "fixed");
    assert!(!bob
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::MessageEdited { text, .. } if text == "hijack")));

    // A newcomer sees the edit and the flag.
    let mut carol = w.connect("carol");
    let page = carol.wait_for(
        &mut w,
        &mut [&mut alice, &mut bob, &mut admin],
        |m| match m {
            ServerMessage::History { messages, .. } => Some(messages.clone()),
            _ => None,
        },
    );
    assert_eq!(page[0].text, "fixed");
    assert!(page[0].edited);

    // An admin deletes it for everyone.
    admin.admin_ok(
        &mut w,
        &mut [&mut alice, &mut bob, &mut carol],
        AdminCommand::DeleteMessage { msg_id: id },
    );
    carol.wait_for(&mut w, &mut [&mut alice, &mut bob, &mut admin], |m| {
        matches!(m, ServerMessage::MessageDeleted { msg_id } if *msg_id == id).then_some(())
    });
    let mut dave = w.connect("dave");
    w.settle(&mut [&mut dave], Duration::from_millis(300));
    assert!(dave.inbox.iter().all(|m| match m {
        ServerMessage::History { messages, .. } => messages.iter().all(|x| x.id != id),
        _ => true,
    }));
}

#[test]
fn chat_is_rate_limited_per_session() {
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.limits.chat.burst = 3;
    config.limits.chat.per_secs = 3;
    let mut w = World::new(config);
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    for i in 0..5 {
        alice.send(&mut w, &ClientMessage::Chat(format!("burst {i}")));
    }
    alice.wait_for(&mut w, &mut [&mut bob], |m| {
        matches!(m, ServerMessage::ChatRateLimited { .. }).then_some(())
    });
    w.settle(&mut [&mut alice, &mut bob], Duration::from_millis(500));
    let delivered = bob
        .inbox
        .iter()
        .filter(|m| matches!(m, ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text.starts_with("burst")))
        .count();
    assert_eq!(delivered, 3, "three in the burst, the rest dropped");
    // Tokens come back with time.
    w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(3));
    alice.send(&mut w, &ClientMessage::Chat("later".to_string()));
    bob.wait_for(&mut w, &mut [&mut alice], |m| {
        matches!(m, ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == "later").then_some(())
    });
}

#[test]
fn progress_accrues_by_the_minute_and_levels_up() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    let alice_user = alice.key.user_id();
    // Alice talks (with bob in the room) for two minutes: 6 xp/min.
    for _ in 0..2 {
        alice.send(&mut w, &ClientMessage::Speaking(true));
        w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(61));
    }
    let xp = w
        .server()
        .policy()
        .xp
        .get(&alice_user)
        .copied()
        .unwrap_or(0);
    assert_eq!(xp, 12);
    // Chat earns nothing; a third minute of talking crosses 13 xp.
    alice.send(&mut w, &ClientMessage::Chat("gg".to_string()));
    alice.send(&mut w, &ClientMessage::Speaking(true));
    w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(61));
    let (xp, level) = alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::ProgressUpdate { xp, level } => Some((*xp, *level)),
        _ => None,
    });
    assert_eq!(level, 2);
    assert!(xp >= 13);
    bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UserDetails { user_id, level, .. } if *user_id == alice_user => {
            (*level == 2).then_some(())
        }
        _ => None,
    });
}

#[test]
fn everyone_sees_everyones_progress() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    let alice_id = alice.id;
    let bob_id = bob.id;
    // The newcomer gets the roster's standing (level 1, nothing yet),
    // itself included; the room gets the newcomer's.
    bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UserProgress {
            client_id,
            xp,
            level,
        } if *client_id == alice_id => (*xp == 0 && *level == 1).then_some(()),
        _ => None,
    });
    bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UserProgress { client_id, .. } if *client_id == bob_id => Some(()),
        _ => None,
    });
    alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::UserProgress { client_id, .. } if *client_id == bob_id => Some(()),
        _ => None,
    });
    // A minute of alice talking with bob there: 6 xp, and bob sees it
    // move (no level-up involved).
    alice.send(&mut w, &ClientMessage::Speaking(true));
    w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(61));
    let (xp, level) = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UserProgress {
            client_id,
            xp,
            level,
        } if *client_id == alice_id && *xp > 0 => Some((*xp, *level)),
        _ => None,
    });
    assert_eq!((xp, level), (6, 1));
}

/// Who sent it (1.2): a post from someone in the lobby, whose join
/// nobody saw, comes after an `Authors` naming them, their session and
/// their look; a room member's post needs none. A history page comes
/// after the names and looks of its authors, online or not.
#[test]
fn a_post_from_the_lobby_and_a_history_page_name_their_authors() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_lobby("bob");
    let (bob_id, bob_user) = (bob.id, bob.key.user_id());
    let alice_user = alice.key.user_id();
    set_profile(&mut bob, &mut w, Some(0x0088_CCFF), None);
    profile_verdict(&mut bob, &mut w, &mut [&mut alice]).expect("a readable color");

    bob.send(
        &mut w,
        &ClientMessage::Chat("hi from the lobby".to_string()),
    );
    alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::ChatFrom { msg, .. } if msg.text == "hi from the lobby" => Some(()),
        _ => None,
    });
    let intro = alice
        .inbox
        .iter()
        .position(|m| {
            matches!(m, ServerMessage::Authors { authors }
            if authors.iter().any(|a| a.user_id == bob_user))
        })
        .expect("bob introduced");
    let post = alice
        .inbox
        .iter()
        .position(
            |m| matches!(m, ServerMessage::ChatFrom { msg, .. } if msg.text == "hi from the lobby"),
        )
        .expect("the post");
    assert!(intro < post, "the name comes before the post");
    let ServerMessage::Authors { authors } = &alice.inbox[intro] else {
        unreachable!()
    };
    assert_eq!(authors.len(), 1);
    assert_eq!(authors[0].client_id, Some(bob_id));
    assert_eq!(authors[0].name, "bob");
    assert_eq!(authors[0].profile.name_color, Some(0x0088_CCFF));

    // Alice is in a room: bob was told about her with the join.
    alice.send(&mut w, &ClientMessage::Chat("hello lobby".to_string()));
    bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::ChatFrom { msg, .. } if msg.text == "hello lobby" => Some(()),
        _ => None,
    });
    assert!(
        !bob.inbox
            .iter()
            .any(|m| matches!(m, ServerMessage::Authors { authors }
            if authors.iter().any(|a| a.user_id == alice_user))),
        "a room member needs no introduction"
    );

    // Bob leaves; carol arrives later and reads both posts back.
    bob.leave(&mut w);
    let carol = w.connect_member("carol");
    let carol_user = carol.key.user_id();
    let page = carol
        .inbox
        .iter()
        .position(|m| matches!(m, ServerMessage::History { .. }))
        .expect("the replay");
    let (at, authors) = carol
        .inbox
        .iter()
        .enumerate()
        .find_map(|(i, m)| match m {
            ServerMessage::Authors { authors } => Some((i, authors.clone())),
            _ => None,
        })
        .expect("the page's authors");
    assert!(at < page, "the authors come before the page");
    let bob_look = authors
        .iter()
        .find(|a| a.user_id == bob_user)
        .expect("bob, offline, is named");
    assert_eq!(bob_look.client_id, None);
    assert_eq!(bob_look.name, "bob");
    assert_eq!(bob_look.profile.name_color, Some(0x0088_CCFF));
    assert!(authors.iter().any(|a| a.user_id == alice_user));
    assert!(
        !authors.iter().any(|a| a.user_id == carol_user),
        "never the reader"
    );
}
