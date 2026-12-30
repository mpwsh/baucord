//! Chat pictures, posted files, and their budgets (spec §7).

use std::time::Duration;

use protocol::{
    ClientMessage, ConvRef, DmFailReason, RestrictionKind, ServerMessage, UploadRejectReason,
};

use crate::common::{
    open_channel, persistent_config, png_blob, post_file, test_config, wait_for_rows, TempDir,
    World,
};

#[test]
fn files_are_posted_as_cards_and_replayed() {
    let dir = TempDir::new("files");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let alice_id = alice.id;
    let notes = b"just some notes, not an image".repeat(40);

    // A member posts a text file: everyone gets the card, the poster
    // an ack, and the blob is theirs to fetch.
    let (msg_id, blob) = post_file(
        &mut alice,
        &mut w,
        &mut [&mut bob],
        1,
        "../../notes.txt",
        "text/plain",
        &notes,
        ConvRef::General,
    )
    .expect("posted");
    let card = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::FileMessage {
            conv: ConvRef::General,
            msg,
            attachment,
            ..
        } if msg.id == msg_id => Some(attachment.clone()),
        _ => None,
    });
    assert_eq!(card.blob_id, blob);
    assert_eq!(card.name, "notes.txt", "sanitized: no path");
    assert_eq!(card.mime, "text/plain");
    assert_eq!(card.size, u32::try_from(notes.len()).unwrap());
    assert!(alice.inbox.iter().any(|m| matches!(m,
        ServerMessage::FileMessage { msg, .. } if msg.id == msg_id && msg.client_id == alice_id)));
    // The bytes live on disk only: let the write land before the read.
    wait_for_rows(&mut w);
    bob.send(&mut w, &ClientMessage::FetchBlob { blob_id: blob });
    let bytes = w.wait_real(
        &mut [&mut bob, &mut alice],
        "the blob never arrived",
        |_, all| {
            assert!(
                !all[0].inbox.iter().any(|m| matches!(m,
                    ServerMessage::BlobMissing { blob_id } if *blob_id == blob)),
                "the server says the blob is missing"
            );
            all[0].blob_received(&blob)
        },
    );
    assert_eq!(bytes, notes);

    // Someone else's blob cannot be posted by hash.
    bob.send(
        &mut w,
        &ClientMessage::SendFile {
            conv: ConvRef::General,
            blob_id: blob,
            client_ref: 77,
        },
    );
    let reason = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::MessageFailed {
            client_ref: 77,
            reason,
        } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, DmFailReason::NoSuchBlob);

    // …but the same bytes, sent in full, may be posted by anyone: the
    // server asks for the transfer (proof of possession) instead of
    // answering "already here" and then refusing the post.
    bob.send(
        &mut w,
        &ClientMessage::UploadBegin {
            upload_id: 40,
            name: "notes.txt".into(),
            mime: "text/plain".into(),
            size: u32::try_from(notes.len()).unwrap(),
            sha256: blob,
        },
    );
    let needed = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::UploadAccept {
            upload_id: 40,
            needed,
        } => Some(*needed),
        _ => None,
    });
    assert!(needed, "someone else's file is sent in full once");
    let (_, reposted) = post_file(
        &mut bob,
        &mut w,
        &mut [&mut alice],
        41,
        "notes.txt",
        "text/plain",
        &notes,
        ConvRef::General,
    )
    .expect("the second poster may post it");
    assert_eq!(reposted, blob);

    // Guests do not upload files.
    let mut guest = w.connect("guest");
    guest.send(
        &mut w,
        &ClientMessage::UploadBegin {
            upload_id: 3,
            name: "x.bin".into(),
            mime: "application/octet-stream".into(),
            size: 10,
            sha256: [1u8; 32],
        },
    );
    let reason = guest.wait_for(&mut w, &mut [&mut alice, &mut bob], |m| match m {
        ServerMessage::UploadRejected {
            upload_id: 3,
            reason,
        } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, UploadRejectReason::NoPermission);
    // The refusal names the upload restriction. It used to say
    // General's text kind, and the client then locked the guest's
    // chat until a reconnect.
    assert!(guest.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::Restricted {
            kind: RestrictionKind::Upload,
            ..
        }
    )));
    assert!(!guest.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::Restricted {
            kind: RestrictionKind::GeneralText,
            ..
        }
    )));

    // Over the per-file cap: refused at announce.
    alice.send(
        &mut w,
        &ClientMessage::UploadBegin {
            upload_id: 4,
            name: "huge.iso".into(),
            mime: "application/octet-stream".into(),
            size: u32::MAX,
            sha256: [2u8; 32],
        },
    );
    let reason = alice.wait_for(&mut w, &mut [&mut bob, &mut guest], |m| match m {
        ServerMessage::UploadRejected {
            upload_id: 4,
            reason,
        } => Some(*reason),
        _ => None,
    });
    assert_eq!(reason, UploadRejectReason::TooLarge);

    // A newcomer's replay carries the card, not an empty line.
    wait_for_rows(&mut w);
    let mut carol = w.connect_member("carol");
    let replayed = carol.wait_for(
        &mut w,
        &mut [&mut alice, &mut bob, &mut guest],
        |m| match m {
            ServerMessage::HistoryAttachments {
                conv: ConvRef::General,
                items,
            } => items
                .iter()
                .find(|(id, _)| *id == msg_id)
                .map(|(_, a)| a.clone()),
            _ => None,
        },
    );
    assert_eq!(replayed.name, "notes.txt");
    assert!(carol.inbox.iter().any(|m| matches!(m,
        ServerMessage::History { messages, .. }
            if messages.iter().any(|h| h.id == msg_id && h.text.is_empty()))));

    // Deleting the message lets go of its reference to the blob (bob's
    // repost of the same bytes still holds one).
    alice.send(&mut w, &ClientMessage::DeleteMessage { msg_id });
    w.wait_real(
        &mut [&mut alice, &mut bob, &mut guest, &mut carol],
        "the reference never dropped",
        |w, _| {
            let refs = w.server().policy().blobs.get(&blob).map(|b| b.refs);
            (refs == Some(1)).then_some(())
        },
    );
}

#[test]
fn a_file_goes_into_a_dm_like_a_message() {
    let dir = TempDir::new("dm-files");
    let mut w = World::new(persistent_config(vec![open_channel("Lobby", true)], &dir));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let alice_user = alice.key.user_id();
    let bob_user = bob.key.user_id();
    let (msg_id, blob) = post_file(
        &mut alice,
        &mut w,
        &mut [&mut bob],
        9,
        "photo.raw",
        "image/x-raw",
        &[7u8; 5_000],
        ConvRef::Dm(bob_user),
    )
    .expect("posted");
    let (from, card) = bob.wait_for(&mut w, &mut [&mut alice], |m| match m {
        ServerMessage::FileMessage {
            conv: ConvRef::Dm(_),
            from,
            msg,
            attachment,
        } if msg.id == msg_id => Some((*from, attachment.clone())),
        _ => None,
    });
    assert_eq!(from, alice_user);
    assert_eq!(card.blob_id, blob);
    // Not an image: the declared type is kept when sane. `image/x-raw`
    // is a well-formed type that does not sniff as an image.
    assert_eq!(card.mime, "image/x-raw");
    // To someone who is not here, it is told what a message is told.
    let nobody = ConvRef::Dm([9; 32]);
    let refused = post_file(
        &mut alice,
        &mut w,
        &mut [&mut bob],
        10,
        "photo.raw",
        "image/x-raw",
        &[7u8; 5_000],
        nobody,
    );
    assert_eq!(refused.err(), Some(DmFailReason::NoSuchUser));
    // Nobody else saw it.
    let mut carol = w.connect_member("carol");
    w.settle(
        &mut [&mut alice, &mut bob, &mut carol],
        Duration::from_millis(500),
    );
    assert!(!carol
        .inbox
        .iter()
        .any(|m| matches!(m, ServerMessage::FileMessage { .. })));
}

#[test]
fn per_client_image_byte_budget_brakes_one_spammer() {
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.limits.max_transfer_kb_per_minute = 100; // 100 KiB/min per client
    config.limits.max_transfer_kb_per_minute_global = 100_000; // loose
    let mut w = World::new(config);
    let mut a = w.connect_member("alice");
    let mut b = w.connect_member("bob");

    // Three ~40 KiB images from alice: 40+40 fits the 100 KiB window,
    // the third (120 KiB total) must be dropped. Bob's own budget is
    // untouched — his image still relays.
    for seed in 0..3u32 {
        a.send_image(
            &mut w,
            seed,
            &png_blob(u8::try_from(seed).unwrap(), 40 * 1024),
        );
    }
    b.send_image(&mut w, 0, &png_blob(9, 40 * 1024));

    w.settle(&mut [&mut a, &mut b], Duration::from_secs(3));
    let relayed = a.images_completed();
    assert_eq!(relayed, 3, "2 of alice's 3 + bob's 1 must relay");
    // Relayed chunks carry the content hash and a message stamp.
    let hashed = a.inbox.iter().any(|m| {
        matches!(
            m,
            ServerMessage::ChatImageChunk { hash, id, ts, .. }
                if *hash != [0; 32] && *id > 0 && *ts > 0
        )
    });
    assert!(hashed);
}

/// One file larger than the whole per-minute budget goes when the
/// minute is empty (it used to be refused for good, as "today's
/// allowance"); the next one in that minute is refused as `Refused`,
/// not `Quota`.
#[test]
fn a_file_larger_than_the_minute_budget_goes_alone() {
    let dir = TempDir::new("minute-budget");
    let mut config = persistent_config(vec![open_channel("Lobby", true)], &dir);
    config.limits.max_transfer_kb_per_minute = 1; // 1 KiB/min per client
    let mut w = World::new(config);
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");

    let big = b"three kilobytes of notes, one budget of one".repeat(70);
    assert!(big.len() > 1024);
    post_file(
        &mut alice,
        &mut w,
        &mut [&mut bob],
        1,
        "big.txt",
        "text/plain",
        &big,
        ConvRef::General,
    )
    .expect("an empty minute takes one file of any size under the cap");

    let second = b"a second file inside the same minute".repeat(10);
    alice.send(
        &mut w,
        &ClientMessage::UploadBegin {
            upload_id: 2,
            name: "second.txt".into(),
            mime: "text/plain".into(),
            size: u32::try_from(second.len()).unwrap(),
            sha256: transport::sha256::digest(&second),
        },
    );
    let reason = alice.wait_for(&mut w, &mut [&mut bob], |m| match m {
        ServerMessage::UploadRejected {
            upload_id: 2,
            reason,
        } => Some(*reason),
        ServerMessage::UploadAccept { upload_id: 2, .. } => {
            panic!("the minute's budget is spent")
        }
        _ => None,
    });
    assert_eq!(reason, UploadRejectReason::Refused);
}

/// A picture whose header claims more than any client decodes is not
/// relayed: a few KB that would freeze whoever shows it (review
/// 2026-10, CLI-1).
#[test]
fn a_picture_no_client_would_show_is_not_relayed() {
    let mut w = World::new(test_config(vec![open_channel("Lobby", true)]));
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");
    let mut bomb = png_blob(1, 2000);
    bomb[16..20].copy_from_slice(&16_384u32.to_be_bytes());
    bomb[20..24].copy_from_slice(&16_384u32.to_be_bytes());
    alice.send_image(&mut w, 1, &bomb);
    bob.send_image(&mut w, 2, &png_blob(2, 2000));
    w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(3));
    assert_eq!(alice.images_completed(), 1, "only bob's");
}

/// A file does not spend the pictures' minute: one large file filled the
/// shared server-wide window, and every picture after it was refused
/// for a minute.
#[test]
fn a_large_file_leaves_the_pictures_budget_alone() {
    let dir = TempDir::new("file-vs-picture");
    let mut config = persistent_config(vec![open_channel("Lobby", true)], &dir);
    config.limits.max_transfer_kb_per_minute = 1; // 1 KiB/min per client
    config.limits.max_transfer_kb_per_minute_global = 1; // and room-wide
    let mut w = World::new(config);
    let mut alice = w.connect_member("alice");
    let mut bob = w.connect_member("bob");

    let big = b"three kilobytes of notes, one budget of one".repeat(70);
    post_file(
        &mut alice,
        &mut w,
        &mut [&mut bob],
        1,
        "big.txt",
        "text/plain",
        &big,
        ConvRef::General,
    )
    .expect("files are counted apart, under a floor of the file cap");

    let picture = png_blob(7, 600);
    bob.send_image(&mut w, 2, &picture);
    w.settle(&mut [&mut alice, &mut bob], Duration::from_secs(3));
    assert_eq!(alice.images_completed(), 1, "the picture went through");
}

#[test]
fn global_image_byte_budget_brakes_coordinated_bursts() {
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.limits.max_transfer_kb_per_minute = 100_000; // loose
    config.limits.max_transfer_kb_per_minute_global = 100; // 100 KiB/min room-wide
    let mut w = World::new(config);
    let mut a = w.connect_member("alice");
    let mut b = w.connect_member("bob");

    // 40 KiB from each side, alternating: the room window admits two
    // (80 KiB) and must drop the third and fourth.
    for (i, who) in [0u8, 1, 0, 1].iter().enumerate() {
        let blob = png_blob(u8::try_from(i).unwrap(), 40 * 1024);
        let upload_id = u32::try_from(i).unwrap();
        match who {
            0 => a.send_image(&mut w, upload_id, &blob),
            _ => b.send_image(&mut w, upload_id, &blob),
        }
        w.settle(&mut [&mut a, &mut b], Duration::from_millis(300));
    }

    w.settle(&mut [&mut a, &mut b], Duration::from_secs(3));
    assert_eq!(
        a.images_completed(),
        2,
        "room budget must stop the burst at 2"
    );
}

#[test]
fn relay_paces_large_images_instead_of_bursting() {
    let mut config = test_config(vec![open_channel("Lobby", true)]);
    config.limits.max_transfer_kb_per_minute = 100_000;
    config.limits.max_transfer_kb_per_minute_global = 100_000;
    config.limits.media_relay_kb_per_sec = 1024; // 1 MiB/s per receiver
    let mut w = World::new(config);
    let mut a = w.connect_member("alice");
    let mut b = w.connect_member("bob");

    // A 1 MiB image at 1 MiB/s must be *spread* over roughly a second
    // per receiver — the whole point is that it no longer lands as one
    // burst that queues ahead of voice. (The client's own upload is
    // paced too, at 512 KiB/s, so the whole trip is ~3 s.)
    a.send_image(&mut w, 1, &png_blob(3, 1024 * 1024));
    let started = w.net.now();
    let deadline = started + Duration::from_secs(15);
    while b.images_completed() == 0 {
        w.pump(&mut [&mut a, &mut b]);
        assert!(w.net.now() < deadline, "image never completed");
    }
    let took = w.net.now() - started;
    assert!(
        took >= Duration::from_millis(1500),
        "1 MiB must be paced on both hops, not burst (took {took:?})"
    );
    assert!(
        took <= Duration::from_secs(10),
        "pacing should finish in a few seconds, not stall (took {took:?})"
    );
}
