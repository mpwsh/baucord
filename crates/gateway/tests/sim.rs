//! The gateway's session against a real `ChatServer` on the in-process
//! network (the test world of the server's own e2e tests): admission by
//! invite, the READY snapshot, chat both ways, a voice frame reaching a
//! listener, and a refusal.

use std::sync::Arc;
use std::time::Duration;

use gateway::session::Session;
use gateway::wire::{Action, Outbound};
use protocol::{ClientMessage, Lane, ServerMessage};
use serde_json::Value;
use transport::sim::NodeId;
use transport::ClientKey;

use crate::common::{open_channel, test_config, TestClient, World, WAIT};

#[path = "../../server/tests/e2e/common.rs"]
#[expect(
    dead_code,
    reason = "the server's tests use all of it, a bot needs less"
)]
mod common;

fn world() -> World {
    World::new(test_config(vec![
        open_channel("General", true),
        open_channel("Music", false),
    ]))
}

/// What the test world does with a bot in it.
trait Bots {
    fn bot(&mut self, name: &str, invite: Option<&str>, key: Arc<ClientKey>) -> NodeId;
    fn pump_bot(&mut self, people: &mut [&mut TestClient], bot: NodeId, out: &mut Vec<Outbound>);
    fn wait_bot(
        &mut self,
        bot: NodeId,
        out: &mut Vec<Outbound>,
        people: &mut [&mut TestClient],
        pred: impl Fn(&Outbound) -> bool,
    );
    fn settle_bot(
        &mut self,
        people: &mut [&mut TestClient],
        bot: NodeId,
        out: &mut Vec<Outbound>,
        d: Duration,
    );
    fn act(&mut self, bot: NodeId, action: Action);
}

impl Bots for World {
    /// A gateway session, connecting with `invite` (or by key).
    fn bot(&mut self, name: &str, invite: Option<&str>, key: Arc<ClientKey>) -> NodeId {
        let addr = self.next_addr();
        let (driver, peer) = self.dial();
        self.add_client(Session::new(driver, peer, name, invite, key), addr)
    }

    /// One tick, the bot's session included: its frames are collected.
    fn pump_bot(&mut self, people: &mut [&mut TestClient], bot: NodeId, out: &mut Vec<Outbound>) {
        self.pump(people);
        let now = self.net.now();
        let session = self.net.host_mut::<Session>(bot).expect("bot");
        session.tick(now);
        out.extend(session.take_outbox());
    }

    /// Pump until the bot emitted a frame `pred` accepts.
    fn wait_bot(
        &mut self,
        bot: NodeId,
        out: &mut Vec<Outbound>,
        people: &mut [&mut TestClient],
        pred: impl Fn(&Outbound) -> bool,
    ) {
        let deadline = self.net.now() + WAIT;
        while !out.iter().any(&pred) {
            assert!(self.net.now() < deadline, "the bot never got it: {out:?}");
            self.pump_bot(people, bot, out);
        }
    }

    fn settle_bot(
        &mut self,
        people: &mut [&mut TestClient],
        bot: NodeId,
        out: &mut Vec<Outbound>,
        d: Duration,
    ) {
        let until = self.net.now() + d;
        while self.net.now() < until {
            self.pump_bot(people, bot, out);
        }
    }

    fn act(&mut self, bot: NodeId, action: Action) {
        let now = self.net.now();
        self.net
            .host_mut::<Session>(bot)
            .expect("bot")
            .act(now, action)
            .expect("the bot is ready");
    }
}

/// The voice packets that reached `who` since the last look.
fn voice_heard(world: &mut World, who: &TestClient) -> Vec<Vec<u8>> {
    let driver = world.net.driver(who.node);
    std::iter::from_fn(|| driver.recv(who.peer, Lane::Voice))
        .map(|raw| raw.to_vec())
        .collect()
}

fn dispatch<'a>(out: &'a [Outbound], t: &str) -> Option<&'a Value> {
    out.iter().find_map(|o| match o {
        Outbound::Dispatch { t: kind, d } if *kind == t => Some(d),
        _ => None,
    })
}

fn dispatches<'a>(out: &'a [Outbound], t: &str) -> Vec<&'a Value> {
    out.iter()
        .filter_map(|o| match o {
            Outbound::Dispatch { t: kind, d } if *kind == t => Some(d),
            _ => None,
        })
        .collect()
}

fn status<'a>(out: &'a [Outbound], t: &str) -> Option<&'a Value> {
    out.iter().find_map(|o| match o {
        Outbound::Status { t: kind, d } if *kind == t => Some(d),
        _ => None,
    })
}

#[test]
fn a_bot_is_admitted_by_invite_and_gets_the_room_as_ready() {
    let mut world = world();
    let mut ana = world.connect_member("ana");
    let key = Arc::new(ClientKey::generate());
    let code = world.member_code.clone();
    let bot = world.bot("MusicBot", Some(&code), key);
    let mut out = Vec::new();
    world.wait_bot(bot, &mut out, &mut [&mut ana], |o| {
        matches!(o, Outbound::Dispatch { t: "READY", .. })
    });
    let connected = status(&out, "CONNECTED").expect("CONNECTED first");
    assert!(connected["fingerprint"]
        .as_str()
        .unwrap()
        .starts_with("SHA256:"));
    let ready = dispatch(&out, "READY").unwrap();
    let channels = ready["channels"].as_array().unwrap();
    assert!(
        channels
            .iter()
            .any(|c| c["name"] == "Music" && c["id"] == 1),
        "the configured channels: {channels:?}"
    );
    let members = ready["members"].as_array().unwrap();
    assert!(
        members
            .iter()
            .any(|m| m["name"] == "ana" && m["channel_id"] == 0),
        "ana is in General: {members:?}"
    );
    assert!(ready["client_id"].is_string(), "ids travel as strings");
    world.wait_bot(bot, &mut out, &mut [&mut ana], |o| {
        matches!(o, Outbound::Dispatch { t: "SESSION", .. })
    });
    let session = dispatch(&out, "SESSION").unwrap();
    assert_eq!(session["user_id"].as_str().unwrap().len(), 64);
    assert!(session["permissions"].as_u64().unwrap() > 0);
}

#[test]
fn a_server_stopping_for_a_restart_leaves_the_bot_to_reconnect() {
    let mut world = world();
    let mut ana = world.connect_member("ana");
    let key = Arc::new(ClientKey::generate());
    let code = world.member_code.clone();
    let bot = world.bot("MusicBot", Some(&code), key);
    let mut out = Vec::new();
    world.wait_bot(bot, &mut out, &mut [&mut ana], |o| {
        matches!(o, Outbound::Dispatch { t: "READY", .. })
    });
    let now = world.net.now();
    world
        .server()
        .begin_shutdown(now, protocol::SERVER_RESTART_REASON);
    world.wait_bot(bot, &mut out, &mut [&mut ana], |o| {
        matches!(
            o,
            Outbound::Status {
                t: "DISCONNECTED",
                ..
            }
        )
    });
    let ended = world
        .net
        .host_mut::<Session>(bot)
        .expect("bot")
        .ended()
        .expect("the session ended");
    assert!(
        ended.transient,
        "a restart is worth reconnecting to: {}",
        ended.reason
    );
    let gone = status(&out, "DISCONNECTED").expect("DISCONNECTED");
    assert_eq!(gone["reconnecting"], true);
}

#[test]
fn chat_flows_both_ways_with_names() {
    let mut world = world();
    let mut ana = world.connect_member("ana");
    let key = Arc::new(ClientKey::generate());
    let code = world.member_code.clone();
    let bot = world.bot("MusicBot", Some(&code), key);
    let mut out = Vec::new();
    world.wait_bot(bot, &mut out, &mut [&mut ana], |o| {
        matches!(o, Outbound::Dispatch { t: "READY", .. })
    });
    // The bot joins the room, like a client out of the lobby.
    world.act(
        bot,
        Action::JoinChannel {
            channel_id: 0,
            password: None,
        },
    );
    world.wait_bot(bot, &mut out, &mut [&mut ana], |o| {
        matches!(
            o,
            Outbound::Dispatch {
                t: "VOICE_STATE",
                ..
            }
        )
    });

    ana.send(&mut world, &ClientMessage::Chat("hello bot".to_string()));
    world.wait_bot(
        bot,
        &mut out,
        &mut [&mut ana],
        |o| matches!(o, Outbound::Dispatch { t: "MESSAGE_CREATE", d } if d["text"] == "hello bot"),
    );
    let msg = dispatches(&out, "MESSAGE_CREATE")
        .into_iter()
        .find(|d| d["text"] == "hello bot")
        .unwrap();
    assert_eq!(msg["name"], "ana");
    assert_eq!(msg["conv"], "general");
    assert_eq!(msg["own"], false);
    assert!(msg["client_id"].is_string());

    world.act(
        bot,
        Action::CreateMessage {
            text: "hi ana".to_string(),
        },
    );
    // A 1.1 client gets lines as `ChatFrom` (the author's user id
    // along); a 1.0 one as `Chat`.
    ana.wait_for(&mut world, &mut [], |m| match m {
        ServerMessage::Chat(c) | ServerMessage::ChatFrom { msg: c, .. } if c.text == "hi ana" => {
            Some(())
        }
        _ => None,
    });
    // The bot's own line comes back marked as its own.
    world.wait_bot(
        bot,
        &mut out,
        &mut [&mut ana],
        |o| matches!(o, Outbound::Dispatch { t: "MESSAGE_CREATE", d } if d["text"] == "hi ana"),
    );
    let own = dispatches(&out, "MESSAGE_CREATE")
        .into_iter()
        .find(|d| d["text"] == "hi ana")
        .unwrap();
    assert_eq!(own["own"], true);
    assert_eq!(own["name"], "MusicBot");

    // A nickname change is a MEMBER_UPDATE for everyone, the bot too.
    world.act(
        bot,
        Action::SetNickname {
            name: "DJ".to_string(),
        },
    );
    world.wait_bot(
        bot,
        &mut out,
        &mut [&mut ana],
        |o| matches!(o, Outbound::Dispatch { t: "MEMBER_UPDATE", d } if d["name"] == "DJ"),
    );
}

#[test]
fn voice_frames_reach_a_listener_in_the_room() {
    let mut world = world();
    let mut ana = world.connect_member("ana");
    let key = Arc::new(ClientKey::generate());
    let code = world.member_code.clone();
    let bot = world.bot("MusicBot", Some(&code), key);
    let mut out = Vec::new();
    world.wait_bot(bot, &mut out, &mut [&mut ana], |o| {
        matches!(o, Outbound::Dispatch { t: "READY", .. })
    });
    world.act(
        bot,
        Action::JoinChannel {
            channel_id: 0,
            password: None,
        },
    );
    world.wait_bot(bot, &mut out, &mut [&mut ana], |o| {
        matches!(
            o,
            Outbound::Dispatch {
                t: "VOICE_STATE",
                ..
            }
        )
    });
    // Twenty "Opus" frames (the relay checks the header, not the
    // codec), one per tick, with the speaking light on.
    for i in 0..20u8 {
        let now = world.net.now();
        let session = world.net.host_mut::<Session>(bot).expect("bot");
        session.set_speaking(now, true);
        session.send_voice(now, &[0xfc, i, 1, 2, 3]);
        world.pump_bot(&mut [&mut ana], bot, &mut out);
    }
    world.settle_bot(&mut [&mut ana], bot, &mut out, Duration::from_millis(200));
    let voice = voice_heard(&mut world, &ana);
    assert!(voice.len() >= 10, "ana heard {} of 20 frames", voice.len());
    // Each relayed datagram carries the bot's id, then our packet.
    let (sender, packet) = protocol::split_sender(&voice[0]).expect("a relayed packet");
    let bot_id: u64 = dispatch(&out, "READY").unwrap()["client_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(sender, bot_id);
    let (header, payload) = protocol::parse_voice(packet).expect("a voice packet");
    assert_eq!(payload[0], 0xfc);
    assert_eq!(header.timestamp % 960, 0);
    assert!(ana.inbox.iter().any(|m| matches!(
        m,
        ServerMessage::Speaking {
            is_speaking: true,
            ..
        }
    )));
}

#[test]
fn what_the_room_says_does_not_pile_up_in_the_bot() {
    let mut world = world();
    let mut ana = world.connect_member("ana");
    let mut bo = world.connect_member("bo");
    let key = Arc::new(ClientKey::generate());
    let code = world.member_code.clone();
    let bot = world.bot("MusicBot", Some(&code), key);
    let mut out = Vec::new();
    world.wait_bot(bot, &mut out, &mut [&mut ana, &mut bo], |o| {
        matches!(o, Outbound::Dispatch { t: "READY", .. })
    });
    world.act(
        bot,
        Action::JoinChannel {
            channel_id: 0,
            password: None,
        },
    );
    world.wait_bot(bot, &mut out, &mut [&mut ana, &mut bo], |o| {
        matches!(
            o,
            Outbound::Dispatch {
                t: "VOICE_STATE",
                ..
            }
        )
    });
    let mut heard = 0;
    for seq in 0..50u32 {
        let packet = protocol::pack_voice(seq, seq * 960, &[0xfc, 1, 2, 3]).expect("a packet");
        let now = world.net.now();
        world
            .net
            .driver(ana.node)
            .send(now, ana.peer, Lane::Voice, &packet)
            .expect("send");
        world.settle_bot(
            &mut [&mut ana, &mut bo],
            bot,
            &mut out,
            Duration::from_millis(20),
        );
        heard += voice_heard(&mut world, &bo).len();
    }
    world.settle_bot(
        &mut [&mut ana, &mut bo],
        bot,
        &mut out,
        Duration::from_millis(200),
    );
    heard += voice_heard(&mut world, &bo).len();
    assert!(heard >= 25, "the room heard {heard}");
    let driver = world.net.driver(bot);
    assert!(
        driver.readable().is_empty(),
        "the bot's session left something unread"
    );
}

#[test]
fn a_bad_invite_is_a_refusal_the_bot_hears_about() {
    let mut world = world();
    let key = Arc::new(ClientKey::generate());
    let bot = world.bot("MusicBot", Some("not-a-code"), key);
    let mut out = Vec::new();
    world.wait_bot(bot, &mut out, &mut [], |o| {
        matches!(o, Outbound::Status { t: "REFUSED", .. })
    });
    let refused = status(&out, "REFUSED").unwrap();
    assert!(
        refused["reason"].as_str().unwrap().contains("invite"),
        "{refused}"
    );
    let session = world.net.host_mut::<Session>(bot).expect("bot");
    let end = session.ended().expect("ended");
    assert!(!end.transient, "a bad code is not a dropped link");
    assert!(session.ready_snapshot().is_none());
}

#[test]
fn an_action_before_ready_is_refused_with_words() {
    let mut world = world();
    let key = Arc::new(ClientKey::generate());
    let code = world.member_code.clone();
    let bot = world.bot("MusicBot", Some(&code), key);
    let now = world.net.now();
    let session = world.net.host_mut::<Session>(bot).expect("bot");
    let err = session
        .act(
            now,
            Action::CreateMessage {
                text: "too soon".to_string(),
            },
        )
        .unwrap_err();
    assert!(err.contains("not connected"));
}
