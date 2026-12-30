//! Kicks, bans, restrictions, roles, and who may use them (spec §4, §8).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use protocol::permissions::{self, ROLE_ADMIN, ROLE_GUEST, ROLE_MEMBER};
use protocol::{
    AdminCommand, AdminError, AdminOutcome, AdminTarget, Auth, ClientMessage, DenyReason, Lane,
    NeedInviteReason, RefusedReason, RemovedKind, RestrictionKind, ServerMessage, ShareScope,
};
use server::config::ChannelSettings;

use crate::common::{
    open_channel, persistent_config, png_blob, test_config, wait_for_rows, TempDir, TestClient,
    World,
};

#[test]
fn a_kick_forgets_the_device_so_a_new_invite_is_needed() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let member_code = w.invite(ROLE_MEMBER);
    let mut troll = w.connect_as("troll", Auth::Invite { code: member_code });
    let troll_user = troll.key.user_id();

    // By name: the admin types what they see in the roster.
    admin.admin_ok(
        &mut w,
        &mut [&mut troll],
        AdminCommand::Kick {
            target: AdminTarget::Name("TROLL".to_string()),
            reason: "spam".to_string(),
        },
    );
    troll.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::Removed {
            kind: RemovedKind::Kicked,
            reason,
            by,
        } if reason == "spam" && by == "mpw" => Some(()),
        _ => None,
    });
    troll.wait_closed(&mut w, &mut [&mut admin]);

    // Nothing to lift: the device is simply unknown again, and the
    // roles are gone. A fresh code gets them back in — as whatever the
    // code grants.
    assert!(w.server().policy().restrictions.is_empty());
    assert!(w.server().policy().users[&troll_user].roles.is_empty());
    let key = Arc::clone(&troll.key);
    assert_eq!(
        w.try_connect_with_key("troll", Auth::Key, Arc::clone(&key))
            .unwrap_err(),
        RefusedReason::NeedInvite {
            why: NeedInviteReason::UnknownKey
        }
    );
    let code = w.guest_code.clone();
    let back = w.connect_with_key("troll", Auth::Invite { code }, key);
    let (user, perms, _) = back.session().expect("session");
    assert_eq!(user, troll_user, "same key, same user id");
    assert_eq!(perms, permissions::GUEST_PERMISSIONS);
}

#[test]
fn a_ban_blocks_the_key_under_any_name_and_lifts_on_time() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let alice_user = alice.key.user_id();

    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::Ban {
            target: AdminTarget::User(alice_user),
            duration_secs: Some(3600),
            reason: "cool off".to_string(),
        },
    );
    let until = alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::Removed {
            kind: RemovedKind::Banned { until },
            ..
        } => Some(*until),
        _ => None,
    });
    assert!(until.is_some());

    // Same key, a fresh code, another name: still out.
    let code = w.invite(ROLE_GUEST);
    let key = Arc::clone(&alice.key);
    assert!(matches!(
        w.try_connect_with_key("innocent", Auth::Invite { code }, Arc::clone(&key))
            .unwrap_err(),
        RefusedReason::Banned { .. }
    ));
    // Lifted by name while she is offline — the server resolves it.
    admin.admin_ok(
        &mut w,
        &mut [],
        AdminCommand::Unban {
            target: AdminTarget::Name("alice".to_string()),
        },
    );
    assert!(w
        .try_connect_with_key("alice", Auth::Key, Arc::clone(&key))
        .is_ok());

    // And a timed one runs out on its own.
    let mut alice = w.connect_with_key("alice", Auth::Key, key);
    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::Ban {
            target: AdminTarget::User(alice_user),
            duration_secs: Some(60),
            reason: "one minute".to_string(),
        },
    );
    let key = Arc::clone(&alice.key);
    w.advance_wall(Duration::from_hours(2));
    // The sweep runs once a second of tick time.
    w.settle(&mut [&mut admin], Duration::from_secs(2));
    assert!(w.try_connect_with_key("alice", Auth::Key, key).is_ok());
}

#[test]
fn a_ban_on_a_shared_address_hits_only_the_named_user() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    // Two people behind one address (a household NAT, one machine).
    let shared: SocketAddr = "10.0.0.9:7001".parse().expect("addr");
    let code = w.guest_code.clone();
    let mut alice = w
        .try_connect_from(shared, "alice", Auth::Invite { code: code.clone() }, None)
        .expect("alice in");
    let shared2: SocketAddr = "10.0.0.9:7002".parse().expect("addr");
    let mut bob = w
        .try_connect_from(shared2, "bob", Auth::Invite { code }, None)
        .expect("bob in");
    w.settle(
        &mut [&mut admin, &mut alice, &mut bob],
        Duration::from_millis(200),
    );
    let alice_user = alice.key.user_id();

    admin.admin_ok(
        &mut w,
        &mut [&mut alice, &mut bob],
        AdminCommand::Ban {
            target: AdminTarget::User(alice_user),
            duration_secs: None,
            reason: String::new(),
        },
    );
    alice.wait_for(&mut w, &mut [&mut admin, &mut bob], |m| {
        matches!(
            m,
            ServerMessage::Removed {
                kind: RemovedKind::Banned { .. },
                ..
            }
        )
        .then_some(())
    });
    w.settle(
        &mut [&mut admin, &mut alice, &mut bob],
        Duration::from_millis(500),
    );
    // Bob shares the address and stays; the admin stays; the row does
    // not carry the shared address at all.
    assert!(bob.disconnected().is_none(), "bob was caught by the ban");
    assert!(
        admin.disconnected().is_none(),
        "the admin banned themselves"
    );
    let bans = &w.server().policy().restrictions;
    assert_eq!(bans.len(), 1);
    assert_eq!(bans[0].ip, None);
    assert_eq!(bans[0].user_id, Some(alice_user));
}

#[test]
fn nobody_acts_on_themselves_or_on_an_equal_rank() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut guest = w.connect("guest");
    let admin_user = admin.key.user_id();
    let guest_user = guest.key.user_id();

    // A guest has no admin bits at all.
    guest.admin_err(
        &mut w,
        &mut [&mut admin],
        AdminCommand::Kick {
            target: AdminTarget::User(admin_user),
            reason: String::new(),
        },
        AdminError::NoPermission,
    );

    // Not on yourself.
    admin.admin_err(
        &mut w,
        &mut [],
        AdminCommand::Kick {
            target: AdminTarget::User(admin_user),
            reason: String::new(),
        },
        AdminError::Yourself,
    );

    // Promote the guest to admin: now they are equal, and neither can
    // touch the other.
    admin.admin_ok(
        &mut w,
        &mut [&mut guest],
        AdminCommand::SetRoles {
            target: AdminTarget::User(guest_user),
            roles: vec![ROLE_ADMIN],
        },
    );
    let (_, perms, _) = guest.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::Session {
            user_id,
            permissions,
            persistent,
        } if permissions::has(*permissions, permissions::ADMIN) => {
            Some((*user_id, *permissions, *persistent))
        }
        _ => None,
    });
    assert_eq!(perms, permissions::ADMIN_PERMISSIONS);
    admin.admin_err(
        &mut w,
        &mut [&mut guest],
        AdminCommand::Kick {
            target: AdminTarget::User(guest_user),
            reason: String::new(),
        },
        AdminError::Outranked,
    );

    // Two admins: one may step down; the last one may not.
    admin.admin_ok(
        &mut w,
        &mut [&mut guest],
        AdminCommand::SetRoles {
            target: AdminTarget::User(admin_user),
            roles: vec![ROLE_MEMBER],
        },
    );
    guest.admin_err(
        &mut w,
        &mut [&mut admin],
        AdminCommand::SetRoles {
            target: AdminTarget::User(guest_user),
            roles: vec![ROLE_MEMBER],
        },
        AdminError::LastAdmin,
    );
}

#[test]
fn a_mute_drops_voice_at_the_relay_and_the_client_is_told_both_ways() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    let alice_user = alice.key.user_id();

    let voice_reaches_bob = |w: &mut World,
                             alice: &mut TestClient,
                             bob: &mut TestClient,
                             admin: &mut TestClient,
                             seq0: u32| {
        for seq in seq0..seq0 + 20 {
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
    assert_eq!(
        voice_reaches_bob(&mut w, &mut alice, &mut bob, &mut admin, 0),
        20
    );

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
    let until = alice.wait_for(&mut w, &mut [&mut admin, &mut bob], |m| match m {
        ServerMessage::Restricted {
            kind: RestrictionKind::Voice,
            until,
            reason,
        } if reason == "hot mic" => Some(*until),
        _ => None,
    });
    assert!(until.is_some());
    assert_eq!(
        voice_reaches_bob(&mut w, &mut alice, &mut bob, &mut admin, 100),
        0
    );

    // Time runs out: the sweep lifts it and says so.
    w.advance_wall(Duration::from_mins(31));
    w.settle(
        &mut [&mut alice, &mut bob, &mut admin],
        Duration::from_secs(2),
    );
    alice.wait_for(&mut w, &mut [&mut admin, &mut bob], |m| {
        matches!(
            m,
            ServerMessage::RestrictionLifted {
                kind: RestrictionKind::Voice
            }
        )
        .then_some(())
    });
    assert_eq!(
        voice_reaches_bob(&mut w, &mut alice, &mut bob, &mut admin, 200),
        20
    );
}

#[test]
fn a_text_restriction_refuses_chat_with_the_reason() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    // A member: she holds `UPLOAD`, so the mute alone decides the image.
    let mut alice = w.connect_member("alice");
    let alice_user = alice.key.user_id();

    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::Restrict {
            target: AdminTarget::User(alice_user),
            kind: RestrictionKind::GeneralText,
            duration_secs: None,
            reason: "be nice".to_string(),
        },
    );
    alice.inbox.clear();
    admin.inbox.clear();
    alice.send(&mut w, &ClientMessage::Chat("hello?".to_string()));
    alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::Restricted {
            kind: RestrictionKind::GeneralText,
            until: None,
            reason,
        } if reason == "be nice" => Some(()),
        _ => None,
    });
    w.settle(&mut [&mut alice, &mut admin], Duration::from_millis(500));
    assert!(
        !admin
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == "hello?")),
        "a restricted user's chat must not be delivered"
    );
    // Pictures are chat too.
    admin.inbox.clear();
    alice.send_image(&mut w, 1, &png_blob(1, 4 * 1024));
    w.settle(&mut [&mut alice, &mut admin], Duration::from_secs(2));
    assert_eq!(
        admin.images_completed(),
        0,
        "a text-muted user's image must not be relayed"
    );

    // Lifted: the same image goes through, so the block above was the
    // mute and not something else.
    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::Unmute {
            target: AdminTarget::User(alice_user),
            kind: RestrictionKind::GeneralText,
        },
    );
    alice.wait_for(&mut w, &mut [&mut admin], |m| {
        matches!(
            m,
            ServerMessage::RestrictionLifted {
                kind: RestrictionKind::GeneralText
            }
        )
        .then_some(())
    });
    admin.inbox.clear();
    alice.send_image(&mut w, 2, &png_blob(2, 4 * 1024));
    w.settle(&mut [&mut alice, &mut admin], Duration::from_secs(2));
    assert_eq!(
        admin.images_completed(),
        1,
        "an unmuted member's image relays"
    );
}

#[test]
fn roles_change_live_for_the_user_and_every_roster() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let alice_user = alice.key.user_id();

    // The roster carried alice as a guest.
    admin.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UserDetails { user_id, roles, .. } if *user_id == alice_user => {
            Some(roles.clone())
        }
        _ => None,
    });
    admin.inbox.clear();
    alice.inbox.clear();

    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::SetRoles {
            target: AdminTarget::User(alice_user),
            roles: vec![ROLE_MEMBER],
        },
    );
    let perms = alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::Session { permissions, .. } => Some(*permissions),
        _ => None,
    });
    assert_eq!(perms, permissions::MEMBER_PERMISSIONS);
    let roles = admin.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UserDetails { user_id, roles, .. } if *user_id == alice_user => {
            Some(roles.clone())
        }
        _ => None,
    });
    assert_eq!(roles, vec![ROLE_MEMBER]);
    assert_eq!(
        w.server().policy().rank_of(&alice_user),
        permissions::RANK_MEMBER
    );
}

#[test]
fn sharing_needs_the_permission_and_bypass_limits_ignores_the_cap() {
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.limits.max_sharers = 1;
    let (mut w, mut admin) = World::with_owner(config);
    let mut guest = w.connect("guest");
    let member_code = w.invite(ROLE_MEMBER);
    let mut member = w.connect_as("member", Auth::Invite { code: member_code });

    let share = ClientMessage::ScreenShareStart {
        width: 1280,
        height: 720,
        scope: ShareScope::Everyone,
    };
    guest.send(&mut w, &share);
    let reason = guest.wait_for(&mut w, &mut [&mut admin, &mut member], |m| match m {
        ServerMessage::ShareDenied { reason } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, DenyReason::NotPermitted);

    member.send(&mut w, &share);
    member.wait_for(&mut w, &mut [&mut admin, &mut guest], |m| {
        matches!(m, ServerMessage::ScreenShareStarted { .. }).then_some(())
    });

    // The cap is one sharer; the admin has BYPASS_LIMITS.
    admin.send(&mut w, &share);
    let admin_id = admin.id;
    admin.wait_for(&mut w, &mut [&mut member, &mut guest], |m| {
        matches!(m, ServerMessage::ScreenShareStarted { client_id, .. } if *client_id == admin_id)
            .then_some(())
    });
    assert_eq!(w.server().video_sharer_count(), 2);
}

#[test]
fn an_admin_moves_a_user_past_a_channel_password() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![
        open_channel("Lobby", true),
        ChannelSettings {
            name: "Backroom".to_string(),
            default: false,
            password: Some("hunter2".to_string()),
            user_limit: None,
        },
    ]));
    let mut alice = w.connect("alice");
    let alice_user = alice.key.user_id();

    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::MoveUser {
            target: AdminTarget::User(alice_user),
            channel_id: 1,
        },
    );
    let alice_id = alice.id;
    alice.wait_for(&mut w, &mut [&mut admin], |m| {
        matches!(
            m,
            ServerMessage::UserMovedChannel { client_id, channel_id: 1 } if *client_id == alice_id
        )
        .then_some(())
    });
    assert_eq!(w.server().channel_of(alice_id), Some(1));
}

#[test]
fn disconnect_reaches_anyone_and_kick_spares_admins() {
    use server::persistence::{cli_role_create, cli_set_roles};
    let dir = TempDir::new("mod-rule");
    let (mut w, mut admin) =
        World::with_owner(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut mod_ = w.connect_member("mod");
    let mut peer = w.connect_member("peer");
    let admin_user = admin.key.user_id();
    let mod_user = mod_.key.user_id();
    let peer_user = peer.key.user_id();
    wait_for_rows(&mut w);
    // A member-level custom role with the two powers.
    let db = dir.join("baucord.db");
    let powers = permissions::MEMBER_PERMISSIONS | permissions::DISCONNECT | permissions::KICK;
    let id = cli_role_create(&db, "bouncer", powers, "", 0).expect("role");
    cli_set_roles(&db, &mod_user, &[id]).expect("grant");
    mod_.wait_real(&mut w, &mut [&mut admin, &mut peer], |m| {
        matches!(m, ServerMessage::Session { permissions, .. } if *permissions == powers)
            .then_some(())
    });
    // Kicking an equal (a member, rank 10 vs the bouncer's 15 — and a
    // second bouncer would be equal): fine. The admin, holding
    // `ADMIN_CHANNEL`, sees the line as it happens (spec §8).
    mod_.admin_ok(
        &mut w,
        &mut [&mut admin],
        AdminCommand::Kick {
            target: AdminTarget::User(peer_user),
            reason: "bye".into(),
        },
    );
    let entry = admin.wait_for(&mut w, &mut [&mut mod_], |m| match m {
        ServerMessage::AuditLine { entry } if entry.action == "user.kick" => Some(entry.clone()),
        _ => None,
    });
    assert_eq!(entry.actor.as_deref(), Some("mod"));
    assert_eq!(
        entry.target.as_deref(),
        Some("peer"),
        "targets come as names"
    );
    assert!(
        !mod_
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMessage::AuditLine { .. })),
        "the bouncer lacks the channel permission"
    );
    // Kicking the admin: the one protection.
    mod_.admin_err(
        &mut w,
        &mut [&mut admin],
        AdminCommand::Kick {
            target: AdminTarget::User(admin_user),
            reason: String::new(),
        },
        AdminError::Outranked,
    );
    // Disconnecting the admin: allowed, the rank rule does not apply.
    mod_.admin_ok(
        &mut w,
        &mut [&mut admin],
        AdminCommand::Disconnect {
            target: AdminTarget::User(admin_user),
            reason: "reconnect please".into(),
        },
    );
}

#[test]
fn a_purge_removes_the_person_and_their_messages() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut troll = w.connect("troll");
    let troll_user = troll.key.user_id();
    troll.send(&mut w, &ClientMessage::Chat("garbage".to_string()));
    admin.wait_for(&mut w, &mut [&mut troll], |m| {
        matches!(m, ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == "garbage").then_some(())
    });

    admin.admin_ok(
        &mut w,
        &mut [&mut troll],
        AdminCommand::PurgeUser {
            target: AdminTarget::Name("troll".to_string()),
        },
    );
    assert!(!w.server().policy().users.contains_key(&troll_user));
    let mut carol = w.connect("carol");
    w.settle(&mut [&mut carol, &mut admin], Duration::from_millis(300));
    assert!(carol.inbox.iter().all(|m| match m {
        ServerMessage::History { messages, .. } => messages.iter().all(|x| x.text != "garbage"),
        _ => true,
    }));
}

/// A key or an address names nobody: it can only be
/// banned from the server, and that takes the ban permission.
#[test]
fn a_key_or_an_address_can_only_be_banned_and_only_with_the_ban_permission() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let restrict = |kind| AdminCommand::Restrict {
        target: AdminTarget::Address("10.9.9.9".to_string()),
        kind,
        duration_secs: None,
        reason: String::new(),
    };

    assert!(matches!(
        admin.admin_ask(
            &mut w,
            &mut [&mut alice],
            restrict(RestrictionKind::GeneralText)
        ),
        Err(AdminError::Invalid(_))
    ));

    // A role that may restrict but not ban.
    let Ok(AdminOutcome::RoleCreated(warden)) = admin.admin_ask(
        &mut w,
        &mut [&mut alice],
        AdminCommand::CreateRole {
            name: "warden".into(),
            permissions: permissions::MEMBER_PERMISSIONS | permissions::RESTRICT,
            icon: String::new(),
            color: 0,
        },
    ) else {
        panic!("role not created");
    };
    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::SetRoles {
            target: AdminTarget::Name("alice".to_string()),
            roles: vec![ROLE_MEMBER, warden],
        },
    );
    alice.admin_err(
        &mut w,
        &mut [&mut admin],
        restrict(RestrictionKind::Server),
        AdminError::NoPermission,
    );
    assert!(w.server().policy().restrictions.is_empty());

    admin.admin_ok(&mut w, &mut [&mut alice], restrict(RestrictionKind::Server));
    assert_eq!(w.server().policy().restrictions.len(), 1);
}

/// Keeping a person out of the server is a ban by whatever command
/// asks for it: a role that may restrict and not ban gets its mutes and
/// no more (the rest of review P2-10).
#[test]
fn a_server_restriction_on_a_person_takes_the_ban_permission() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut guest = w.connect("guest");
    let Ok(AdminOutcome::RoleCreated(warden)) = admin.admin_ask(
        &mut w,
        &mut [&mut alice, &mut guest],
        AdminCommand::CreateRole {
            name: "warden".into(),
            permissions: permissions::MEMBER_PERMISSIONS | permissions::RESTRICT,
            icon: String::new(),
            color: 0,
        },
    ) else {
        panic!("role not created");
    };
    admin.admin_ok(
        &mut w,
        &mut [&mut alice, &mut guest],
        AdminCommand::SetRoles {
            target: AdminTarget::Name("alice".to_string()),
            roles: vec![ROLE_MEMBER, warden],
        },
    );
    let on_guest = |kind| AdminCommand::Restrict {
        target: AdminTarget::Name("guest".to_string()),
        kind,
        duration_secs: None,
        reason: String::new(),
    };
    alice.admin_err(
        &mut w,
        &mut [&mut admin, &mut guest],
        on_guest(RestrictionKind::Server),
        AdminError::NoPermission,
    );
    assert!(w.server().policy().restrictions.is_empty());
    // What the role is for still works.
    alice.admin_ok(
        &mut w,
        &mut [&mut admin, &mut guest],
        on_guest(RestrictionKind::GeneralText),
    );
}

fn verdict(allowed: bool) -> Result<AdminOutcome, AdminError> {
    if allowed {
        Ok(AdminOutcome::Done)
    } else {
        Err(AdminError::NoPermission)
    }
}

/// Who may impose, lift by id and lift by name a restriction of `kind`:
/// a role with `lifts` alone may do all three, but a `Server` one is
/// imposed with `RESTRICT` as well; a role with `refused` alone may do
/// none of them.
fn restriction_takes(kind: RestrictionKind, lifts: &[u64], refused: &[u64]) {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let _guest = w.connect("guest");
    let target = || AdminTarget::Name("guest".to_string());
    let restrict = || AdminCommand::Restrict {
        target: target(),
        kind,
        duration_secs: None,
        reason: String::new(),
    };
    let unmute = || AdminCommand::Unmute {
        target: target(),
        kind,
    };
    let ask = |w: &mut World, who: &mut TestClient, other: &mut TestClient, command| {
        who.admin_ask(w, &mut [other], command)
    };
    let imposed = |w: &mut World| {
        let restrictions = &w.server().policy().restrictions;
        assert!(restrictions.len() <= 1, "{restrictions:?}");
        restrictions.first().map(|r| r.id)
    };

    let cases = lifts
        .iter()
        .map(|bits| (*bits, true))
        .chain(refused.iter().map(|bits| (*bits, false)));
    for (bits, allowed) in cases {
        let names = permissions::PERMISSION_NAMES
            .iter()
            .filter(|(_, bit)| bits & bit != 0)
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join("-");
        let role = AdminCommand::CreateRole {
            name: format!("only-{names}"),
            permissions: bits,
            icon: String::new(),
            color: 0,
        };
        let Ok(AdminOutcome::RoleCreated(role)) = ask(&mut w, &mut admin, &mut alice, role) else {
            panic!("role not created");
        };
        let roles = AdminCommand::SetRoles {
            target: AdminTarget::Name("alice".to_string()),
            roles: vec![ROLE_MEMBER, role],
        };
        assert_eq!(
            ask(&mut w, &mut admin, &mut alice, roles),
            Ok(AdminOutcome::Done)
        );
        let may_impose = allowed
            && (kind != RestrictionKind::Server || permissions::has(bits, permissions::RESTRICT));
        assert_eq!(
            ask(&mut w, &mut alice, &mut admin, restrict()),
            verdict(may_impose),
            "{names} imposes {kind:?}"
        );
        if imposed(&mut w).is_none() {
            assert_eq!(
                ask(&mut w, &mut admin, &mut alice, restrict()),
                Ok(AdminOutcome::Done)
            );
        }

        let restriction_id = imposed(&mut w).expect("one restriction");
        assert_eq!(
            ask(
                &mut w,
                &mut alice,
                &mut admin,
                AdminCommand::Lift { restriction_id }
            ),
            verdict(allowed),
            "{names} lifts {kind:?} by id"
        );
        assert_eq!(imposed(&mut w).is_none(), allowed);
        if allowed {
            assert_eq!(
                ask(&mut w, &mut admin, &mut alice, restrict()),
                Ok(AdminOutcome::Done)
            );
        }

        assert_eq!(
            ask(&mut w, &mut alice, &mut admin, unmute()),
            verdict(allowed),
            "{names} lifts {kind:?} by name"
        );
        assert_eq!(imposed(&mut w).is_none(), allowed);
        if !allowed {
            assert_eq!(
                ask(&mut w, &mut admin, &mut alice, unmute()),
                Ok(AdminOutcome::Done)
            );
        }
    }
}

#[test]
fn a_server_restriction_is_lifted_with_the_ban_permission_only() {
    restriction_takes(
        RestrictionKind::Server,
        &[permissions::BAN, permissions::BAN | permissions::RESTRICT],
        &[permissions::RESTRICT, permissions::MUTE],
    );
}

#[test]
fn a_voice_restriction_takes_mute_or_restrict() {
    restriction_takes(
        RestrictionKind::Voice,
        &[permissions::MUTE, permissions::RESTRICT],
        &[permissions::BAN],
    );
}

#[test]
fn a_text_restriction_takes_restrict() {
    restriction_takes(
        RestrictionKind::GeneralText,
        &[permissions::RESTRICT],
        &[permissions::MUTE, permissions::BAN],
    );
}

#[test]
fn a_dm_restriction_takes_restrict() {
    restriction_takes(
        RestrictionKind::Dm,
        &[permissions::RESTRICT],
        &[permissions::MUTE, permissions::BAN],
    );
}

#[test]
fn an_upload_restriction_takes_restrict() {
    restriction_takes(
        RestrictionKind::Upload,
        &[permissions::RESTRICT],
        &[permissions::MUTE, permissions::BAN],
    );
}

#[test]
fn a_share_restriction_takes_restrict() {
    restriction_takes(
        RestrictionKind::Share,
        &[permissions::RESTRICT],
        &[permissions::MUTE, permissions::BAN],
    );
}

#[test]
fn a_profile_restriction_takes_restrict() {
    restriction_takes(
        RestrictionKind::Profile,
        &[permissions::RESTRICT],
        &[permissions::MUTE, permissions::BAN],
    );
}

/// A ban may name an equal (DECISIONS.md S10: only an administrator is out of
/// reach), and the person named leaves at once. The rank rule that
/// protects whoever else shares their key or address used to protect
/// them too: the ban was stored, the answer was `Done`, and they stayed
/// in the room until they next reconnected.
#[test]
fn a_ban_of_an_equal_removes_them_at_once() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let Ok(AdminOutcome::RoleCreated(bouncer)) = admin.admin_ask(
        &mut w,
        &mut [&mut alice, &mut bob],
        AdminCommand::CreateRole {
            name: "bouncer".into(),
            permissions: permissions::MEMBER_PERMISSIONS | permissions::BAN,
            icon: String::new(),
            color: 0,
        },
    ) else {
        panic!("role not created");
    };
    for name in ["alice", "bob"] {
        admin.admin_ok(
            &mut w,
            &mut [&mut alice, &mut bob],
            AdminCommand::SetRoles {
                target: AdminTarget::Name(name.to_string()),
                roles: vec![ROLE_MEMBER, bouncer],
            },
        );
    }
    alice.admin(
        &mut w,
        4,
        AdminCommand::Ban {
            target: AdminTarget::Name("bob".to_string()),
            duration_secs: None,
            reason: "enough".to_string(),
        },
    );
    bob.wait_for(&mut w, &mut [&mut admin, &mut alice], |m| match m {
        ServerMessage::Removed {
            kind: RemovedKind::Banned { until: None },
            reason,
            ..
        } if reason == "enough" => Some(()),
        _ => None,
    });
    // The administrator on the same address is still there, and still
    // out of reach.
    alice.admin_err(
        &mut w,
        &mut [&mut admin],
        AdminCommand::Ban {
            target: AdminTarget::Name("mpw".to_string()),
            duration_secs: None,
            reason: String::new(),
        },
        AdminError::Outranked,
    );
}

#[test]
fn a_share_restriction_stops_a_share_and_a_camera_already_running() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let alice_id = alice.id;
    let alice_user = alice.key.user_id();
    alice.send(
        &mut w,
        &ClientMessage::ScreenShareStart {
            width: 1280,
            height: 720,
            scope: ShareScope::Channel,
        },
    );
    alice.send(
        &mut w,
        &ClientMessage::CameraStart {
            width: 640,
            height: 360,
        },
    );
    bob.wait_for(&mut w, &mut [&mut alice, &mut admin], |m| match m {
        ServerMessage::CameraStarted { client_id, .. } if *client_id == alice_id => Some(()),
        _ => None,
    });
    assert!(bob
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::ScreenShareStarted { client_id, .. } if *client_id == alice_id)));
    alice.inbox.clear();
    bob.inbox.clear();
    admin.admin_ok(
        &mut w,
        &mut [&mut alice, &mut bob],
        AdminCommand::Restrict {
            target: AdminTarget::User(alice_user),
            kind: RestrictionKind::Share,
            duration_secs: Some(60),
            reason: String::new(),
        },
    );
    // The sharer is told both ended, so its app stops capturing; the
    // room sees both go.
    alice.wait_for(&mut w, &mut [&mut bob, &mut admin], |m| match m {
        ServerMessage::CameraStopped { client_id } if *client_id == alice_id => Some(()),
        _ => None,
    });
    w.settle(
        &mut [&mut alice, &mut bob, &mut admin],
        Duration::from_millis(200),
    );
    for (who, inbox) in [("alice", &alice.inbox), ("bob", &bob.inbox)] {
        assert!(
            inbox.iter().any(
                |m| matches!(m, ServerMessage::ScreenShareStopped { client_id } if *client_id == alice_id)
            ),
            "{who} was told the share ended"
        );
    }
    assert!(bob.inbox.iter().any(
        |m| matches!(m, ServerMessage::CameraStopped { client_id } if *client_id == alice_id)
    ));
}
