//! Channels: the config's and the UI's, the lobby, hot reload (spec §5).

use std::sync::Arc;
use std::time::Duration;

use protocol::permissions::ROLE_MEMBER;
use protocol::{
    AdminCommand, AdminTarget, Auth, ChannelDenyReason, ChannelSpec, ChannelUiDenyReason,
    ClientMessage, DenyReason, Lane, ServerMessage, ShareScope,
};
use server::config::{ChannelSettings, Config};
use transport::ClientKey;

use crate::common::{open_channel, persistent_config, test_config, TempDir, World};

#[test]
fn organizers_make_channels_that_gate_by_role_and_evaporate_when_empty() {
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.user_channels.temporary_after_min = 1;
    let mut w = World::new(config);
    let org_code = w.invite(protocol::permissions::ROLE_ORGANIZER);
    let mut org = w.connect_as("org", Auth::Invite { code: org_code });
    let mut guest = w.connect("guest");
    let org_id = org.id;

    // A guest may not create; an organizer may, and lands in it.
    let spec = ChannelSpec {
        name: "Backroom".to_string(),
        password: None,
        user_limit: None,
        min_role: Some(ROLE_MEMBER),
        permanent: false,
        afk_after_min: None,
    };
    guest.send(&mut w, &ClientMessage::CreateChannel(spec.clone()));
    let reason = guest.wait_for(&mut w, &mut [&mut org], |m| match m {
        ServerMessage::ChannelDenied { reason } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, ChannelUiDenyReason::NoPermission);
    org.send(&mut w, &ClientMessage::CreateChannel(spec));
    let channels = org.wait_for(&mut w, &mut [&mut guest], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. } => Some(channels.clone()),
        _ => None,
    });
    assert_eq!(channels.len(), 3, "Lobby, Backroom, and the lobby entry");
    assert_eq!(channels[1].name, "Backroom");
    let backroom = channels[1].id;
    org.wait_for(&mut w, &mut [&mut guest], |m| {
        matches!(m, ServerMessage::UserMovedChannel { client_id, channel_id }
            if *client_id == org_id && *channel_id == backroom)
        .then_some(())
    });
    assert_eq!(w.server().channel_of(org_id), Some(backroom));
    let org_user = org.key.user_id();
    // The lobby entry held this id before the Backroom was created,
    // and its `ChannelDetails` (no owner) is still in the inbox: the
    // Backroom's own details are the ones with an owner.
    let details = guest.wait_for(&mut w, &mut [&mut org], |m| match m {
        ServerMessage::ChannelDetails {
            channel_id,
            owner: Some(owner),
            min_role,
            permanent,
            ..
        } if *channel_id == backroom => Some((Some(*owner), *min_role, *permanent)),
        _ => None,
    });
    assert_eq!(details, (Some(org_user), Some(ROLE_MEMBER), false));

    // The gate: a guest is refused, a member walks in.
    guest.join(&mut w, backroom, None);
    let reason = guest.wait_for(&mut w, &mut [&mut org], |m| match m {
        ServerMessage::JoinChannelDenied { reason, .. } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, ChannelDenyReason::NotPermitted);
    let member_code = w.invite(ROLE_MEMBER);
    let mut member = w.connect_as("member", Auth::Invite { code: member_code });
    let member_id = member.id;
    member.join(&mut w, backroom, None);
    member.wait_for(&mut w, &mut [&mut org, &mut guest], |m| {
        matches!(m, ServerMessage::UserMovedChannel { client_id, channel_id }
            if *client_id == member_id && *channel_id == backroom)
        .then_some(())
    });

    // The owner sends the member back; everyone leaves; a minute later
    // the temporary channel is gone and the list is back to one.
    let member_user = member.key.user_id();
    org.send(
        &mut w,
        &ClientMessage::ChannelKick {
            channel_id: backroom,
            user_id: member_user,
        },
    );
    // "Out" is the lobby now (DECISIONS.md S15): the member alone is
    // told where they went, and to the others they left.
    let lobby = channels.last().expect("the lobby is last").id;
    member.wait_for(&mut w, &mut [&mut org, &mut guest], |m| {
        matches!(m, ServerMessage::UserMovedChannel { client_id, channel_id }
            if *client_id == member_id && *channel_id == lobby)
        .then_some(())
    });
    org.wait_for(&mut w, &mut [&mut guest, &mut member], |m| {
        matches!(m, ServerMessage::UserLeft { client_id } if *client_id == member_id).then_some(())
    });
    org.join(&mut w, 0, None);
    w.settle(
        &mut [&mut org, &mut guest, &mut member],
        Duration::from_secs(35),
    );
    assert_eq!(
        w.server().policy().channels.len(),
        1,
        "empty, but not yet long enough"
    );
    w.advance_wall(Duration::from_mins(2));
    w.settle(
        &mut [&mut org, &mut guest, &mut member],
        Duration::from_secs(35),
    );
    let channels = guest.wait_for(&mut w, &mut [&mut org, &mut member], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. } if channels.len() == 2 => {
            Some(channels.clone())
        }
        _ => None,
    });
    assert_eq!(channels[0].name, "Lobby");
    assert!(w.server().policy().channels.is_empty());
}

#[test]
fn the_owner_edits_or_deletes_and_an_admin_can_too_but_config_channels_stay() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let org_code = w.invite(protocol::permissions::ROLE_ORGANIZER);
    let mut org = w.connect_as("org", Auth::Invite { code: org_code });
    let mut spec = ChannelSpec {
        name: "Games".to_string(),
        password: None,
        user_limit: None,
        min_role: None,
        permanent: true,
        afk_after_min: None,
    };
    org.send(&mut w, &ClientMessage::CreateChannel(spec.clone()));
    let games = org.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. } if channels.len() == 3 => {
            Some(channels[1].id)
        }
        _ => None,
    });

    // The config channel cannot be deleted by anyone.
    admin.send(&mut w, &ClientMessage::DeleteChannel { channel_id: 0 });
    let reason = admin.wait_for(&mut w, &mut [&mut org], |m| match m {
        ServerMessage::ChannelDenied { reason } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, ChannelUiDenyReason::ConfigOwned);

    // A rename by the owner, a second organizer refused, a delete by
    // the admin.
    spec.name = "Board games".to_string();
    org.send(
        &mut w,
        &ClientMessage::EditChannel {
            channel_id: games,
            spec,
        },
    );
    org.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. }
            if channels.get(1).is_some_and(|c| c.name == "Board games") =>
        {
            Some(())
        }
        _ => None,
    });
    // Its creator went straight in, and a rename keeps them there: it
    // sent everyone in the room to the lobby.
    let org_id = org.id;
    assert_eq!(w.server().channel_of(org_id), Some(games));
    let other_code = w.invite(protocol::permissions::ROLE_ORGANIZER);
    let mut other = w.connect_as("other", Auth::Invite { code: other_code });
    other.send(&mut w, &ClientMessage::DeleteChannel { channel_id: games });
    let reason = other.wait_for(&mut w, &mut [&mut org, &mut admin], |m| match m {
        ServerMessage::ChannelDenied { reason } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, ChannelUiDenyReason::NoPermission);
    admin.send(&mut w, &ClientMessage::DeleteChannel { channel_id: games });
    admin.wait_for(&mut w, &mut [&mut org, &mut other], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. } if channels.len() == 2 => Some(()),
        _ => None,
    });
}

#[test]
fn idle_members_are_moved_to_the_afk_channel_where_voice_goes_nowhere() {
    let mut config = test_config(vec![
        open_channel("Lobby", true),
        open_channel("AFK", false),
    ]);
    config.user_channels.afk_channel = Some("AFK".to_string());
    config.user_channels.afk_after_min = 1;
    let mut w = World::new(config);
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    // Alice keeps busy; bob does nothing. The channel sweep runs every
    // 30 s: at 60 s bob is a few hundred ms short of a minute idle (he
    // was admitted after the server started), at 90 s he is well past
    // it, and alice's last activity is 28 s old.
    for _ in 0..3 {
        alice.send(&mut w, &ClientMessage::Speaking(true));
        w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(31));
    }
    let after = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::MovedIdle { after_min } => Some(*after_min),
        _ => None,
    });
    assert_eq!(after, 1);
    assert_eq!(w.server().channel_of(bob.id), Some(1));
    assert_eq!(w.server().channel_of(alice.id), Some(0));

    // Voice from the AFK channel goes nowhere.
    let pkt = protocol::pack_voice(1, 20, &[0xAB; 60]).expect("voice");
    let now = w.net.now();
    w.net
        .driver(bob.node)
        .send(now, bob.peer, Lane::Voice, &pkt)
        .expect("send voice");
    w.settle(&mut [&mut alice, &mut bob], Duration::from_millis(300));
    assert!(w
        .net
        .driver(alice.node)
        .recv(alice.peer, Lane::Voice)
        .is_none());
}

#[test]
fn a_member_watching_a_screen_share_is_not_moved_to_afk() {
    let mut config = test_config(vec![
        open_channel("Lobby", true),
        open_channel("AFK", false),
    ]);
    config.user_channels.afk_channel = Some("AFK".to_string());
    config.user_channels.afk_after_min = 1;
    let mut w = World::new(config);
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let alice_id = alice.id;
    alice.send(
        &mut w,
        &ClientMessage::ScreenShareStart {
            width: 1280,
            height: 720,
            scope: ShareScope::Channel,
        },
    );
    bob.wait_for(&mut w, &mut [&mut alice], |m| {
        matches!(m, ServerMessage::ScreenShareStarted { client_id, .. } if *client_id == alice_id)
            .then_some(())
    });
    bob.send(
        &mut w,
        &ClientMessage::SubscribeScreen {
            target_id: alice_id,
        },
    );
    // Bob says nothing for 93 s, the share on his screen the whole time;
    // the same idle stretch moves a member who is not watching.
    for _ in 0..3 {
        alice.send(&mut w, &ClientMessage::Speaking(true));
        w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(31));
    }
    assert_eq!(w.server().channel_of(bob.id), Some(0));
    assert!(!bob
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::MovedIdle { .. })));
}

#[test]
fn init_carries_channels_and_default_membership() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        ChannelSettings {
            name: "Gaming".to_string(),
            default: false,
            password: Some("hunter2".to_string()),
            user_limit: Some(8),
        },
    ]));
    let a = w.connect("alice");

    let (channels, memberships, my_id) = a
        .inbox
        .iter()
        .find_map(|m| match m {
            ServerMessage::Init {
                channels,
                memberships,
                client_id,
                ..
            } => Some((channels.clone(), memberships.clone(), *client_id)),
            _ => None,
        })
        .expect("init");

    // Two from the config plus the lobby the server appends (1.1.5).
    assert_eq!(channels.len(), 3);
    assert_eq!(channels[0].name, "Lobby");
    assert!(!channels[0].has_password);
    assert!(channels[1].has_password);
    assert_eq!(channels[1].user_limit, Some(8));
    assert_eq!(channels[2].name, "", "the lobby is last and unnamed");
    // `Init` places us in the lobby (the appended entry); the harness
    // then joined room 0 on our behalf.
    assert_eq!(memberships.get(&my_id), Some(&2));
}

#[test]
fn join_password_flow_wrong_then_right() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        ChannelSettings {
            name: "Sekrit".to_string(),
            default: false,
            password: Some("hunter2".to_string()),
            user_limit: None,
        },
    ]));
    let mut a = w.connect("alice");

    // Wrong password → denied.
    a.join(&mut w, 1, Some("wrong"));
    a.wait_for(&mut w, &mut [], |m| {
        matches!(
            m,
            ServerMessage::JoinChannelDenied {
                channel_id: 1,
                reason: ChannelDenyReason::WrongPassword,
            }
        )
        .then_some(())
    });

    // Right password → moved, echoed back to us.
    a.join(&mut w, 1, Some("hunter2"));
    let moved_to = a.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::UserMovedChannel { channel_id, .. } => Some(*channel_id),
        _ => None,
    });
    assert_eq!(moved_to, 1);

    // Bogus channel id → NoSuchChannel.
    a.join(&mut w, 99, None);
    a.wait_for(&mut w, &mut [], |m| {
        matches!(
            m,
            ServerMessage::JoinChannelDenied {
                reason: ChannelDenyReason::NoSuchChannel,
                ..
            }
        )
        .then_some(())
    });
}

#[test]
fn user_limit_fills_channel() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        ChannelSettings {
            name: "Duo".to_string(),
            default: false,
            password: None,
            user_limit: Some(1),
        },
    ]));
    let mut a = w.connect("alice");
    let mut b = w.connect("bob");

    a.join(&mut w, 1, None);
    a.wait_for(&mut w, &mut [&mut b], |m| {
        matches!(m, ServerMessage::UserMovedChannel { channel_id: 1, .. }).then_some(())
    });

    // Channel full for the second client.
    b.join(&mut w, 1, None);
    b.wait_for(&mut w, &mut [&mut a], |m| {
        matches!(
            m,
            ServerMessage::JoinChannelDenied {
                channel_id: 1,
                reason: ChannelDenyReason::ChannelFull,
            }
        )
        .then_some(())
    });
}

#[test]
fn channel_scoped_share_visibility_follows_membership() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        open_channel("Movies", false),
    ]));
    let mut sharer = w.connect_member("sharer");
    let mut viewer = w.connect_member("viewer");
    let sharer_id = sharer.id;

    // Sharer moves to Movies and starts a channel-scoped share there.
    sharer.join(&mut w, 1, None);
    sharer.wait_for(&mut w, &mut [&mut viewer], |m| {
        matches!(m, ServerMessage::UserMovedChannel { channel_id: 1, .. }).then_some(())
    });
    sharer.send(
        &mut w,
        &ClientMessage::ScreenShareStart {
            width: 1280,
            height: 720,
            scope: ShareScope::Channel,
        },
    );
    // The sharer's own channel hears the announcement…
    sharer.wait_for(&mut w, &mut [&mut viewer], |m| {
        matches!(m, ServerMessage::ScreenShareStarted { .. }).then_some(())
    });
    // …and a viewer in the Lobby must NOT: subscribing is refused.
    assert!(
        !viewer
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMessage::ScreenShareStarted { .. })),
        "channel-scoped share leaked to another channel"
    );
    viewer.send(
        &mut w,
        &ClientMessage::SubscribeScreen {
            target_id: sharer_id,
        },
    );
    viewer.wait_for(&mut w, &mut [&mut sharer], |m| {
        matches!(
            m,
            ServerMessage::SubscribeDenied {
                reason: DenyReason::NotInChannel,
                ..
            }
        )
        .then_some(())
    });

    // The viewer moves into Movies → snapshot announcement arrives and
    // subscribing now succeeds.
    viewer.join(&mut w, 1, None);
    viewer.wait_for(&mut w, &mut [&mut sharer], |m| {
        matches!(
            m,
            ServerMessage::ScreenShareStarted {
                client_id,
                scope: ShareScope::Channel,
                ..
            } if *client_id == sharer_id
        )
        .then_some(())
    });
    viewer.send(
        &mut w,
        &ClientMessage::SubscribeScreen {
            target_id: sharer_id,
        },
    );

    // Sharer moves back to the Lobby → the viewer (left behind in
    // Movies) is evicted: their view of the stream ends.
    sharer.join(&mut w, 0, None);
    viewer.wait_for(&mut w, &mut [&mut sharer], |m| {
        matches!(m, ServerMessage::ScreenShareStopped { client_id } if *client_id == sharer_id)
            .then_some(())
    });
}

/// The lobby is shown no shares, and cannot watch one either: an
/// unseen viewer there still counted in the sharer's stream health.
/// A stop from someone who is not sharing reaches nobody.
#[test]
fn the_lobby_cannot_watch_and_a_stray_stop_says_nothing() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut sharer = w.connect_member("sharer");
    let mut other = w.connect_member("other");
    let sharer_id = sharer.id;
    let other_id = other.id;
    let code = w.member_code.clone();
    let mut lurker = w.connect_lobby_with_key(
        "lurker",
        Auth::Invite { code },
        Arc::new(ClientKey::generate()),
    );
    sharer.send(
        &mut w,
        &ClientMessage::ScreenShareStart {
            width: 1280,
            height: 720,
            scope: ShareScope::Everyone,
        },
    );
    other.wait_for(&mut w, &mut [&mut sharer, &mut lurker], |m| {
        matches!(m, ServerMessage::ScreenShareStarted { client_id, .. } if *client_id == sharer_id)
            .then_some(())
    });
    lurker.send(
        &mut w,
        &ClientMessage::SubscribeScreen {
            target_id: sharer_id,
        },
    );
    lurker.wait_for(&mut w, &mut [&mut sharer, &mut other], |m| {
        matches!(
            m,
            ServerMessage::SubscribeDenied {
                reason: DenyReason::NotInChannel,
                ..
            }
        )
        .then_some(())
    });

    other.send(&mut w, &ClientMessage::ScreenShareStop);
    w.settle(
        &mut [&mut sharer, &mut other, &mut lurker],
        Duration::from_millis(500),
    );
    assert!(
        !sharer.inbox.iter().any(|m| matches!(m,
            ServerMessage::ScreenShareStopped { client_id } if *client_id == other_id)),
        "a stop with no share behind it went out"
    );
}

/// What a session does in the lobby stays there: its
/// speaking edges, its mute, a rename and a role change used to reach
/// every client, each one naming the session nobody was told about.
#[test]
fn a_lobby_session_keeps_its_state_to_itself() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let mut bob = w.connect_lobby("bob");
    let bob_id = bob.id;
    let bob_user = bob.key.user_id();
    bob.send(&mut w, &ClientMessage::Speaking(true));
    bob.send(
        &mut w,
        &ClientMessage::AudioState {
            muted: true,
            deafened: false,
        },
    );
    bob.send(
        &mut w,
        &ClientMessage::SetNickname {
            name: "robert".to_string(),
        },
    );
    admin.admin_ok(
        &mut w,
        &mut [&mut alice, &mut bob],
        AdminCommand::SetRoles {
            target: AdminTarget::User(bob_user),
            roles: vec![ROLE_MEMBER],
        },
    );
    w.settle(
        &mut [&mut admin, &mut alice, &mut bob],
        Duration::from_secs(1),
    );
    let about_bob = |m: &ServerMessage| match m {
        ServerMessage::Speaking { client_id, .. }
        | ServerMessage::AudioState { client_id, .. }
        | ServerMessage::UserRenamed { client_id, .. }
        | ServerMessage::UserDetails { client_id, .. } => *client_id == bob_id,
        _ => false,
    };
    assert!(
        !alice.inbox.iter().any(about_bob),
        "a lobby session's state reached someone in a room: {:?}",
        alice
            .inbox
            .iter()
            .filter(|m| about_bob(m))
            .collect::<Vec<_>>()
    );
    assert!(
        bob.inbox.iter().any(|m| matches!(m,
            ServerMessage::UserRenamed { client_id, name } if *client_id == bob_id && name == "robert")),
        "the lobby session still hears its own rename"
    );
}

#[test]
fn the_lobby_hides_a_session_until_it_joins_a_room() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect("alice");
    let mut bob = w.connect_lobby("bob");
    let bob_id = bob.id;

    // Nothing about bob reaches alice while he sits in the lobby, and
    // bob's own `Init` lists the rooms' people.
    w.settle(
        &mut [&mut admin, &mut alice, &mut bob],
        Duration::from_secs(1),
    );
    assert!(
        !alice.inbox.iter().any(|m| matches!(m,
            ServerMessage::UserJoined { client_id, .. } if *client_id == bob_id)),
        "a lobby member is announced to nobody"
    );
    let (usernames, channels) = bob
        .inbox
        .iter()
        .find_map(|m| match m {
            ServerMessage::Init {
                usernames,
                channels,
                ..
            } => Some((usernames.clone(), channels.clone())),
            _ => None,
        })
        .expect("init");
    assert!(
        usernames.contains_key(&alice.id),
        "the lobby sees the rooms"
    );
    let lobby = channels.last().expect("the lobby is last").id;

    // The first join is the announcement, and it carries the room.
    bob.join(&mut w, 0, None);
    let room = alice.wait_for(&mut w, &mut [&mut admin, &mut bob], |m| match m {
        ServerMessage::UserJoined {
            client_id,
            channel_id,
            ..
        } if *client_id == bob_id => Some(*channel_id),
        _ => None,
    });
    assert_eq!(room, 0);

    // Back to the lobby by an admin's hand: to alice, bob left.
    let bob_user = bob.key.user_id();
    admin.admin(
        &mut w,
        1,
        AdminCommand::MoveUser {
            target: AdminTarget::User(bob_user),
            channel_id: lobby,
        },
    );
    alice.wait_for(&mut w, &mut [&mut admin, &mut bob], |m| {
        matches!(m, ServerMessage::UserLeft { client_id } if *client_id == bob_id).then_some(())
    });
}

#[test]
fn config_validation_rejects_bad_channel_lists() {
    // No `default: true` anywhere is fine since 1.1.5 (the lobby is
    // implicit); the index returned is the lobby's, after the list.
    let config = test_config(vec![open_channel("A", false)]);
    assert_eq!(config.validate_channels().expect("valid"), 1);
    // Two defaults: accepted and ignored, not an error.
    let config = test_config(vec![open_channel("A", true), open_channel("B", true)]);
    assert_eq!(config.validate_channels().expect("valid"), 2);
    // A password or a limit on a flagged channel: an ordinary room.
    let config = test_config(vec![ChannelSettings {
        name: "A".to_string(),
        default: true,
        password: Some("x".to_string()),
        user_limit: Some(4),
    }]);
    assert!(config.validate_channels().is_ok());
    // Empty list.
    let config = test_config(vec![]);
    assert!(config.validate_channels().is_err());
    // Duplicate names.
    let config = test_config(vec![open_channel("A", true), open_channel("A", false)]);
    assert!(config.validate_channels().is_err());
    // Missing key in YAML → a single 'General', plus the lobby at 1.
    let config: Config = serde_yaml::from_str("server:\n  name: test\n").expect("yaml");
    assert_eq!(config.validate_channels().expect("valid"), 1);
    assert_eq!(config.channels[0].name, "General");
    // A 1.0 `authentication:` section and a stale 0.5 key both still
    // parse (ignored: the field is gone, review 2026-10), and the
    // section is never written back.
    let config: Config = serde_yaml::from_str(
        "authentication:\n  secure: true\n  password: pw\nnetwork:\n  bytes_per_tick: 4194304\n",
    )
    .expect("yaml");
    let written = serde_yaml::to_string(&config).expect("serialize");
    assert!(!written.contains("authentication"));
}

#[test]
fn hot_reload_moves_renamed_channel_members_to_default() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        open_channel("Movies", false),
    ]));
    let mut a = w.connect("alice");
    a.join(&mut w, 1, None);
    a.wait_for(&mut w, &mut [], |m| {
        matches!(m, ServerMessage::UserMovedChannel { channel_id: 1, .. }).then_some(())
    });

    // "Movies" becomes "Cinema": same slot, new name ⇒ new channel ⇒
    // members go to the default.
    w.server()
        .apply_channel_config(vec![
            open_channel("Lobby", true),
            open_channel("Cinema", false),
        ])
        .expect("valid list");

    let (channels, memberships) = a.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::ChannelListUpdated {
            channels,
            memberships,
        } => Some((channels.clone(), memberships.clone())),
        _ => None,
    });
    assert_eq!(channels[1].name, "Cinema");
    let lobby = channels.last().expect("the lobby is last").id;
    assert_eq!(
        memberships.get(&a.id),
        Some(&lobby),
        "renamed ⇒ back to the lobby"
    );
}

#[test]
fn hot_reload_password_change_keeps_members_but_gates_new_joins() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        open_channel("Duo", false),
    ]));
    let mut a = w.connect("alice");
    let mut b = w.connect("bob");
    a.join(&mut w, 1, None);
    a.wait_for(&mut w, &mut [&mut b], |m| {
        matches!(m, ServerMessage::UserMovedChannel { channel_id: 1, .. }).then_some(())
    });

    // Duo gains a password. Alice (inside) stays; Bob now needs it.
    w.server()
        .apply_channel_config(vec![
            open_channel("Lobby", true),
            ChannelSettings {
                name: "Duo".to_string(),
                default: false,
                password: Some("sesame".to_string()),
                user_limit: None,
            },
        ])
        .expect("valid list");

    let memberships = b.wait_for(&mut w, &mut [&mut a], |m| match m {
        ServerMessage::ChannelListUpdated { memberships, .. } => Some(memberships.clone()),
        _ => None,
    });
    assert_eq!(
        memberships.get(&a.id),
        Some(&1),
        "existing member never kicked"
    );

    b.join(&mut w, 1, None);
    b.wait_for(&mut w, &mut [&mut a], |m| {
        matches!(
            m,
            ServerMessage::JoinChannelDenied {
                channel_id: 1,
                reason: ChannelDenyReason::WrongPassword,
            }
        )
        .then_some(())
    });
    b.join(&mut w, 1, Some("sesame"));
    let bob = b.id;
    b.wait_for(&mut w, &mut [&mut a], |m| {
        matches!(
            m,
            ServerMessage::UserMovedChannel {
                client_id,
                channel_id: 1
            } if *client_id == bob
        )
        .then_some(())
    });
}

#[test]
fn hot_reload_rederives_channel_scoped_share_visibility() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        open_channel("Movies", false),
    ]));
    let mut sharer = w.connect_member("sharer");
    let mut viewer = w.connect_member("viewer");
    let mut lobbyist = w.connect_member("lobbyist");
    let sharer_id = sharer.id;
    let viewer_id = viewer.id;

    // Sharer + viewer set up a channel-scoped stream in Movies.
    sharer.join(&mut w, 1, None);
    viewer.join(&mut w, 1, None);
    viewer.wait_for(&mut w, &mut [&mut sharer, &mut lobbyist], |m| {
        matches!(
            m,
            ServerMessage::UserMovedChannel {
                client_id,
                channel_id: 1
            } if *client_id == viewer_id
        )
        .then_some(())
    });
    sharer.send(
        &mut w,
        &ClientMessage::ScreenShareStart {
            width: 1280,
            height: 720,
            scope: ShareScope::Channel,
        },
    );
    viewer.wait_for(&mut w, &mut [&mut sharer, &mut lobbyist], |m| {
        matches!(m, ServerMessage::ScreenShareStarted { client_id, .. } if *client_id == sharer_id)
            .then_some(())
    });
    viewer.send(
        &mut w,
        &ClientMessage::SubscribeScreen {
            target_id: sharer_id,
        },
    );
    assert!(
        !lobbyist
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMessage::ScreenShareStarted { .. })),
        "lobby must not see the Movies-scoped stream yet"
    );

    // Movies disappears: sharer AND viewer are sent to the lobby
    // (DECISIONS.md S15), where nobody streams and nobody watches — the
    // stream ends for the viewer, and the lobbyist (in the "Lobby"
    // room, a real room) never learns of it.
    w.server()
        .apply_channel_config(vec![open_channel("Lobby", true)])
        .expect("valid list");

    viewer.wait_for(&mut w, &mut [&mut sharer, &mut lobbyist], |m| {
        matches!(m, ServerMessage::ScreenShareStopped { client_id } if *client_id == sharer_id)
            .then_some(())
    });
    assert!(
        !lobbyist
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMessage::ScreenShareStarted { .. })),
        "the lobby shows nothing"
    );
}

#[test]
fn hot_reload_rejects_invalid_lists_and_keeps_state() {
    let mut w = World::new(test_config(vec![
        open_channel("Lobby", true),
        open_channel("Movies", false),
    ]));
    let mut a = w.connect("alice");
    a.join(&mut w, 1, None);
    a.wait_for(&mut w, &mut [], |m| {
        matches!(m, ServerMessage::UserMovedChannel { channel_id: 1, .. }).then_some(())
    });

    // Empty / duplicate names: both rejected, nothing broadcast.
    assert!(w.server().apply_channel_config(vec![]).is_err());
    assert!(w
        .server()
        .apply_channel_config(vec![open_channel("A", true), open_channel("A", false)])
        .is_err());

    // Membership untouched: joining Movies again is a no-op (no deny,
    // no move), proving the live list survived the bad edits.
    a.inbox.clear();
    a.join(&mut w, 1, None);
    a.send(&mut w, &ClientMessage::Chat("ping".to_string()));
    let (id, ts) = a.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == "ping" => {
            Some((c.id, c.ts))
        }
        _ => None,
    });
    assert!(id > 0, "chat messages carry a server id");
    assert!(ts > 0, "chat messages carry a timestamp");
    assert!(
        !a.inbox.iter().any(|m| matches!(
            m,
            ServerMessage::JoinChannelDenied { .. } | ServerMessage::UserMovedChannel { .. }
        )),
        "state changed after rejected reloads"
    );
}

/// The program itself: the file is read before the logger starts, and
/// what is wrong with it must be in the log all the same.
#[test]
fn a_section_the_server_does_not_read_is_in_the_startup_log() {
    let dir = TempDir::new("config-unknown");
    let path = dir.join("my-server.yaml");
    // An address it cannot listen on: it logs its start, and ends.
    std::fs::write(
        &path,
        "server:\n  host: nowhere\n\
         identity:\n  dir: identity\n\
         persistence:\n  enabled: false\n\
         logging:\n  file: ''\n\
         recordngs:\n  enabled: true\n",
    )
    .expect("config");
    let ran = std::process::Command::new(env!("CARGO_BIN_EXE_server"))
        .arg("--config")
        .arg(&path)
        .current_dir(&*dir)
        .output()
        .expect("the server runs");
    let log = String::from_utf8_lossy(&ran.stderr);
    assert!(!ran.status.success(), "{log}");
    let line = log
        .lines()
        .find(|l| l.contains("`recordngs:`"))
        .unwrap_or_else(|| panic!("not in the log:\n{log}"));
    assert!(
        line.contains("WARN") && line.contains(&path.display().to_string()),
        "{line}"
    );
}

/// The watched config's channel list applies on a live server, and the
/// sessions are told — on a server that sleeps on `next_wake` between
/// passes, as the real one does.
#[test]
fn a_reloaded_config_rebuilds_the_channel_list() {
    let dir = TempDir::new("config-reload");
    let path = dir.join("server.yaml");
    test_config(vec![
        open_channel("Lobby", true),
        open_channel("Ops", false),
    ])
    .save_to_file(&path)
    .expect("save");
    let mut w = World::new(Config::from_file(&path).expect("load").0);
    w.server().watch_config_file(path.clone());
    let mut alice = w.connect_member("alice");
    alice.inbox.clear();

    let (mut edited, _) = Config::from_file(&path).expect("load");
    edited.channels.push(open_channel("Games", false));
    edited.save_to_file(&path).expect("save");
    // A coarse file clock must still see a new time.
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|f| f.set_modified(std::time::SystemTime::now() + Duration::from_secs(5)))
        .expect("mtime");

    // Within a config check (3 s) and a margin, waking only when the
    // server asks to.
    let until = w.net.now() + Duration::from_secs(5);
    let mut names = None;
    while names.is_none() && w.net.now() < until {
        w.pump_on_wake(&mut [&mut alice]);
        names = alice.inbox.iter().find_map(|m| match m {
            ServerMessage::ChannelListUpdated { channels, .. } => {
                Some(channels.iter().map(|c| c.name.clone()).collect::<Vec<_>>())
            }
            _ => None,
        });
    }
    let names = names.expect("the reload reached the session");
    assert!(names.iter().any(|n| n == "Games"), "{names:?}");
    assert!(names.iter().any(|n| n == "Ops"), "{names:?}");
}

#[test]
fn a_channel_timer_runs_from_the_first_join_to_the_last_leave() {
    let mut w = World::new(test_config(vec![
        open_channel("General", true),
        open_channel("Games", false),
    ]));
    let mut alice = w.connect("alice");
    alice.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::ChannelClock {
            channel_id: 0,
            running_ms: Some(0),
        } => Some(()),
        _ => None,
    });
    w.settle(&mut [&mut alice], Duration::from_secs(3));
    // A newcomer is told how long it has run, from the server's clock.
    let mut bob = w.connect_lobby("bob");
    let ms = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::ChannelClock {
            channel_id: 0,
            running_ms: Some(ms),
        } => Some(*ms),
        _ => None,
    });
    assert!((3_000..4_000).contains(&ms), "{ms}");
    // The last one out stops it, and the room it went to starts.
    alice.inbox.clear();
    alice.join(&mut w, 1, None);
    alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::ChannelClock {
            channel_id: 0,
            running_ms: None,
        } => Some(()),
        _ => None,
    });
    alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::ChannelClock {
            channel_id: 1,
            running_ms: Some(0),
        } => Some(()),
        _ => None,
    });
}

/// Both go by the channel's name, so a rename has to take them along:
/// a timer that starts again from nothing is wrong, and a recording
/// that ends there loses the rest of the meeting.
#[test]
fn a_renamed_channel_keeps_its_timer_and_its_recording() {
    let dir = TempDir::new("recording-rename");
    let (mut w, mut admin) =
        World::with_owner(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect_member("alice");
    let mut spec = ChannelSpec {
        name: "Games".to_string(),
        password: None,
        user_limit: None,
        min_role: None,
        permanent: true,
        afk_after_min: None,
    };
    admin.send(&mut w, &ClientMessage::CreateChannel(spec.clone()));
    let games = alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. } => {
            channels.iter().find(|c| c.name == "Games").map(|c| c.id)
        }
        _ => None,
    });
    admin.join(&mut w, games, None);
    alice.join(&mut w, games, None);
    w.settle(&mut [&mut admin, &mut alice], Duration::from_millis(500));
    admin.send(&mut w, &ClientMessage::StartRecording { channel_id: games });
    let rec_id = alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::RecordingStarted { rec_id, .. } => Some(*rec_id),
        _ => None,
    });
    w.settle(&mut [&mut admin, &mut alice], Duration::from_secs(3));

    alice.inbox.clear();
    spec.name = "Board games".to_string();
    admin.send(
        &mut w,
        &ClientMessage::EditChannel {
            channel_id: games,
            spec,
        },
    );
    let renamed = alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::ChannelListUpdated { channels, .. } => channels
            .iter()
            .find(|c| c.name == "Board games")
            .map(|c| c.id),
        _ => None,
    });
    w.settle(&mut [&mut admin, &mut alice], Duration::from_secs(1));

    let clocks: Vec<Option<u64>> = alice
        .inbox
        .iter()
        .filter_map(|m| match m {
            ServerMessage::ChannelClock {
                channel_id,
                running_ms,
            } if *channel_id == renamed => Some(*running_ms),
            _ => None,
        })
        .collect();
    assert!(
        !clocks.is_empty() && clocks.iter().all(|ms| ms.is_some_and(|ms| ms >= 3_000)),
        "the timer went on: {clocks:?}"
    );
    assert!(alice.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::RecordingStarted { channel_id, rec_id: id, elapsed_ms, .. }
            if *channel_id == renamed && *id == rec_id && *elapsed_ms >= 3_000
    )));
    assert!(!alice
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::RecordingStopped { .. })));

    // It is still the same one: it stops when told to, and its card has
    // the name it started under, as the store does.
    admin.send(
        &mut w,
        &ClientMessage::StopRecording {
            channel_id: renamed,
        },
    );
    let reason = alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::RecordingStopped {
            rec_id: id, reason, ..
        } if *id == rec_id => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, protocol::recording::RecordingStopReason::Stopped);
    let item = alice.wait_real(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::RecordingReady { item } => Some(item.clone()),
        _ => None,
    });
    assert_eq!((item.rec_id, item.channel.as_str()), (rec_id, "Games"));
}

#[test]
fn a_full_servers_snapshot_fits_one_message_at_the_shipped_limits() {
    // The shipped config's 256 sessions, a long greeting, and as many
    // channels as config may name: a newcomer still gets its `Init`.
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.network.max_clients = 256;
    config.server.greeting_message = "g".repeat(1024);
    let mut w = World::new(config);
    assert!(w.server().snapshot_fits(None));
}
