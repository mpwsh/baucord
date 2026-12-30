//! Profiles, avatars and renames (spec §7, §7.1).

use std::sync::Arc;
use std::time::Duration;

use protocol::permissions::{self, ROLE_MEMBER};
use protocol::{AdminCommand, AdminTarget, Auth, ClientMessage, RestrictionKind, ServerMessage};
use transport::ClientKey;

use crate::common::{
    open_channel, persistent_config, png_blob, test_config, wait_for_rows, TempDir, TestClient,
    World,
};

pub fn set_profile(
    client: &mut TestClient,
    w: &mut World,
    color: Option<u32>,
    avatar: Option<[u8; 32]>,
) {
    // `wait_for` does not consume: an earlier verdict must not be
    // mistaken for this attempt's.
    let me = client.key.user_id();
    client.inbox.retain(|m| {
        !matches!(m, ServerMessage::ProfileDenied { .. })
            && !matches!(m, ServerMessage::ProfileUpdated { user_id, .. } if *user_id == me)
    });
    client.send(
        w,
        &ClientMessage::SetProfile(protocol::Profile {
            name_color: color,
            name_style: protocol::NameStyle::Bold,
            avatar,
        }),
    );
}

pub fn profile_verdict(
    client: &mut TestClient,
    w: &mut World,
    others: &mut [&mut TestClient],
) -> Result<protocol::Profile, protocol::ProfileDenyReason> {
    let me = client.key.user_id();
    client.wait_for(w, others, |m| match m {
        ServerMessage::ProfileUpdated { user_id, profile } if *user_id == me => {
            Some(Ok(profile.clone()))
        }
        ServerMessage::ProfileDenied { reason } => Some(Err(*reason)),
        _ => None,
    })
}

#[test]
fn profiles_reach_everyone_and_late_joiners() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let alice_user = alice.key.user_id();
    set_profile(&mut alice, &mut w, Some(0x00E0_6C75), None);
    let seen = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::ProfileUpdated { user_id, profile } if *user_id == alice_user => {
            Some(profile.clone())
        }
        _ => None,
    });
    assert_eq!(seen.name_color, Some(0x00E0_6C75));
    assert_eq!(seen.name_style, protocol::NameStyle::Bold);
    assert!(profile_verdict(&mut alice, &mut w, &mut [&mut bob]).is_ok());

    // A late joiner learns everyone's look with the roster.
    let mut carol = w.connect("carol");
    let alice_id = alice.id;
    let at_join = carol.wait_for(&mut w, &mut [&mut alice, &mut bob], |m| match m {
        ServerMessage::UserProfile { client_id, profile } if *client_id == alice_id => {
            Some(profile.clone())
        }
        _ => None,
    });
    assert_eq!(at_join.name_color, Some(0x00E0_6C75));
}

#[test]
fn the_gold_band_and_low_contrast_are_the_servers_call() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    set_profile(&mut alice, &mut w, Some(0x00FF_D700), None);
    assert_eq!(
        profile_verdict(&mut alice, &mut w, &mut [&mut admin]),
        Err(protocol::ProfileDenyReason::ReservedColor)
    );
    set_profile(&mut alice, &mut w, Some(0x0020_2020), None);
    assert_eq!(
        profile_verdict(&mut alice, &mut w, &mut [&mut admin]),
        Err(protocol::ProfileDenyReason::LowContrast)
    );
    // Refusals do not count against the rate limit: a good color lands.
    set_profile(&mut alice, &mut w, Some(0x004A_9AE0), None);
    assert!(profile_verdict(&mut alice, &mut w, &mut [&mut admin]).is_ok());
    // Gold is an admin's to take.
    set_profile(&mut admin, &mut w, Some(0x00FF_D700), None);
    let gold = profile_verdict(&mut admin, &mut w, &mut [&mut alice]).expect("admin gold");
    assert_eq!(gold.name_color, Some(0x00FF_D700));
}

#[test]
fn gold_is_a_permission_of_its_own() {
    use server::persistence::{cli_role_create, cli_set_roles};
    let dir = TempDir::new("gold-permission");
    let (mut w, mut admin) =
        World::with_owner(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect_member("alice");
    let alice_user = alice.key.user_id();
    wait_for_rows(&mut w);
    let db = dir.join("baucord.db");
    // "Everything but gold": an administrator's powers without the band.
    let everything = permissions::CUSTOM_ROLE_PERMISSIONS & !permissions::GOLD_NAME;
    assert!(permissions::has(everything, permissions::BAN));
    let id = cli_role_create(&db, "steward", everything, "", 0).expect("create");
    cli_set_roles(&db, &alice_user, &[id]).expect("grant");
    alice.wait_real(&mut w, &mut [&mut admin], |m| {
        matches!(m, ServerMessage::Session { permissions, .. } if *permissions == everything)
            .then_some(())
    });
    // She may ban, but not wear gold.
    set_profile(&mut alice, &mut w, Some(0x00FF_D700), None);
    assert_eq!(
        profile_verdict(&mut alice, &mut w, &mut [&mut admin]),
        Err(protocol::ProfileDenyReason::ReservedColor)
    );
}

#[test]
fn profile_changes_are_rate_limited() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    set_profile(&mut alice, &mut w, Some(0x00E0_6C75), None);
    assert!(profile_verdict(&mut alice, &mut w, &mut []).is_ok());
    set_profile(&mut alice, &mut w, Some(0x004A_9AE0), None);
    assert_eq!(
        profile_verdict(&mut alice, &mut w, &mut []),
        Err(protocol::ProfileDenyReason::RateLimited)
    );
    w.settle(&mut [&mut alice], Duration::from_secs(31));
    set_profile(&mut alice, &mut w, Some(0x004A_9AE0), None);
    assert!(profile_verdict(&mut alice, &mut w, &mut []).is_ok());
}

/// A small animated GIF sent as a picture (1.5.2): it was refused as
/// the wrong type, because pictures took the avatar's list of types.
/// It uploads, and is kept as what it is; it still cannot be an avatar.
#[test]
fn a_gif_picture_uploads_but_is_never_an_avatar() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&[16, 0, 16, 0]);
    gif.extend(std::iter::repeat_n(7u8, 4 * 1024));

    let blob_id = alice.upload_blob(&mut w, 1, "image/gif", &gif);
    let done = alice.wait_for(&mut w, &mut [], |m| match m {
        ServerMessage::UploadDone {
            upload_id: 1,
            blob_id,
        } => Some(*blob_id),
        ServerMessage::UploadRejected { reason, .. } => panic!("rejected: {reason:?}"),
        _ => None,
    });
    assert_eq!(done, blob_id);

    set_profile(&mut alice, &mut w, None, Some(blob_id));
    assert_eq!(
        profile_verdict(&mut alice, &mut w, &mut []),
        Err(protocol::ProfileDenyReason::BadAvatar)
    );
}

#[test]
fn an_avatar_uploads_once_and_reaches_everyone() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let alice_user = alice.key.user_id();
    let picture = png_blob(3, 8 * 1024);

    // Upload, then point the profile at the hash.
    let blob_id = alice.upload_blob(&mut w, 1, "image/png", &picture);
    let done = alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::UploadDone {
            upload_id: 1,
            blob_id,
        } => Some(*blob_id),
        ServerMessage::UploadRejected { reason, .. } => panic!("rejected: {reason:?}"),
        _ => None,
    });
    assert_eq!(done, blob_id);
    set_profile(&mut alice, &mut w, None, Some(blob_id));
    let seen = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::ProfileUpdated { user_id, profile } if *user_id == alice_user => {
            Some(profile.clone())
        }
        _ => None,
    });
    assert_eq!(seen.avatar, Some(blob_id));

    // Bob fetches it and gets the very bytes back.
    bob.send(&mut w, &ClientMessage::FetchBlob { blob_id });
    w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(2));
    assert_eq!(
        bob.blob_received(&blob_id).as_deref(),
        Some(picture.as_slice())
    );

    // The same bytes again: acknowledged, never transferred.
    alice.send(
        &mut w,
        &ClientMessage::UploadBegin {
            upload_id: 2,
            name: "again.png".into(),
            mime: "image/png".into(),
            size: u32::try_from(picture.len()).unwrap(),
            sha256: blob_id,
        },
    );
    let needed = alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::UploadAccept {
            upload_id: 2,
            needed,
        } => Some(*needed),
        _ => None,
    });
    assert!(!needed, "a known hash needs no transfer");

    // Over the avatar cap: refused at the announcement.
    let huge = png_blob(4, 300 * 1024);
    alice.send(
        &mut w,
        &ClientMessage::UploadBegin {
            upload_id: 3,
            name: "huge.png".into(),
            mime: "image/png".into(),
            size: u32::try_from(huge.len()).unwrap(),
            sha256: transport::sha256::digest(&huge),
        },
    );
    let why = alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::UploadRejected {
            upload_id: 3,
            reason,
        } => Some(*reason),
        _ => None,
    });
    assert_eq!(why, protocol::UploadRejectReason::TooLarge);

    // A hash that does not match the bytes: refused once whole.
    let other = png_blob(5, 4 * 1024);
    alice.send(
        &mut w,
        &ClientMessage::UploadBegin {
            upload_id: 4,
            name: "liar.png".into(),
            mime: "image/png".into(),
            size: u32::try_from(other.len()).unwrap(),
            sha256: [9u8; 32],
        },
    );
    alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::UploadAccept { upload_id: 4, .. } => Some(()),
        _ => None,
    });
    alice.send_blob_chunks(&mut w, 4, &other);
    let why = alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::UploadRejected {
            upload_id: 4,
            reason,
        } => Some(*reason),
        _ => None,
    });
    assert_eq!(why, protocol::UploadRejectReason::HashMismatch);

    // A profile pointing at a hash the server never saw.
    w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(31));
    set_profile(&mut alice, &mut w, None, Some([9u8; 32]));
    assert_eq!(
        profile_verdict(&mut alice, &mut w, &mut [&mut bob]),
        Err(protocol::ProfileDenyReason::BadAvatar)
    );
}

#[test]
fn an_admin_resets_and_locks_a_profile() {
    let (mut w, mut admin) = World::with_owner(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let alice_user = alice.key.user_id();
    set_profile(&mut alice, &mut w, Some(0x00E0_6C75), None);
    assert!(profile_verdict(&mut alice, &mut w, &mut [&mut admin]).is_ok());

    alice.inbox.clear();
    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::ResetProfile {
            target: AdminTarget::User(alice_user),
            lock: true,
        },
    );
    let cleared = alice.wait_for(&mut w, &mut [&mut admin], |m| match m {
        ServerMessage::ProfileUpdated { user_id, profile } if *user_id == alice_user => {
            Some(profile.clone())
        }
        _ => None,
    });
    assert_eq!(cleared, protocol::Profile::default());
    alice.wait_for(&mut w, &mut [&mut admin], |m| {
        matches!(
            m,
            ServerMessage::Restricted {
                kind: RestrictionKind::Profile,
                ..
            }
        )
        .then_some(())
    });
    set_profile(&mut alice, &mut w, Some(0x004A_9AE0), None);
    assert_eq!(
        profile_verdict(&mut alice, &mut w, &mut [&mut admin]),
        Err(protocol::ProfileDenyReason::Locked)
    );

    // Lifted like any restriction; the rate limit still counts from
    // the last change that landed.
    admin.admin_ok(
        &mut w,
        &mut [&mut alice],
        AdminCommand::Unmute {
            target: AdminTarget::User(alice_user),
            kind: RestrictionKind::Profile,
        },
    );
    w.settle(&mut [&mut alice, &mut admin], Duration::from_secs(31));
    set_profile(&mut alice, &mut w, Some(0x004A_9AE0), None);
    assert!(profile_verdict(&mut alice, &mut w, &mut [&mut admin]).is_ok());
}

#[test]
fn a_rename_reaches_every_roster_and_keeps_names_unique() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let alice_id = alice.id;
    alice.send(
        &mut w,
        &ClientMessage::SetNickname {
            name: "alicia".into(),
        },
    );
    let renamed = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UserRenamed { client_id, name } if *client_id == alice_id => {
            Some(name.clone())
        }
        _ => None,
    });
    assert_eq!(renamed, "alicia");
    assert_eq!(
        w.server().policy().users[&alice.key.user_id()].name,
        "alicia"
    );

    // Bob's name, in any case, is taken; one rename per 30 s. Earlier
    // verdicts are cleared before each attempt (`wait_for` does not
    // consume).
    w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(31));
    alice
        .inbox
        .retain(|m| !matches!(m, ServerMessage::RenameDenied { .. }));
    alice.send(&mut w, &ClientMessage::SetNickname { name: "BOB".into() });
    let why = alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::RenameDenied { reason } => Some(*reason),
        _ => None,
    });
    assert_eq!(why, protocol::RenameDenyReason::Taken);
    alice.send(&mut w, &ClientMessage::SetNickname { name: "ali".into() });
    alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::UserRenamed { client_id, name }
            if *client_id == alice_id && name == "ali" =>
        {
            Some(())
        }
        _ => None,
    });
    alice
        .inbox
        .retain(|m| !matches!(m, ServerMessage::RenameDenied { .. }));
    alice.send(&mut w, &ClientMessage::SetNickname { name: "al".into() });
    let why = alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::RenameDenied { reason } => Some(*reason),
        _ => None,
    });
    assert_eq!(why, protocol::RenameDenyReason::RateLimited);
}

#[test]
fn profiles_and_avatars_survive_a_restart() {
    let dir = TempDir::new("profiles");
    let key = Arc::new(ClientKey::generate());
    let alice_user = key.user_id();
    let picture = png_blob(6, 6 * 1024);
    let blob_id = transport::sha256::digest(&picture);
    {
        let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
        let code = w.invite(ROLE_MEMBER);
        let mut alice = w.connect_with_key("alice", Auth::Invite { code }, Arc::clone(&key));
        let uploaded = alice.upload_blob(&mut w, 1, "image/png", &picture);
        assert_eq!(uploaded, blob_id);
        alice.wait_for(&mut w, &mut [], |m| match m {
            ServerMessage::UploadDone { upload_id: 1, .. } => Some(()),
            _ => None,
        });
        set_profile(&mut alice, &mut w, Some(0x00E0_6C75), Some(blob_id));
        assert!(profile_verdict(&mut alice, &mut w, &mut []).is_ok());
        wait_for_rows(&mut w);
    }
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let stored = &w.server().policy().users[&alice_user].profile;
    assert_eq!(stored.name_color, Some(0x00E0_6C75));
    assert_eq!(stored.avatar, Some(blob_id));
    assert!(w.server().policy().blobs.contains_key(&blob_id));

    // Bob is here first; alice's look arrives with her roster line,
    // and her picture comes back from disk.
    let mut bob = w.connect_member("bob");
    let mut alice = w.connect_with_key("alice", Auth::Key, key);
    let alice_id = alice.id;
    let seen = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UserProfile { client_id, profile } if *client_id == alice_id => {
            Some(profile.clone())
        }
        _ => None,
    });
    assert_eq!(seen.avatar, Some(blob_id));
    bob.send(&mut w, &ClientMessage::FetchBlob { blob_id });
    let shown = w.wait_real(
        &mut [&mut bob, &mut alice],
        "blob never came back from disk",
        |_, all| all[0].blob_received(&blob_id),
    );
    assert_eq!(shown, picture);
}
