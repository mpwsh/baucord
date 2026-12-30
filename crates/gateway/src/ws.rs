//! The bot's side: a WebSocket listener on the loopback (or wherever
//! `--listen` says), one thread per bot connection, and the hub that
//! fans the session's frames out to every connected bot.
//!
//! A bot connection's thread sleeps until there is something to do:
//! a frame from the session for the bot, or bytes from the bot, which
//! a second thread watches for with a blocking `peek` and announces
//! (the network loop's inbound wake, in miniature). It used to read
//! with a 25 ms timeout, 40 wakes a second per bot for nothing.
//! A bot ten seconds ahead of the room is not read until a frame has
//! played, and hears what the server says meanwhile.
//! Text frames are actions, binary frames are voice (README.md §2.4),
//! and a bot that falls more than a few thousand frames behind is
//! dropped rather than buffered without bound.

use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crossbeam_channel::{bounded, select, Receiver, Sender, TrySendError};
use log::{debug, info, warn};
use serde_json::{json, Value};
use tungstenite::handshake::server::{Callback, ErrorResponse, Request, Response};
use tungstenite::http::StatusCode;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::CloseFrame;
use tungstenite::{Message, WebSocket};

use crate::net::{Command, Link, Sink};
use crate::voice::Feeder;
use crate::wire::{Action, Inbound, Outbound};

/// How long the WebSocket handshake may take.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Frames queued for one bot before it is dropped as not reading.
const OUTBOUND_CAPACITY: usize = 4096;

struct HubInner {
    clients: Vec<Sender<String>>,
    /// The `READY` data of the live session, for a bot that connects
    /// to the gateway after the fact.
    ready: Option<Value>,
}

/// Where the session's frames go: every connected bot.
#[derive(Clone)]
pub struct Hub {
    inner: Arc<Mutex<HubInner>>,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HubInner {
                clients: Vec::new(),
                ready: None,
            })),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One frame to every bot; a bot whose queue is full is dropped.
    pub fn broadcast(&self, out: &Outbound) {
        let text = out.to_json();
        let mut inner = self.lock();
        inner.clients.retain(|tx| match tx.try_send(text.clone()) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                warn!("a bot is not reading its frames; dropping it");
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        });
    }

    /// Bots connected right now.
    #[cfg(test)]
    #[must_use]
    pub fn client_count(&self) -> usize {
        self.lock().clients.len()
    }

    fn subscribe(&self, tx: Sender<String>) -> String {
        let mut inner = self.lock();
        inner.clients.push(tx);
        Outbound::Hello {
            d: json!({
                "gateway": concat!("baucord-gateway ", env!("CARGO_PKG_VERSION")),
                "connected": inner.ready.is_some(),
                "ready": inner.ready,
            }),
        }
        .to_json()
    }
}

impl Sink for Hub {
    fn deliver(&self, out: &Outbound) {
        self.broadcast(out);
    }

    fn snapshot(&self, ready: Option<Value>) {
        self.lock().ready = ready;
    }
}

/// What a bot connection's thread needs.
pub struct Context {
    pub hub: Hub,
    pub link: Link,
    /// The voice sink; each connection feeds through one of its own.
    pub feeder: Feeder,
    /// Required in `Authorization: Bearer …` or `?token=…` when set.
    pub token: Option<String>,
}

impl Clone for Context {
    fn clone(&self) -> Self {
        Self {
            hub: self.hub.clone(),
            link: self.link.clone(),
            feeder: self.feeder.another(),
            token: self.token.clone(),
        }
    }
}

/// Accept bot connections for ever. Returns only if the listener
/// fails.
///
/// # Errors
/// The address could not be bound.
pub fn serve(listen: SocketAddr, context: &Context) -> std::io::Result<()> {
    let listener = TcpListener::bind(listen)?;
    info!("bots connect at ws://{}/", listener.local_addr()?);
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let context = context.clone();
                let peer = stream
                    .peer_addr()
                    .map_or_else(|_| "?".to_string(), |a| a.to_string());
                let spawned = std::thread::Builder::new()
                    .name(format!("bot {peer}"))
                    .spawn(move || serve_one(stream, &context, &peer));
                if let Err(e) = spawned {
                    warn!("could not start a bot thread: {e}");
                }
            }
            Err(e) => warn!("accept failed: {e}"),
        }
    }
    Ok(())
}

fn serve_one(stream: TcpStream, context: &Context, peer: &str) {
    if let Err(e) = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT)) {
        warn!("bot {peer}: could not set the read timeout: {e}");
        return;
    }
    let gate = TokenGate(context.token.clone());
    let mut ws = match tungstenite::accept_hdr(stream, gate) {
        Ok(ws) => ws,
        Err(e) => {
            info!("bot {peer}: handshake failed: {e}");
            return;
        }
    };
    // From here the socket blocks with no timeout: the watcher below
    // sleeps in `peek` until the bot sends something.
    let watched = ws
        .get_ref()
        .set_read_timeout(None)
        .and_then(|()| ws.get_ref().try_clone());
    let watched = match watched {
        Ok(clone) => clone,
        Err(e) => {
            warn!("bot {peer}: could not watch the socket: {e}");
            return;
        }
    };
    let (readable, rearm) = watch_readable(watched, peer);
    let (tx, rx) = bounded::<String>(OUTBOUND_CAPACITY);
    let hello = context.hub.subscribe(tx);
    if let Err(e) = ws.send(Message::text(hello)) {
        info!("bot {peer}: could not greet: {e}");
        return;
    }
    info!("bot {peer} connected");
    let mut feeder = context.feeder.another();
    let queue = feeder.queue();
    loop {
        let open = if feeder.waiting() {
            // Ten seconds are queued: the rest of the bot's audio waits
            // for a slot, and so does its socket. The server's frames
            // must not wait with them: a bot ahead of the room stays
            // here for its whole track.
            select! {
                send(queue, feeder.take_frame()) -> sent => {
                    if sent.is_ok() {
                        feeder.flush();
                    } else {
                        feeder.stop();
                    }
                    feeder.waiting() || read_on(&mut ws, context, &mut feeder, &rearm, peer)
                }
                recv(rx) -> text => deliver(&mut ws, &rx, text.ok(), peer),
            }
        } else {
            select! {
                recv(readable) -> _ => read_on(&mut ws, context, &mut feeder, &rearm, peer),
                recv(rx) -> text => deliver(&mut ws, &rx, text.ok(), peer),
            }
        };
        if !open {
            break;
        }
    }
    // The watcher holds a copy of the socket: shut it, so its `peek`
    // returns and the connection ends now, not at the bot's next byte.
    let _ = ws.get_ref().shutdown(std::net::Shutdown::Both);
    // Whatever was queued to play stops with the bot that queued it.
    feeder.stop();
    info!("bot {peer} disconnected");
}

/// Read the bot's frames, and have its socket watched again once
/// everything there was is read. `false`: the connection is over.
fn read_on(
    ws: &mut WebSocket<TcpStream>,
    context: &Context,
    feeder: &mut Feeder,
    rearm: &Sender<()>,
    peer: &str,
) -> bool {
    read_all(ws, context, feeder, peer) && (feeder.waiting() || rearm.send(()).is_ok())
}

/// A frame from the session, and whatever else is queued, to the bot.
/// `None`: the hub let go of this bot, which fell behind. Say so, so it
/// can tell a slow reader from a dead gateway. `false`: it is over.
fn deliver(
    ws: &mut WebSocket<TcpStream>,
    rx: &Receiver<String>,
    text: Option<String>,
    peer: &str,
) -> bool {
    let Some(text) = text else {
        tell_dropped(ws);
        return false;
    };
    send_queued(ws, rx, text, peer)
}

/// A close frame naming why, for a bot the hub dropped. Bounded by a
/// write timeout: a bot that reads nothing must not hold the thread.
fn tell_dropped(ws: &mut WebSocket<TcpStream>) {
    let _ = ws.get_ref().set_write_timeout(Some(Duration::from_secs(2)));
    let _ = ws.close(Some(CloseFrame {
        code: CloseCode::Policy,
        reason: "frames not read in time".into(),
    }));
    let _ = ws.flush();
}

/// A thread that sleeps in `peek` on `stream` and rings `readable` when
/// bytes (or the end) arrive, then waits for `rearm` before looking
/// again: the bot's thread reads them meanwhile. It ends with the
/// connection.
fn watch_readable(stream: TcpStream, peer: &str) -> (Receiver<()>, Sender<()>) {
    let (ring, readable) = bounded::<()>(1);
    let (rearm, rearmed) = bounded::<()>(1);
    let spawned = std::thread::Builder::new()
        .name(format!("bot {peer} read"))
        .spawn(move || {
            let mut byte = [0u8; 1];
            loop {
                let end = !matches!(stream.peek(&mut byte), Ok(n) if n > 0);
                if ring.send(()).is_err() || end || rearmed.recv().is_err() {
                    return;
                }
            }
        });
    if let Err(e) = spawned {
        warn!("bot {peer}: could not start its reader: {e}");
    }
    (readable, rearm)
}

/// Every frame the bot has sent so far, read without waiting for more
/// (tungstenite keeps a frame that has only half arrived), or up to the
/// audio there is no room for ([`Feeder::waiting`]). `false`: the
/// connection is over.
fn read_all(
    ws: &mut WebSocket<TcpStream>,
    context: &Context,
    feeder: &mut Feeder,
    peer: &str,
) -> bool {
    if let Err(e) = ws.get_ref().set_nonblocking(true) {
        info!("bot {peer}: {e}");
        return false;
    }
    let open = loop {
        match ws.read() {
            Ok(Message::Text(text)) => handle_text(ws, context, feeder, text.as_str()),
            Ok(Message::Binary(bytes)) => {
                if !handle_pcm(feeder, &bytes) {
                    send_error(ws, "voice frames are f32 little-endian PCM at 48 kHz, mono: a multiple of 4 bytes", Some("voice"));
                }
                if feeder.waiting() {
                    break true;
                }
            }
            Ok(Message::Close(_)) => break false,
            Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => {}
            Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => break true,
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                break false;
            }
            Err(e) => {
                info!("bot {peer}: {e}");
                break false;
            }
        }
    };
    if let Err(e) = ws.get_ref().set_nonblocking(false) {
        info!("bot {peer}: {e}");
        return false;
    }
    // A pong queued by a read, or an answer, goes out now.
    open && flush(ws, peer)
}

/// `first` and whatever else is queued, sent. `false`: the bot is gone.
fn send_queued(
    ws: &mut WebSocket<TcpStream>,
    rx: &Receiver<String>,
    first: String,
    peer: &str,
) -> bool {
    for text in std::iter::once(first).chain(rx.try_iter()) {
        if let Err(e) = ws.send(Message::text(text)) {
            info!("bot {peer}: send failed: {e}");
            return false;
        }
    }
    true
}

fn flush(ws: &mut WebSocket<TcpStream>, peer: &str) -> bool {
    match ws.flush() {
        Ok(()) => true,
        Err(e) => {
            debug!("bot {peer}: flush: {e}");
            false
        }
    }
}

/// The handshake's door: with a token set, a request without it is
/// answered 401 and never becomes a WebSocket.
struct TokenGate(Option<String>);

impl Callback for TokenGate {
    // The error type is tungstenite's (a whole HTTP response).
    #[allow(clippy::result_large_err)]
    fn on_request(self, request: &Request, response: Response) -> Result<Response, ErrorResponse> {
        // A page in the user's browser can open a WebSocket to the
        // loopback; only a token keeps it out.
        if self.0.is_none() && request.headers().contains_key("origin") {
            let mut refused = ErrorResponse::new(Some(
                "browser pages need the gateway started with --token".to_string(),
            ));
            *refused.status_mut() = StatusCode::FORBIDDEN;
            return Err(refused);
        }
        if authorized(request, self.0.as_deref()) {
            Ok(response)
        } else {
            let mut refused = ErrorResponse::new(Some("a token is required".to_string()));
            *refused.status_mut() = StatusCode::UNAUTHORIZED;
            Err(refused)
        }
    }
}

/// Equal bytes, compared in time that does not depend on where they
/// first differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `Authorization: Bearer <token>` or `?token=<token>` matches, or no
/// token is required.
fn authorized(request: &Request, token: Option<&str>) -> bool {
    let Some(token) = token else {
        return true;
    };
    let header = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|v| same(v.trim().as_bytes(), token.as_bytes()));
    let query = request
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .filter_map(|pair| pair.strip_prefix("token="))
        .fold(false, |found, v| {
            found | same(v.as_bytes(), token.as_bytes())
        });
    header || query
}

fn send_error(ws: &mut WebSocket<TcpStream>, message: &str, action: Option<&str>) {
    let _ = ws.send(Message::text(Outbound::error(message, action).to_json()));
}

fn handle_text(ws: &mut WebSocket<TcpStream>, context: &Context, feeder: &mut Feeder, text: &str) {
    let inbound: Inbound = match serde_json::from_str(text) {
        Ok(inbound) => inbound,
        Err(e) => {
            send_error(ws, &format!("not a frame the gateway knows: {e}"), None);
            return;
        }
    };
    match inbound {
        Inbound::Action { t, d } => match Action::parse(&t, d) {
            Ok(action) => context.link.send(Command::Act(action)),
            Err(e) => send_error(ws, &e, Some(&t)),
        },
        Inbound::Voice { t } => match t.as_str() {
            "STOP" => feeder.stop(),
            other => send_error(ws, &format!("unknown voice op {other:?}"), Some("voice")),
        },
    }
}

/// Binary frame → samples for the feeder, which cuts them into 20 ms
/// frames and keeps what the queue has no room for — the bot is not read
/// until that is gone, the back-pressure one that sends faster than the
/// room plays sees on its socket. `false` for bytes that are not whole
/// samples.
fn handle_pcm(feeder: &mut Feeder, bytes: &[u8]) -> bool {
    if !bytes.len().is_multiple_of(4) {
        return false;
    }
    let samples: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    feeder.offer(&samples);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(uri: &str, auth: Option<&str>) -> Request {
        let mut builder = Request::builder().uri(uri);
        if let Some(auth) = auth {
            builder = builder.header("authorization", auth);
        }
        builder.body(()).expect("a request")
    }

    #[test]
    fn the_token_is_checked_in_the_header_or_the_query() {
        assert!(authorized(&request("/", None), None));
        assert!(!authorized(&request("/", None), Some("s3cret")));
        assert!(authorized(
            &request("/", Some("Bearer s3cret")),
            Some("s3cret")
        ));
        assert!(!authorized(
            &request("/", Some("Bearer wrong")),
            Some("s3cret")
        ));
        assert!(authorized(&request("/?token=s3cret", None), Some("s3cret")));
        assert!(authorized(
            &request("/?a=1&token=s3cret", None),
            Some("s3cret")
        ));
        assert!(!authorized(
            &request("/?token=s3cret2", None),
            Some("s3cret")
        ));
    }

    #[test]
    fn a_browser_page_is_refused_unless_a_token_is_set() {
        let page = Request::builder()
            .uri("/")
            .header("origin", "https://example.com")
            .body(())
            .expect("a request");
        let open = TokenGate(None).on_request(&page, Response::new(()));
        assert!(open.is_err(), "a page reached a gateway with no token");
        let page = Request::builder()
            .uri("/?token=s3cret")
            .header("origin", "https://example.com")
            .body(())
            .expect("a request");
        let gated = TokenGate(Some("s3cret".to_string())).on_request(&page, Response::new(()));
        assert!(gated.is_ok(), "a page holding the token was refused");
    }

    #[test]
    fn pcm_frames_must_be_whole_samples() {
        let (mut feeder, pacer) = Feeder::pair();
        let samples: Vec<u8> = (0..1000u32)
            .flat_map(|i| (i as f32).to_le_bytes())
            .collect();
        assert!(handle_pcm(&mut feeder, &samples));
        assert!(!handle_pcm(&mut feeder, &[1, 2, 3]));
        // One whole frame went to the pacer; the odd 40 samples wait.
        assert_eq!(pacer_len(&pacer), 1);
    }

    fn pacer_len(pacer: &crate::voice::Pacer) -> usize {
        pacer.queued()
    }

    #[test]
    fn a_bot_hears_the_session_at_once_and_is_answered_without_polling() {
        use std::net::TcpListener;
        use std::time::Instant;
        let (link, _commands, _waker) = crate::net::link().expect("link");
        let (feeder, _pacer) = Feeder::pair();
        let context = Context {
            hub: Hub::new(),
            link,
            feeder,
            token: None,
        };
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let served = {
            let context = context.clone();
            std::thread::spawn(move || {
                let (stream, _) = listener.accept().expect("accept");
                serve_one(stream, &context, "test");
            })
        };
        let (mut bot, _) = tungstenite::connect(format!("ws://{addr}/")).expect("connect");
        let hello = bot.read().expect("hello");
        assert!(
            hello.to_text().unwrap_or("").contains("\"op\":\"hello\""),
            "{hello:?}"
        );
        // A frame from the session reaches the bot with nothing from it.
        let sent = Instant::now();
        context
            .hub
            .broadcast(&Outbound::status("CONNECTED", json!({})));
        let frame = bot.read().expect("a frame");
        assert!(
            frame.to_text().unwrap_or("").contains("CONNECTED"),
            "{frame:?}"
        );
        assert!(
            sent.elapsed() < Duration::from_secs(1),
            "{:?}",
            sent.elapsed()
        );
        // What the bot sends is read and answered.
        bot.send(Message::text("not json")).expect("send");
        let answer = bot.read().expect("an answer");
        assert!(
            answer.to_text().unwrap_or("").contains("not a frame"),
            "{answer:?}"
        );
        // And its leaving ends the thread.
        bot.close(None).expect("close");
        while bot.read().is_ok() {}
        served.join().expect("the bot's thread ends");
    }

    #[test]
    fn a_bot_ahead_of_the_room_still_hears_the_session() {
        use std::net::TcpListener;
        let (link, _commands, _waker) = crate::net::link().expect("link");
        // Nothing takes from the queue: the room is as slow as can be.
        let (feeder, pacer) = Feeder::pair();
        let context = Context {
            hub: Hub::new(),
            link,
            feeder,
            token: None,
        };
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let served = {
            let context = context.clone();
            std::thread::spawn(move || {
                let (stream, _) = listener.accept().expect("accept");
                serve_one(stream, &context, "test");
            })
        };
        let (mut bot, _) = tungstenite::connect(format!("ws://{addr}/")).expect("connect");
        if let tungstenite::stream::MaybeTlsStream::Plain(stream) = bot.get_ref() {
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("a timeout");
        }
        bot.read().expect("hello");
        // 100 ms at a time, past the ten seconds the queue holds.
        let piece = vec![0u8; 5 * crate::voice::FRAME_SAMPLES * 4];
        let pieces = crate::voice::QUEUE_FRAMES / 5 + 4;
        for _ in 0..pieces {
            bot.send(Message::binary(piece.clone())).expect("send");
        }
        let full = std::time::Instant::now() + Duration::from_secs(5);
        while pacer_len(&pacer) < crate::voice::QUEUE_FRAMES {
            assert!(std::time::Instant::now() < full, "the queue never filled");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Whatever the bot is waiting for, the session's news comes.
        std::thread::sleep(Duration::from_millis(100));
        context
            .hub
            .broadcast(&Outbound::status("CONNECTED", json!({})));
        let frame = bot.read().expect("a frame while the audio waits");
        assert!(
            frame.to_text().unwrap_or("").contains("CONNECTED"),
            "{frame:?}"
        );
        // As the room plays, the rest is read, and what comes after it.
        bot.send(Message::text("not json")).expect("send");
        let player = std::thread::spawn(move || {
            for _ in 0..pieces * 5 {
                if !pacer.play_one(Duration::from_secs(5)) {
                    return false;
                }
            }
            true
        });
        let answer = bot.read().expect("an answer");
        assert!(
            answer.to_text().unwrap_or("").contains("not a frame"),
            "{answer:?}"
        );
        assert!(player.join().expect("player"), "every frame was queued");
        bot.close(None).expect("close");
        while bot.read().is_ok() {}
        served.join().expect("the bot's thread ends");
    }

    #[test]
    fn a_full_queue_drops_the_bot() {
        let hub = Hub::new();
        let (tx, rx) = bounded::<String>(1);
        let hello = hub.subscribe(tx);
        assert!(hello.contains("\"connected\":false"));
        assert_eq!(hub.client_count(), 1);
        hub.broadcast(&Outbound::status("CONNECTED", json!({})));
        hub.broadcast(&Outbound::status("CONNECTED", json!({})));
        assert_eq!(hub.client_count(), 0);
        assert_eq!(rx.len(), 1);
    }
}
