//! Direct messages (spec §6).

use std::sync::Arc;
use std::time::Duration;

use protocol::permissions::ROLE_MEMBER;
use protocol::{
    AdminCommand, AdminTarget, Auth, ClientMessage, ConvRef, DmFailReason, RestrictionKind,
    ServerMessage, UserId,
};
use transport::ClientKey;

use crate::common::{
    open_channel, persistent_config, post_file, test_config, wait_for_rows, TempDir, TestClient,
    World,
};

pub fn dm(client: &mut TestClient, w: &mut World, to: UserId, text: &str, client_ref: u32) {
    client.send(
        w,
        &ClientMessage::DirectMessage {
            to,
            text: text.to_string(),
            client_ref,
        },
    );
}

/// The sender's verdict for `client_ref`: the message id, or why not.
pub fn dm_verdict(
    client: &mut TestClient,
    w: &mut World,
    others: &mut [&mut TestClient],
    client_ref: u32,
) -> Result<u64, protocol::DmFailReason> {
    client.wait_for(w, others, |m| match m {
        ServerMessage::MessageAck {
            client_ref: r,
            msg_id,
        } if *r == client_ref => Some(Ok(*msg_id)),
        ServerMessage::MessageFailed {
            client_ref: r,
            reason,
        } if *r == client_ref => Some(Err(*reason)),
        _ => None,
    })
}

#[test]
fn members_dm_each_other_live_and_guests_are_refused() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let mut carol = w.connect("carol");
    let alice_user = alice.key.user_id();
    let bob_user = bob.key.user_id();
    let carol_user = carol.key.user_id();

    dm(&mut alice, &mut w, bob_user, "psst", 7);
    let got = bob.wait_for(&mut w, &mut [&mut alice, &mut carol], |m| match m {
        ServerMessage::Direct { from, msg } if *from == alice_user => Some(msg.clone()),
        _ => None,
    });
    assert_eq!(got.text, "psst");
    assert_eq!(got.client_id, alice.id);
    let id = dm_verdict(&mut alice, &mut w, &mut [&mut bob, &mut carol], 7).expect("acked");
    assert_eq!(id, got.id);
    // Nobody else saw it.
    assert!(!carol
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::Direct { .. })));

    // Guests neither send nor receive.
    dm(&mut carol, &mut w, alice_user, "hi?", 1);
    assert_eq!(
        dm_verdict(&mut carol, &mut w, &mut [&mut alice, &mut bob], 1),
        Err(protocol::DmFailReason::NoPermission)
    );
    dm(&mut alice, &mut w, carol_user, "hi!", 8);
    assert_eq!(
        dm_verdict(&mut alice, &mut w, &mut [&mut bob, &mut carol], 8),
        Err(protocol::DmFailReason::NoPermission)
    );
}

#[test]
fn a_dm_to_someone_offline_fails_without_a_store() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let bob = w.connect_member("bob");
    let bob_user = bob.key.user_id();
    bob.leave(&mut w);
    w.settle(&mut [&mut alice], Duration::from_secs(1));
    dm(&mut alice, &mut w, bob_user, "anyone?", 3);
    assert_eq!(
        dm_verdict(&mut alice, &mut w, &mut [], 3),
        Err(protocol::DmFailReason::Offline)
    );
}

#[test]
fn a_dm_restriction_refuses_the_sender() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let alice_user = alice.key.user_id();
    admin.admin_ok(
        &mut w,
        &mut [&mut alice, &mut bob],
        AdminCommand::Restrict {
            target: AdminTarget::User(alice_user),
            kind: RestrictionKind::Dm,
            duration_secs: None,
            reason: "no dms".to_string(),
        },
    );
    dm(&mut alice, &mut w, bob.key.user_id(), "still?", 2);
    assert_eq!(
        dm_verdict(&mut alice, &mut w, &mut [&mut admin, &mut bob], 2),
        Err(protocol::DmFailReason::NoPermission)
    );
    assert!(alice.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::Restricted {
            kind: RestrictionKind::Dm,
            ..
        }
    )));
}

#[test]
fn dms_are_stored_first_wait_for_the_offline_and_count_unread() {
    let dir = TempDir::new("dms");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect_member("alice");
    let bob_key = Arc::new(ClientKey::generate());
    let code = w.invite(ROLE_MEMBER);
    let mut bob = w.connect_with_key("bob", Auth::Invite { code }, Arc::clone(&bob_key));
    let alice_user = alice.key.user_id();
    let bob_user = bob_key.user_id();

    // Online: stored, then acked and delivered in the same tick.
    dm(&mut alice, &mut w, bob_user, "one", 1);
    let first = dm_verdict(&mut alice, &mut w, &mut [&mut bob], 1).expect("stored");
    bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::Direct { from, msg } if *from == alice_user && msg.id == first => Some(()),
        _ => None,
    });

    // Offline: stored and acked; nobody to deliver to right now.
    bob.leave(&mut w);
    w.settle(&mut [&mut alice], Duration::from_secs(1));
    dm(&mut alice, &mut w, bob_user, "two", 2);
    let second = dm_verdict(&mut alice, &mut w, &mut [], 2).expect("stored while offline");
    assert!(second > first);
    wait_for_rows(&mut w);

    // Back: the conversation list says two unread from alice, the
    // page has both, and a read mark clears the count.
    let mut bob = w.connect_with_key("bob", Auth::Key, Arc::clone(&bob_key));
    let list = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::Conversations { dms } => Some(dms.clone()),
        _ => None,
    });
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].user_id, alice_user);
    assert_eq!(list[0].name, "alice");
    assert_eq!(list[0].unread, 2);
    assert_eq!(list[0].last_msg_id, second);
    // Then the inbox's line for it: alice's newest, not ours.
    let previews = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::ConversationPreviews { previews } => Some(previews.clone()),
        _ => None,
    });
    assert_eq!(previews.len(), 1);
    assert_eq!(previews[0].user_id, alice_user);
    assert_eq!(previews[0].text, "two");
    assert!(!previews[0].mine);
    bob.send(
        &mut w,
        &ClientMessage::FetchHistory {
            conv: ConvRef::Dm(alice_user),
            before: None,
            limit: 50,
        },
    );
    let page = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::History {
            conv: ConvRef::Dm(other),
            messages,
            ..
        } if *other == alice_user => Some(messages.clone()),
        _ => None,
    });
    let texts: Vec<&str> = page.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["one", "two"]);
    bob.send(
        &mut w,
        &ClientMessage::MarkRead {
            conv: ConvRef::Dm(alice_user),
            msg_id: second,
        },
    );
    w.settle(&mut [&mut alice, &mut bob], Duration::from_millis(500));
    wait_for_rows(&mut w);
    bob.leave(&mut w);
    let mut bob = w.connect_with_key("bob", Auth::Key, bob_key);
    let list = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::Conversations { dms } => Some(dms.clone()),
        _ => None,
    });
    assert_eq!(list[0].unread, 0);
}

#[test]
fn a_stalled_store_fails_a_dm_within_the_deadline() {
    let dir = TempDir::new("dm-stall");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let stalled = w.server().persistence().stall();
    std::thread::sleep(Duration::from_millis(50));
    dm(&mut alice, &mut w, bob.key.user_id(), "hello?", 4);
    assert_eq!(
        dm_verdict(&mut alice, &mut w, &mut [&mut bob], 4),
        Err(protocol::DmFailReason::Store)
    );
    // Nothing was delivered: stored first, or not at all.
    assert!(!bob
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::Direct { .. })));
    drop(stalled);
}

/// A file sent as a DM takes a reference when it is sent. A store that
/// does not answer fails the DM — and the reference goes back: it used
/// to stay, and a file with a count above zero is never deleted.
#[test]
fn a_file_dm_that_was_not_stored_gives_its_reference_back_once_the_store_says_so() {
    let dir = TempDir::new("dm-file-stall");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let bob_user = bob.key.user_id();
    let (_, blob) = post_file(
        &mut alice,
        &mut w,
        &mut [&mut bob],
        30,
        "notes.txt",
        "text/plain",
        b"the same file, twice",
        ConvRef::General,
    )
    .expect("posted in the room");
    let refs = |w: &mut World| w.server().policy().blobs.get(&blob).map(|b| b.refs);
    assert_eq!(refs(&mut w), Some(1));

    let send_as_dm = |alice: &mut TestClient, w: &mut World, bob: &mut TestClient, client_ref| {
        alice.send(
            w,
            &ClientMessage::SendFile {
                conv: ConvRef::Dm(bob_user),
                blob_id: blob,
                client_ref,
            },
        );
        alice.wait_for(w, &mut [bob], |m| match m {
            ServerMessage::MessageAck { client_ref: r, .. } if *r == client_ref => Some(Ok(())),
            ServerMessage::MessageFailed {
                client_ref: r,
                reason,
            } if *r == client_ref => Some(Err(*reason)),
            _ => None,
        })
    };

    let stalled = w.server().persistence().stall();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        send_as_dm(&mut alice, &mut w, &mut bob, 71),
        Err(DmFailReason::Store)
    );
    // A timeout does not say whether it was stored: the reference stays
    // until the store says what points at the file — given back at once, a DM written after all could lose
    // its file to the prune.
    assert_eq!(refs(&mut w), Some(2), "kept while unknown");
    drop(stalled);
    w.wait_real(
        &mut [&mut alice, &mut bob],
        "the recount never came",
        |w, _| (refs(w) == Some(1)).then_some(()),
    );

    assert_eq!(send_as_dm(&mut alice, &mut w, &mut bob, 72), Ok(()));
    assert_eq!(refs(&mut w), Some(2), "the room's post and the DM");
}
