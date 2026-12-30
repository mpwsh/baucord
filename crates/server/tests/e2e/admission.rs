//! Who gets in, as whom, and who is told why not (spec §3).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use protocol::permissions::{self, ROLE_ADMIN, ROLE_GUEST, ROLE_MEMBER};
use protocol::{
    features, Auth, ClientMessage, InviteDenyReason, InviteInvalidReason, NeedInviteReason,
    RefusedReason, RemovedKind, RestrictionKind, ServerMessage,
};
use server::policy::Restriction;
use transport::DisconnectReason;

use crate::common::{open_channel, test_config, TestClient, World};

#[test]
fn open_mode_admits_anyone_and_assigns_ids() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let a = w.connect("alice");
    let b = w.connect("bob");
    assert_ne!(a.id, 0);
    assert_ne!(a.id, b.id);
    let welcome = a
        .inbox
        .iter()
        .find(|m| matches!(m, ServerMessage::Welcome { .. }))
        .expect("welcome");
    assert!(matches!(
        welcome,
        ServerMessage::Welcome { client_id, user_id: Some(user_id), features }
            if *client_id == a.id
                && *user_id == a.key.user_id()
                && *features == features::SERVER_1_1
    ));
    let (user_id, perms, persistent) = a.session().expect("Session after Welcome");
    assert_eq!(user_id, a.key.user_id());
    assert_eq!(perms, permissions::GUEST_PERMISSIONS);
    assert!(!persistent, "test servers run in memory mode");
}

/// The first test of step B: with auto-reconnect, every blackout
/// produces "the user connects while their old session is still in
/// its idle window". That is a replacement, never `NameInUse`
/// against yourself.
#[test]
fn a_key_login_replaces_its_own_live_session() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut a = w.connect("alice");
    let mut b = w.connect("bob");
    let bob_id = b.id;
    a.wait_for(&mut w, &mut [&mut b], |m| {
        matches!(m, ServerMessage::UserJoined { client_id, .. } if *client_id == bob_id)
            .then_some(())
    });
    let old_id = a.id;

    // A blackout: alice's old connection is never closed; her client
    // reconnects with the same key and the same name.
    let mut a2 = w.connect_with_key("alice", Auth::Key, Arc::clone(&a.key));
    assert_ne!(a2.id, old_id);
    assert_eq!(a2.session().map(|s| s.0), Some(a.key.user_id()));

    // The old session is told it was replaced, then closed.
    a.wait_for(&mut w, &mut [&mut a2, &mut b], |m| {
        matches!(
            m,
            ServerMessage::Removed {
                kind: RemovedKind::Replaced,
                ..
            }
        )
        .then_some(())
    });
    a.wait_closed(&mut w, &mut [&mut a2, &mut b]);

    // Bob saw the old alice leave and the new one arrive; the roster
    // holds one alice.
    assert!(b.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::UserLeft { client_id } if *client_id == old_id
    )));
    assert!(b.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::UserJoined { client_id, username, .. }
            if *client_id == a2.id && username == "alice"
    )));
    let user = a2.key.user_id();
    let sessions = w
        .server()
        .clients()
        .into_iter()
        .filter(|c| w.server().user_of(*c) == Some(user))
        .count();
    assert_eq!(sessions, 1);
}

#[test]
fn a_1_0_client_is_refused_with_bad_hello() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut c = w.open();
    c.hello_legacy(&mut w, "oldtimer", Some("hunter2"));
    let reason = c.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::Refused { reason } => Some(reason.clone()),
        _ => None,
    });
    assert_eq!(reason, RefusedReason::BadHello);
}

/// The 1.5 floor: one bit short is too old, and what is above the floor
/// is a capability a peer may decline (the gateway does).
#[test]
fn an_app_below_the_floor_is_told_to_update() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut verdict = |features: u64| {
        let mut c = w.open();
        c.features = features;
        let code = w.guest_code.clone();
        c.hello(&mut w, "someone", Auth::Invite { code });
        c.wait_for(&mut w, &mut [], |m| match m {
            ServerMessage::Refused { reason } => Some(Err(reason.clone())),
            ServerMessage::Welcome { .. } => Some(Ok(())),
            _ => None,
        })
    };
    assert_eq!(
        verdict(features::CLIENT_1_1 & !features::RECORDING),
        Err(RefusedReason::BadHello)
    );
    assert_eq!(verdict(features::FLOOR), Ok(()));
}

#[test]
fn an_unknown_key_needs_an_invite_and_that_does_not_count_as_a_failure() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    for _ in 0..8 {
        let err = w
            .try_connect("newcomer", Auth::Key)
            .expect_err("unknown key");
        assert_eq!(
            err,
            RefusedReason::NeedInvite {
                why: NeedInviteReason::UnknownKey
            }
        );
    }
}

#[test]
fn an_invite_admits_once_and_the_key_logs_in_from_then_on() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let code = w.invite(ROLE_GUEST);
    let a = w.connect_as("alice", Auth::Invite { code: code.clone() });
    let (user_id, perms, _) = a.session().expect("session");
    assert_eq!(
        user_id,
        a.key.user_id(),
        "user id is the founding key's hash"
    );
    assert_eq!(perms, permissions::GUEST_PERMISSIONS);
    assert_eq!(w.server().policy().invites[&code].uses, 1);
    assert_eq!(
        w.server().policy().users[&user_id].invited_with.as_deref(),
        Some(code.as_str())
    );

    let key = Arc::clone(&a.key);
    a.leave(&mut w);

    // Next visit: the key is the login, no code needed.
    let again = w.connect_with_key("alice", Auth::Key, Arc::clone(&key));
    assert_eq!(again.session().map(|s| s.0), Some(user_id));

    // A code sent anyway by a known key burns no use.
    again.leave(&mut w);
    let _third = w.connect_with_key("alice", Auth::Invite { code: code.clone() }, key);
    assert_eq!(w.server().policy().invites[&code].uses, 1);
}

#[test]
fn invalid_codes_say_which_and_count_toward_the_rate_limit() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let good = w.invite(ROLE_GUEST);

    // Mallory keeps one address and rotates ports, as a real attacker
    // (or a NAT) would.
    let mut mallory_port = 7000u16;
    let mut mallory = |w: &mut World, code: &str| {
        let addr: SocketAddr = format!("10.0.0.99:{mallory_port}").parse().expect("addr");
        mallory_port += 1;
        w.try_connect_from(
            addr,
            "mallory",
            Auth::Invite {
                code: code.to_string(),
            },
            None,
        )
        .err()
    };
    let invalid = |why| Some(RefusedReason::InviteInvalid { why });

    assert_eq!(
        mallory(&mut w, "ABCDEFGHJKMN"),
        invalid(InviteInvalidReason::Unknown)
    );
    assert_eq!(
        mallory(&mut w, "not a code"),
        invalid(InviteInvalidReason::Unknown)
    );

    // Alice, elsewhere, gets in fine.
    let alice = w.connect_as("alice", Auth::Invite { code: good.clone() });
    assert!(alice.session().is_some());

    // Five failures from one address within a minute, then even the
    // right code is refused as rate-limited.
    for _ in 0..3 {
        assert_eq!(
            mallory(&mut w, "ABCDEFGHJKMN"),
            invalid(InviteInvalidReason::Unknown)
        );
    }
    assert_eq!(mallory(&mut w, &good), Some(RefusedReason::RateLimited));
    // Rate-limited refusals do not extend the ban; after the window it
    // lifts.
    w.settle(&mut [], Duration::from_secs(61));
    assert_eq!(mallory(&mut w, &good), None);
}

#[test]
fn expired_exhausted_and_revoked_codes_are_told_apart() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let invalid = |why| RefusedReason::InviteInvalid { why };

    // Expiry rides on the tick's clock: run it forward.
    let (short, _) = w
        .server()
        .mint_invite(None, ROLE_GUEST, Some(60 * 60 * 1000), None)
        .expect("invite");
    w.advance_wall(Duration::from_hours(2));
    assert_eq!(
        w.try_connect("late", Auth::Invite { code: short })
            .unwrap_err(),
        invalid(InviteInvalidReason::Expired)
    );

    let (once, _) = w
        .server()
        .mint_invite(None, ROLE_GUEST, None, Some(1))
        .expect("invite");
    let _first = w.connect_as("first", Auth::Invite { code: once.clone() });
    assert_eq!(
        w.try_connect("second", Auth::Invite { code: once })
            .unwrap_err(),
        invalid(InviteInvalidReason::Exhausted)
    );

    let revoked = w.invite(ROLE_GUEST);
    assert!(w.server().revoke_invite(&revoked, None));
    assert_eq!(
        w.try_connect("nope", Auth::Invite { code: revoked })
            .unwrap_err(),
        invalid(InviteInvalidReason::Revoked)
    );

    // Codes are read out loud: case and separators do not matter.
    let code = w.invite(ROLE_GUEST);
    let spoken = format!(
        "{}-{} {}",
        code[..4].to_ascii_lowercase(),
        &code[4..8],
        code[8..].to_ascii_lowercase()
    );
    assert!(w
        .try_connect("spoken", Auth::Invite { code: spoken })
        .is_ok());
}

#[test]
fn the_bootstrap_code_makes_the_first_admin_exactly_once() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    assert!(!w.server().policy().has_admin());
    let code = w.bootstrap_code();
    let admin = w.connect_as("mpw", Auth::Invite { code: code.clone() });
    let (_, perms, _) = admin.session().expect("session");
    assert!(permissions::has(perms, permissions::ADMIN));
    assert!(w.server().policy().has_admin());
    assert!(w.server().bootstrap_invite().is_none(), "one shot");
    assert_eq!(
        w.try_connect("impostor", Auth::Invite { code })
            .unwrap_err(),
        RefusedReason::InviteInvalid {
            why: InviteInvalidReason::Exhausted
        }
    );
}

#[test]
fn online_duplicate_names_are_refused_case_insensitively() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let _alice = w.connect("alice");
    let code = w.guest_code.clone();
    assert_eq!(
        w.try_connect("ALICE", Auth::Invite { code: code.clone() })
            .unwrap_err(),
        RefusedReason::NameInUse
    );
    assert!(w.try_connect("alice2", Auth::Invite { code }).is_ok());
}

#[test]
fn a_guest_cannot_take_an_offline_members_name() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let member_code = w.invite(ROLE_MEMBER);
    let alice = w.connect_as(
        "Alice",
        Auth::Invite {
            code: member_code.clone(),
        },
    );
    let key = Arc::clone(&alice.key);
    alice.leave(&mut w);
    assert!(w.server().clients().is_empty(), "alice's session is gone");

    let guest_code = w.guest_code.clone();
    assert_eq!(
        w.try_connect("alice", Auth::Invite { code: guest_code })
            .unwrap_err(),
        RefusedReason::NameInUse
    );
    // Another member may; the rule is against guests impersonating.
    let other = w.connect_as("alice", Auth::Invite { code: member_code });
    other.leave(&mut w);
    // And Alice herself, of course — under a new name too: the name of
    // record follows the Hello.
    let back = w.connect_with_key("Alice again", Auth::Key, key);
    let user = back.session().expect("session").0;
    assert_eq!(w.server().policy().users[&user].name, "Alice again");
}

#[test]
fn a_ban_removes_the_session_and_refuses_the_key_until_it_lifts() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut a = w.connect("alice");
    let mut b = w.connect("bob");
    let user_id = a.key.user_id();
    let until = w.server().clock().wall_ms(w.net.now()) + 60 * 60 * 1000;
    w.server().restrict(
        Restriction {
            id: 0,
            user_id: Some(user_id),
            key_hash: Some(user_id),
            ip: None,
            kind: RestrictionKind::Server,
            until: Some(until),
            reason: "spam".to_string(),
            by: None,
            created_at: 0,
        },
        "mpw",
    );
    a.wait_for(&mut w, &mut [&mut b], |m| match m {
        ServerMessage::Removed {
            kind: RemovedKind::Banned { until: got },
            reason,
            by,
        } if *got == Some(until) && reason == "spam" && by == "mpw" => Some(()),
        _ => None,
    });
    let old_id = a.id;
    b.wait_for(&mut w, &mut [&mut a], |m| {
        matches!(m, ServerMessage::UserLeft { client_id } if *client_id == old_id).then_some(())
    });

    // The key is refused with the reason, whatever name or code it tries.
    let key = Arc::clone(&a.key);
    let guest_code = w.guest_code.clone();
    assert_eq!(
        w.try_connect_with_key(
            "innocent",
            Auth::Invite { code: guest_code },
            Arc::clone(&key)
        )
        .unwrap_err(),
        RefusedReason::Banned {
            until: Some(until),
            reason: "spam".to_string()
        }
    );
    // After `until`, the key is a login again.
    w.advance_wall(Duration::from_hours(2));
    assert!(w.try_connect_with_key("alice", Auth::Key, key).is_ok());
}

#[test]
fn a_retired_key_needs_a_relink_even_with_a_code() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let a = w.connect("alice");
    let key = Arc::clone(&a.key);
    a.leave(&mut w);
    assert!(w.server().unlink_key(&key.user_id()));
    let need = RefusedReason::NeedInvite {
        why: NeedInviteReason::KeyRetired,
    };
    assert_eq!(
        w.try_connect_with_key("alice", Auth::Key, Arc::clone(&key))
            .unwrap_err(),
        need
    );
    let code = w.guest_code.clone();
    assert_eq!(
        w.try_connect_with_key("alice", Auth::Invite { code }, key)
            .unwrap_err(),
        need
    );
}

#[test]
fn members_mint_guest_codes_and_admins_choose() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let create = |grants_role, expires_secs| ClientMessage::CreateInvite {
        grants_role,
        expires_secs,
        max_uses: Some(1),
    };
    let answer = |c: &mut TestClient, w: &mut World| {
        c.wait_for(w, &mut [], |m| match m {
            ServerMessage::InviteCreated {
                code,
                grants_role,
                expires_at,
                max_uses,
            } => Some(Ok((code.clone(), *grants_role, *expires_at, *max_uses))),
            ServerMessage::InviteDenied { reason } => Some(Err(*reason)),
            _ => None,
        })
    };

    let mut guest = w.connect("guest");
    guest.send(&mut w, &create(None, None));
    assert_eq!(
        answer(&mut guest, &mut w),
        Err(InviteDenyReason::NoPermission)
    );

    let member_code = w.invite(ROLE_MEMBER);
    let mut member = w.connect_as("member", Auth::Invite { code: member_code });
    member.send(&mut w, &create(None, Some(7 * 24 * 3600)));
    let (code, role, expires_at, max_uses) = answer(&mut member, &mut w).expect("guest code");
    assert_eq!(role, ROLE_GUEST);
    assert_eq!(max_uses, Some(1));
    let now = w.server().clock().wall_ms(w.net.now());
    assert!(
        expires_at.expect("expiry") <= now + 24 * 60 * 60 * 1000 + 1000,
        "a member's code is clamped to the default expiry"
    );
    assert!(w.try_connect("via member", Auth::Invite { code }).is_ok());
    member.inbox.clear();
    member.send(&mut w, &create(Some(ROLE_MEMBER), None));
    assert_eq!(
        answer(&mut member, &mut w),
        Err(InviteDenyReason::NoPermission)
    );

    let boot = w.bootstrap_code();
    let mut admin = w.connect_as("admin", Auth::Invite { code: boot });
    admin.send(&mut w, &create(Some(ROLE_MEMBER), Some(7 * 24 * 3600)));
    let (code, role, expires_at, _) = answer(&mut admin, &mut w).expect("member code");
    assert_eq!(role, ROLE_MEMBER);
    assert!(expires_at.expect("expiry") > now + 6 * 24 * 60 * 60 * 1000);
    let newbie = w.connect_as("newbie", Auth::Invite { code });
    assert_eq!(
        newbie.session().expect("session").1,
        permissions::MEMBER_PERMISSIONS
    );
    admin.inbox.clear();
    admin.send(&mut w, &create(Some(ROLE_ADMIN), None));
    assert_eq!(
        answer(&mut admin, &mut w),
        Err(InviteDenyReason::RoleNotAllowed)
    );
}

#[test]
fn a_refused_connection_is_closed_after_the_verdict() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut c = w.open();
    c.hello(
        &mut w,
        "x",
        Auth::Invite {
            code: "ABCDEFGHJKMN".to_string(),
        },
    );
    c.wait_closed(&mut w, &mut []);
    assert!(matches!(
        c.disconnected(),
        Some(DisconnectReason::ApplicationClosed { .. })
    ));
    assert!(c
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::Refused { .. })));
    assert!(!c
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::Init { .. })));
}

/// A full server still shakes hands, and says why it refuses. The
/// transport used to count the unadmitted against `max_clients` too,
/// so the next connection was refused before it could say Hello and
/// `ServerFull` reached nobody.
#[test]
fn server_full_is_refused_at_hello() {
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.network.max_clients = 1;
    let mut w = World::new(config);
    let _a = w.connect("alice");
    let code = w.guest_code.clone();
    assert_eq!(
        w.try_connect("bob", Auth::Invite { code }).unwrap_err(),
        RefusedReason::ServerFull
    );
}

/// The seat a user holds is theirs: back after a blackout, with the
/// old session still on the server's books, their new connection
/// replaces it even on a full server.
#[test]
fn a_returning_user_replaces_their_session_on_a_full_server() {
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.network.max_clients = 1;
    let mut w = World::new(config);
    let mut old = w.connect("alice");
    let key = Arc::clone(&old.key);
    let mut new = w
        .try_connect_with_key("alice", Auth::Key, key)
        .expect("the same user gets back in");
    assert_ne!(new.id, old.id);
    old.wait_for(&mut w, &mut [&mut new], |m| {
        matches!(
            m,
            ServerMessage::Removed {
                kind: RemovedKind::Replaced,
                ..
            }
        )
        .then_some(())
    });
}

/// One address opening connections in a loop, never saying Hello: it
/// holds its share of the waiting room and no more, and someone else
/// still gets in (plan SEC-2).
#[test]
fn one_address_cannot_fill_the_waiting_room() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut hostile: Vec<TestClient> = (0..30u16)
        .map(|i| {
            let from: SocketAddr = format!("10.9.9.9:{}", 7000 + i).parse().expect("addr");
            w.open_attempt_from(from)
        })
        .collect();
    {
        let mut refs: Vec<&mut TestClient> = hostile.iter_mut().collect();
        w.settle(&mut refs, Duration::from_secs(1));
    }
    let connected = hostile
        .iter()
        .filter(|c| w.net.driver(c.node).is_connected(c.peer))
        .count();
    assert_eq!(connected, 8, "its share of the room, the rest refused");

    let alice = w.connect("alice");
    assert_ne!(alice.id, 0);
}

#[test]
fn a_silent_connection_is_closed_without_hello() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut c = w.open();
    w.settle(&mut [&mut c], Duration::from_secs(12));
    assert!(
        c.disconnected().is_some(),
        "a connection that never says Hello must be closed"
    );
    assert!(c.inbox.is_empty());
}

#[test]
fn a_non_hello_first_message_is_refused() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut c = w.open();
    c.send(&mut w, &ClientMessage::Chat("hi".to_string()));
    let reason = c.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::Refused { reason } => Some(reason.clone()),
        _ => None,
    });
    assert_eq!(reason, RefusedReason::BadHello);
}

#[test]
fn shutdown_closes_every_session_with_the_restart_reason() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut a = w.connect("alice");
    let mut b = w.connect("bob");
    let now = w.net.now();
    w.server().shutdown(now, "server restarting");
    a.wait_closed(&mut w, &mut [&mut b]);
    b.wait_closed(&mut w, &mut [&mut a]);
    for c in [&a, &b] {
        assert!(
            matches!(
                c.disconnected(),
                Some(DisconnectReason::ApplicationClosed { reason, .. }) if reason == "server restarting"
            ),
            "{:?}",
            c.disconnected()
        );
    }
}
