//! The admin panel's listings, and the CLI beside a running server.

use std::time::{Duration, Instant};

use protocol::permissions::{self, ROLE_ADMIN, ROLE_GUEST, ROLE_MEMBER};
use protocol::{
    features, AdminCommand, AdminError, AdminOutcome, Auth, ClientId, ClientMessage, ConvRef,
    RemovedKind, RestrictionKind, ServerMessage,
};
use server::policy::Restriction;

use crate::common::{
    open_channel, persistent_config, post_file, test_config, wait_for_rows, TempDir, TestClient,
    World,
};
use crate::db::stored_message_count;

/// Review P0-1: a listing longer than one message. A session that
/// joins pages gets every row behind one result; an older one gets the
/// first message's worth, as it always did — and not an empty panel.
#[test]
fn a_long_admin_listing_arrives_in_pages_and_an_older_client_gets_the_first() {
    const CODES: usize = 1500;
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    for _ in 0..CODES {
        w.invite(ROLE_GUEST);
    }
    let mut admin = w.connect_owner();
    let key = admin.key.clone();

    // Numbered by hand: the pages ahead of the answer carry its id.
    admin.admin(&mut w, 1, AdminCommand::ListInvites);
    let Ok(AdminOutcome::Invites(last)) = admin.admin_result(&mut w, &mut [], 1) else {
        panic!("no list");
    };
    let mut codes: Vec<String> = Vec::new();
    let mut pages = 0;
    for m in &admin.inbox {
        if let ServerMessage::AdminRows {
            request_id: 1,
            rows: AdminOutcome::Invites(rows),
        } = m
        {
            pages += 1;
            codes.extend(rows.iter().map(|r| r.code.clone()));
        }
    }
    codes.extend(last.iter().map(|r| r.code.clone()));
    assert!(pages >= 2, "{pages} pages ahead of the result");
    assert!(codes.len() >= CODES + 2, "{} codes listed", codes.len());
    let distinct: std::collections::HashSet<&String> = codes.iter().collect();
    assert_eq!(distinct.len(), codes.len(), "no row twice");

    // The same admin on a client from before the bit.
    admin.leave(&mut w);
    let mut older = w.open();
    older.key = key;
    older.features = features::CLIENT_1_1 & !features::ADMIN_PAGES;
    w.admission(&mut older, "mpw", Auth::Key).expect("admitted");
    let Ok(AdminOutcome::Invites(first)) =
        older.admin_ask(&mut w, &mut [], AdminCommand::ListInvites)
    else {
        panic!("no list");
    };
    assert!(
        !older
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMessage::AdminRows { .. })),
        "a client that cannot join pages is sent none"
    );
    assert!(!first.is_empty() && first.len() < codes.len());
    let first: Vec<&String> = first.iter().map(|r| &r.code).collect();
    assert_eq!(first, codes.iter().take(first.len()).collect::<Vec<_>>());
}

#[test]
fn a_ban_written_by_the_cli_lands_on_a_live_session() {
    let dir = TempDir::new("cli-ban");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect("alice");
    let alice_user = alice.key.user_id();
    // Her row must be on disk before the CLI looks her up.
    wait_for_rows(&mut w);

    let db = dir.join("baucord.db");
    let (found, _) = server::persistence::cli_find_user(&db, "ALICE").expect("by name");
    assert_eq!(found, alice_user);
    let id = server::persistence::cli_restrict(
        &db,
        Restriction {
            id: 0,
            user_id: Some(alice_user),
            key_hash: None,
            ip: None,
            kind: RestrictionKind::Server,
            until: None,
            reason: "from the box".to_string(),
            by: None,
            created_at: 0,
        },
    )
    .expect("cli restrict");
    assert_eq!(id, 1);

    // The running server polls data_version every 2 s of real time.
    alice.wait_real(&mut w, &mut [], |m| match m {
        ServerMessage::Removed {
            kind: RemovedKind::Banned { until: None },
            reason,
            ..
        } if reason == "from the box" => Some(()),
        _ => None,
    });
    assert!(server::persistence::cli_lift_restriction(&db, id).expect("lift"));
}

/// A mute from the CLI is told to the person, and so is its lift: the
/// client learns a mute only from `Restricted`, and the reload used to
/// apply it without a word.
#[test]
fn a_cli_mute_and_its_lift_are_told_to_the_session() {
    let dir = TempDir::new("cli-mute");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect("alice");
    let alice_user = alice.key.user_id();
    wait_for_rows(&mut w);
    let db = dir.join("baucord.db");
    let id = server::persistence::cli_restrict(
        &db,
        Restriction {
            id: 0,
            user_id: Some(alice_user),
            key_hash: None,
            ip: None,
            kind: RestrictionKind::Voice,
            until: None,
            reason: "too loud".to_string(),
            by: None,
            created_at: 0,
        },
    )
    .expect("cli restrict");
    // The running server polls data_version every 2 s of real time.
    alice.wait_real(&mut w, &mut [], |m| {
        matches!(m, ServerMessage::Restricted { kind: RestrictionKind::Voice, reason, .. }
            if reason == "too loud")
        .then_some(())
    });
    assert!(server::persistence::cli_lift_restriction(&db, id).expect("lift"));
    alice.wait_real(&mut w, &mut [], |m| match m {
        ServerMessage::RestrictionLifted {
            kind: RestrictionKind::Voice,
        } => Some(()),
        _ => None,
    });
}

#[test]
fn custom_roles_come_from_the_cli_and_reach_the_room() {
    use server::persistence::{
        cli_find_user, cli_role_create, cli_role_delete, cli_role_edit, cli_set_roles, RoleEdit,
    };
    let dir = TempDir::new("custom-roles");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect("alice");
    let alice_user = alice.key.user_id();

    // The table arrives on join: the built-ins and migration 8's
    // `recorder`, in rank order. (A new database had lost that role:
    // the list was the four built-ins.)
    let names = alice.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::RoleList { roles } => {
            Some(roles.iter().map(|r| r.name.clone()).collect::<Vec<_>>())
        }
        _ => None,
    });
    assert_eq!(names, ["guest", "recorder", "member", "organizer", "admin"]);
    wait_for_rows(&mut w);
    let db = dir.join("baucord.db");

    // The rules: a strict name, never the admin bit, and built-ins stay
    // as the binary says. The rank follows the set: everything a
    // member has sits just above members.
    let streamer = permissions::MEMBER_PERMISSIONS | permissions::MANAGE_CHANNELS;
    assert!(cli_role_create(&db, "Streamer", streamer, "", 0).is_err());
    assert!(cli_role_create(&db, "member", streamer, "", 0).is_err());
    assert!(cli_role_create(&db, "gods", streamer | permissions::ADMIN, "", 0).is_err());
    assert!(
        cli_role_create(&db, "odd", streamer, "unicorn", 0).is_err(),
        "icon list"
    );
    assert!(cli_role_edit(&db, "member", &RoleEdit::default()).is_err());
    let id = cli_role_create(&db, "streamer", streamer, "star", 0x00E0_6C75).expect("create");
    assert!(id > ROLE_ADMIN);
    assert!(
        cli_role_create(&db, "streamer", streamer, "", 0).is_err(),
        "name taken"
    );
    let rank = permissions::derived_rank(streamer);
    assert!(rank > permissions::RANK_MEMBER && rank < permissions::RANK_ORGANIZER);

    // Grant it to alice by name; her session follows within the poll.
    let (found, _) = cli_find_user(&db, "alice").expect("alice on disk");
    assert_eq!(found, alice_user);
    cli_set_roles(&db, &alice_user, &[id]).expect("grant");
    alice.wait_real(&mut w, &mut [], |m| {
        matches!(m, ServerMessage::Session { permissions, .. } if *permissions == streamer)
            .then_some(())
    });
    alice.wait_real(&mut w, &mut [], |m| {
        matches!(m, ServerMessage::RoleList { roles }
            if roles.iter().any(|r| r.id == id && r.name == "streamer" && r.rank == rank
                && r.icon == "star" && r.color == 0x00E0_6C75))
        .then_some(())
    });
    assert!(w.server().policy().users[&alice_user].roles.contains(&id));

    // Renamed in place, and the rank follows a bigger set; then
    // deleted, and she has nothing.
    let bigger = streamer | permissions::CREATE_CHANNELS | permissions::MANAGE_OWN_CHANNELS;
    let edit = RoleEdit {
        name: Some("caster".into()),
        permissions: Some(bigger),
        icon: Some("crown".into()),
        color: None,
    };
    assert_eq!(cli_role_edit(&db, "streamer", &edit).expect("edit"), id);
    w.wait_real(
        &mut [&mut alice],
        "the edit never reached the server",
        |w, _| {
            let role = w.server().policy().roles.get(&id)?;
            (role.name == "caster"
                && role.rank > permissions::RANK_ORGANIZER
                && role.rank < permissions::RANK_ADMIN)
                .then_some(())
        },
    );
    let (_, name) = cli_role_delete(&db, "caster").expect("delete");
    assert_eq!(name, "caster");
    w.wait_real(
        &mut [&mut alice],
        "the deletion never reached the server",
        |w, _| {
            let policy = w.server().policy();
            (policy.users[&alice_user].roles.is_empty() && !policy.roles.contains_key(&id))
                .then_some(())
        },
    );
}

#[test]
fn the_panel_manages_roles_and_blobs_and_reads_the_audit() {
    let dir = TempDir::new("panel");
    let (mut w, mut admin) =
        World::with_owner(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect_member("alice");

    // A role from the panel: created with the same rules as the CLI,
    // announced to the room, edited, then deleted.
    assert!(matches!(
        admin.admin_ask(
            &mut w,
            &mut [&mut alice],
            AdminCommand::CreateRole {
                name: "Streamer".into(),
                permissions: permissions::MEMBER_PERMISSIONS,
                icon: String::new(),
                color: 0,
            }
        ),
        Err(AdminError::Invalid(_))
    ));
    let Ok(AdminOutcome::RoleCreated(id)) = admin.admin_ask(
        &mut w,
        &mut [&mut alice],
        AdminCommand::CreateRole {
            name: "streamer".into(),
            permissions: permissions::MEMBER_PERMISSIONS | permissions::SHARE,
            icon: "zap".into(),
            color: 0x007E_D321,
        },
    ) else {
        panic!("role not created");
    };
    alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::RoleList { roles } if roles.iter().any(|r| r.id == id) => Some(()),
        _ => None,
    });
    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::EditRole {
            role: id,
            name: Some("caster".into()),
            permissions: None,
            icon: None,
            color: None,
        },
    );
    assert_eq!(w.server().policy().roles[&id].name, "caster");
    assert!(
        matches!(
            admin.admin_ask(
                &mut w,
                &mut [&mut alice],
                AdminCommand::EditRole {
                    role: ROLE_MEMBER,
                    name: Some("members".into()),
                    permissions: None,
                    icon: None,
                    color: None,
                }
            ),
            Err(AdminError::Invalid(_))
        ),
        "built-ins stay"
    );
    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::DeleteRole { role: id },
    );
    assert!(!w.server().policy().roles.contains_key(&id));

    // Stats and the audit are the admin's; a member gets refused.
    let Ok(AdminOutcome::Stats(stats)) =
        admin.admin_ask(&mut w, &mut [&mut alice], AdminCommand::ServerStats)
    else {
        panic!("no stats");
    };
    assert_eq!(stats.online, 2);
    assert!(stats.persistent);
    alice.admin_err(
        &mut w,
        &mut [&mut admin],
        AdminCommand::ServerStats,
        AdminError::NoPermission,
    );
    wait_for_rows(&mut w);
    let Ok(AdminOutcome::Audit(entries)) = admin.admin_ask(
        &mut w,
        &mut [&mut alice],
        AdminCommand::AuditLog {
            before: None,
            limit: 50,
        },
    ) else {
        panic!("no audit");
    };
    assert!(entries
        .iter()
        .any(|e| e.action == "role.create" && e.actor.as_deref() == Some("mpw")));
    assert!(entries.iter().any(|e| e.action == "role.delete"));
    assert!(
        entries.windows(2).all(|p| p[0].id > p[1].id),
        "newest first"
    );

    // Blobs: listed with their uploader, deleted from the panel.
    let (_, blob) = post_file(
        &mut alice,
        &mut w,
        &mut [&mut admin],
        20,
        "readme.md",
        "text/plain",
        b"hello there",
        ConvRef::General,
    )
    .expect("posted");
    let Ok(AdminOutcome::Blobs(blobs)) =
        admin.admin_ask(&mut w, &mut [&mut alice], AdminCommand::ListBlobs)
    else {
        panic!("no blobs");
    };
    let listed = blobs
        .iter()
        .find(|b| b.blob_id == blob)
        .expect("the file is listed");
    assert_eq!(listed.created_by.as_deref(), Some("alice"));
    assert_eq!(listed.refs, 1);
    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::DeleteBlob { blob_id: blob },
    );
    assert!(!w.server().policy().blobs.contains_key(&blob));
    alice.send(&mut w, &ClientMessage::FetchBlob { blob_id: blob });
    alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::BlobMissing { blob_id } if *blob_id == blob => Some(()),
        _ => None,
    });
}

#[test]
fn a_code_minted_by_the_cli_is_picked_up_by_the_running_server() {
    let dir = TempDir::new("cli");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let (code, _) = server::persistence::cli_create_invite(
        &dir.join("baucord.db"),
        ROLE_MEMBER,
        Some(60 * 60 * 1000),
        Some(1),
    )
    .expect("cli invite");
    // The persistence thread polls `data_version` every 2 s of real time.
    w.wait_real(&mut [], "server never noticed the CLI's write", |w, _| {
        w.server()
            .policy()
            .invites
            .contains_key(&code)
            .then_some(())
    });
    let joined = w.connect_as("cli guest", Auth::Invite { code });
    assert_eq!(
        joined.session().expect("session").1,
        permissions::MEMBER_PERMISSIONS
    );
}

/// `server user purge` while the server runs: the
/// person's messages leave the replay ring and everyone's screen with
/// the reload, not after 200 newer messages pushed them out.
#[test]
fn a_purge_by_the_cli_takes_the_messages_off_the_live_server() {
    let dir = TempDir::new("cli-purge");
    let db = dir.join("baucord.db");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect("alice");
    let mut troll = w.connect("troll");
    let troll_user = troll.key.user_id();
    troll.send(&mut w, &ClientMessage::Chat("garbage".to_string()));
    alice.wait_for(&mut w, &mut [&mut troll], |m| {
        matches!(m, ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == "garbage").then_some(())
    });
    // On disk before the CLI looks for the account.
    w.wait_real(
        &mut [&mut alice, &mut troll],
        "the message never reached disk",
        |_, _| {
            (server::persistence::cli_find_user(&db, "troll").is_ok()
                && stored_message_count(&dir) > 0)
                .then_some(())
        },
    );

    server::persistence::cli_purge(&db, &troll_user).expect("purge");
    // The persistence thread polls `data_version` every 2 s of real time.
    alice.wait_real(&mut w, &mut [&mut troll], |m| {
        matches!(m, ServerMessage::MessageDeleted { .. }).then_some(())
    });
    let mut carol = w.connect("carol");
    w.settle(&mut [&mut carol, &mut alice], Duration::from_millis(300));
    assert!(
        carol.inbox.iter().all(|m| match m {
            ServerMessage::History { messages, .. } => messages.iter().all(|x| x.text != "garbage"),
            _ => true,
        }),
        "a newcomer is still replayed the purged message"
    );
}

/// What a policy reload sends a client: the roster lines (whose), and
/// how many `Session` and `RoleList` messages.
fn reload_messages(c: &TestClient) -> (Vec<ClientId>, usize, usize) {
    let mut details = Vec::new();
    let (mut sessions, mut role_lists) = (0, 0);
    for m in &c.inbox {
        match m {
            ServerMessage::UserDetails { client_id, .. } => details.push(*client_id),
            ServerMessage::Session { .. } => sessions += 1,
            ServerMessage::RoleList { .. } => role_lists += 1,
            _ => {}
        }
    }
    (details, sessions, role_lists)
}

#[test]
fn cli_listings_reload_nothing_and_message_nobody() {
    // Every CLI open re-synced the built-in roles and truncated the WAL
    // on close, so `server user list` read as a change: the server
    // reloaded every table and sent N² messages.
    let dir = TempDir::new("cli-listings");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    // Bob's arrival still on its way to alice.
    w.settle(&mut [&mut alice, &mut bob], Duration::from_millis(500));
    wait_for_rows(&mut w);
    let before = w.server().persistence().stats().external_changes;
    alice.inbox.clear();
    bob.inbox.clear();

    let db = dir.join("baucord.db");
    let (found, policy) = server::persistence::cli_find_user(&db, "alice").expect("by name");
    assert_eq!(found, alice.key.user_id());
    assert_eq!(policy.users.len(), 2);
    server::persistence::cli_load_policy(&db).expect("user list");
    assert!(!server::persistence::cli_list_invites(&db)
        .expect("invite list")
        .is_empty());
    server::persistence::cli_telemetry(&db, &found, 0, 10).expect("telemetry");
    assert!(server::persistence::check(&db).expect("db check").is_ok());

    // Past the 2 s poll, twice.
    let until = Instant::now() + Duration::from_millis(4500);
    while Instant::now() < until {
        w.pump(&mut [&mut alice, &mut bob]);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(w.server().persistence().stats().external_changes, before);
    for c in [&alice, &bob] {
        assert_eq!(reload_messages(c), (Vec::new(), 0, 0), "{:?}", c.inbox);
    }
}

#[test]
fn a_cli_grant_messages_only_what_changed() {
    let dir = TempDir::new("cli-grant-diff");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect("alice");
    let mut bob = w.connect("bob");
    let mut carol = w.connect("carol");
    // The arrivals still on their way to the others.
    w.settle(
        &mut [&mut alice, &mut bob, &mut carol],
        Duration::from_millis(500),
    );
    wait_for_rows(&mut w);
    for c in [&mut alice, &mut bob, &mut carol] {
        c.inbox.clear();
    }

    let db = dir.join("baucord.db");
    let alice_user = alice.key.user_id();
    server::persistence::cli_set_roles(&db, &alice_user, &[ROLE_MEMBER]).expect("grant");
    alice.wait_real(&mut w, &mut [&mut bob, &mut carol], |m| {
        matches!(m, ServerMessage::Session { permissions, .. }
            if *permissions == permissions::MEMBER_PERMISSIONS)
        .then_some(())
    });
    w.settle(
        &mut [&mut alice, &mut bob, &mut carol],
        Duration::from_millis(200),
    );

    // Alice's roster line to everyone, her own permission set to her,
    // and the role table to nobody: it did not change.
    let alice_id = alice.id;
    assert_eq!(reload_messages(&alice), (vec![alice_id], 1, 0));
    assert_eq!(reload_messages(&bob), (vec![alice_id], 0, 0));
    assert_eq!(reload_messages(&carol), (vec![alice_id], 0, 0));
}
