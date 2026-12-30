# Changelog

What changed from one release to the next, for the people who run a
baucord server and the people who use the apps. Releases before this
file are summed up in SESSION-GUIDE.md §3 ("Shipped").

## 2.0.1

Better camera pictures, and small things on phones and in streams. The
server has no changes: the apps can update by themselves.

### New

- **Camera settings on phones.** Settings → Camera has the quality
  (720p to begin with; 480p, and 1080p where the phone has it), the
  mirror, and a preview. Front and back are still switched in the call.
- **A phone shows how the connection is doing, and what the app uses.**
  Tap "Connected · 35 ms" under the server's name: network and audio
  latency, upload, download, CPU and memory.
- **Settings opens from Channel view on a phone.**

### Changed

- **Phone cameras are sharper.** They sent 640×480 at most; they send
  720p now, for about twice the data (1.7 Mbit/s while somebody
  watches). On a bad connection the picture still steps down to 480p.
- **Every camera is sharper when few are on screen.** All of them were
  shrunk to a small tile's size before they were drawn, and a phone held
  upright came out 270 pixels wide. With one or two people a camera now
  shows as it was sent; the bigger the call, the smaller they are drawn
  and the less they are decoded.
- **A stream's controls get out of the way.** In a window too, the bar
  goes when the mouse leaves the window or rests for three seconds, and
  comes back when it moves. The mouse pointer is never hidden.
- **On a phone, a tap on a stream hides its title and controls**, and the
  next one brings them back.
- **A phone in your pocket uses its radio less.** In the lobby with the
  app in the background it sent something every 5 seconds, which on
  mobile data kept the radio from ever resting. Now it is every 20.
- **Several cameras cost a phone less.** Their pictures are drawn
  together, up to 30 times a second, where each one redrew the screen.
- **Your own camera costs a phone less.** Its picture was converted twice
  on the way out; now it is once, for a quarter of the work.
- **Noise removal rests while nobody speaks**, on phones and computers.
  It is back before the first word: words start as they did.

### Fixed

- **Dragging someone to another channel on a phone closes the menu** that
  holding them opened. It stayed open after the move.
- **On Android, a stream's controls go away by themselves again** after
  one of their buttons was tapped.
- **Mirror my camera no longer mirrors a phone's back camera** when it is
  changed during a call.

## 2.0.0 (2026-12-30)

**Before you update.** The server and the apps update together: a 2.0.0
server asks apps older than 1.5 to update, and a 2.0.0 app does not
connect to a server older than 1.5. The database moves to schema 10, one
way. The server copies it first (`baucord.db.schema-<n>` beside it), and
a backup of your own never hurts (`server backup FILE.tar`). A database
from any 1.x version opens.

### New

- **A new look, one window.** The app draws its own title bar and the
  view's header is in it, so the window gets that height back. Places on
  the rail at the left, the channel list always beside them, the call in
  a card under it: microphone, sound, camera, share and leave where you
  are, whatever you are looking at. The typeface is Open Sans. On Linux,
  `BAUCORD_SYSTEM_TITLEBAR=1` brings the system's title bar back.
- **Settings → Appearance.** Graphite or Black, a highlight colour
  (Cobalt to begin with), and the text size.
- **Channel view** fills the window with equal squares, as many as fit.
  In a bigger call the ones shown are the last who spoke, and a small "+2
  more" counts the rest. Tiles stay where they are: someone hidden who
  speaks takes the place of whoever has been quiet the longest. A click
  on the tile of someone sharing opens their stream.
- **Settings apply as you change them**, with Undo. There is no Save.
- **The keyboard reaches everything on the desktop.** Tab goes through
  what can be pressed, F6 from one part of the window to the next, the
  arrow keys inside a list, Escape closes what is on top. The ring shows
  where you are when you use the keyboard.
- **Phones.** A plain bar with four places, the call as a card, forms
  that slide up with their button at the top, bigger rows and controls,
  and Back that goes back on every page.
- **Your phone's camera**, front or back, in a call. It pauses while the
  app is off screen.
- **Recordings are of the people who were there.** Whoever is in the
  channel when Record is pressed is recorded, sees REC, and gets the
  file. Someone who joins later is not recorded, does not get it, and has
  a "not recorded" mark that the recorded people see.
- **Messages can be 2,000 characters long** (1,000 before). A long one
  folds, with Show more. A server keeps up to 4,000 bytes of one
  (`limits.max_chat_bytes`), so text that is mostly emoji or
  Chinese, Japanese or Korean stops at 1,000 to 1,300 characters; the
  counter shows the nearer limit. A server whose config still says 2000
  cuts the longest ones short: raise it there too.
- **Record is a button on your channel's row** in the list, and REC takes
  its place while it records.
- **"Connected · 35 ms"** over the call says how the link is doing.
  Point at it for the rest: network and audio latency, upload,
  download, CPU and memory.
- **Stretch**, in a stream's window, gives the picture the window's
  shape, with nothing cut off and no bands beside it.
- **Clear log undoes** instead of asking for a second click.

### Changed

- **The desktop's microphone is open only in a voice channel**, as on the
  phones. It was open from connect to disconnect: the system's microphone
  light stayed on in the lobby, and the app woke a hundred times a second
  to drop what it heard. Muted in a channel it stays open, so unmuting is
  instant.
- **Updates are checked before they are installed.** Every release
  publishes `SHA256SUMS`, and the app refuses a download that is not the
  file that was released.
- **Admin opens for every role that has something to do there**, and shows
  the sections that role may use. It took the "Open the admin panel"
  permission, so a moderator without it had only typed lists.
- **Slash commands that only repeated a list or a dialog are gone**:
  `/users`, `/bans`, `/restrictions`, `/reports`, `/resolve`, `/invites`,
  `/revoke-invite`, and `/channel create`, `keep`, `delete` and `kick`. The
  ones about a person stay, because they also work on someone who is
  offline, in the lobby, or holds more than one role.
- **Notices stay long enough to read**: five seconds, and longer for long
  ones. A warning can be read again under Activity.
- **With "reduce motion" on in the system, nothing slides.**
- **Linux:** the zip has an icon, a menu entry and `install.sh`, which
  adds baucord to the applications menu (`--remove` takes it out).
  `./baucord` still runs from the folder as it is.
- **A new icon** on every system, and an arranged disk image on macOS.

### Fixed

- **A stream brought back to the front plays on.** One opened again while
  its window was minimized or behind another could stay on its last
  picture.
- **`/revoke` never leaves someone with no role**, nor strips someone
  offline of all of theirs.
- **A picture goes to the conversation you picked it for**, even if the
  app reconnected while you were choosing it.
- **Older recordings load** from the top of the Server conversation.
- **Nobody hears of someone who deleted their account a moment after they
  did.** A last mute or unmute could put them back in the list of whoever
  joined later.

## 1.7.0 (2026-12-06)

- **Messages can be 1000 characters long** (400 before). A 1.7.0
  server keeps up to 4000 bytes of one (`limits.max_chat_bytes`, 2000
  before), room for 1000 characters of any script or emoji; a server
  whose config still says 2000 cuts the longest ones short, so raise
  it there too.
- **Pick several messages by dragging across them** (desktop): press
  on a message and drag over the others; they are highlighted, and
  Ctrl+C (Cmd+C on a Mac) copies their text, one message a line,
  without names or times. A drag inside one message still selects its
  text as before; Escape, a click or another conversation drops the
  pick.

### Fixed

- **A link opens wherever it is clicked.** A link that wrapped onto a
  second line opened only from its last line, and some only from their
  end: Slint 1.18 checked the click against the link's last box only
  (a patched copy of Slint's core, `third_party/i-slint-core`, until
  Slint 1.19, which has the same fix).
- **Connecting no longer scrolls 50 old messages past you.** The chat's
  last messages arrive right after a connect, and the list showed them
  landing and being measured, the view jumping through them. The chat
  now waits behind a spinner until they and their file cards are in
  (300 ms with nothing more, 3 s at most), then shows at its newest
  message. The "N earlier messages shown" line under them is gone.
- **Emoji no longer cost 200 MB on a Mac.** The first emoji drawn —
  opening the emoji palette, or a message with one — made the app copy
  the system's whole color emoji font into its memory, about 200 MB on
  macOS (10 on Windows and Linux), and keep it until it quit. The app
  now draws from the font where the system already keeps it: the
  palette costs a few MB. (A patched copy of Slint's Skia renderer,
  `third_party/i-slint-renderer-skia`.)

## 1.6.0 (2026-12-03)

Transcripts of recordings. The database moves to schema 9, one way:
back it up before you update the server (`server backup FILE.tar`).

- **Transcripts of recordings** (`recording.transcribe` on the server,
  off by default). Each recording also gets a transcript: what each
  person said and when, as turns, with who talked over whom and for how
  long. It is made from each speaker's own audio (the recorder already
  decodes them apart), so crosstalk never garbles it and every line has
  the right name. Speech to text runs on the server with Parakeet
  through ramble-core; nothing leaves the server. The people recorded
  get it from Server, under the recording's card: the text (one line
  per turn, "(over …)" where someone talked over someone), the JSON
  (every word's time, for programs and AI tools) and WebVTT captions to
  play with the WAV — only they can download it, and it is deleted with
  the recording. Never incomplete: a busy server makes transcripts
  later, not shorter; a server stopped mid-recording has none for it.
  The first transcribed recording downloads the speech model (about
  670 MB) into `models/` in the data folder (`RAMBLE_MODELS_DIR`). New
  wire message `RecordingTranscript` (feature bit `TRANSCRIPTS`); the
  database moves to schema 9 (`recording_files`), one way — take a
  backup first. Apps older than 1.6.0 get the recording without its
  transcript. Servers built with
  `--no-default-features` leave transcription out, as the server in
  the desktop zips is (ONNX Runtime needs glibc 2.38, past the Linux
  zip's 2.35 floor): transcripts come with the Docker image.
- **The server image is Debian 13** (builder and distroless runtime),
  for ONNX Runtime's glibc 2.38. Nothing to do on the host.
- **Record from the call's controls.** A Record button sits after the
  camera in Channel view's bar, and in the channel list's control bar
  where the sidebar is wide enough, for whoever may record a channel
  that may be recorded. It starts at once; while recording it is the
  stop, which asks first, as the REC label's does.
- **Channel view shows how the call is going.** A small isle left of
  its bar (above it, centred, where it does not fit beside it) has the
  link's health,
  the audio and network latency, the app's CPU and memory, and while
  you share, how many watch your stream: what the channel list's
  status block and stream line say, which Channel view did not show.

### Fixed

- **The REC label stays up while a recording runs.** Whenever the
  channel list changed during a recording — a channel made, edited or
  deleted, a temporary one expiring — the label went from every
  screen, the recording went on, and people who joined after saw and
  heard nothing of it. The server names running recordings again with
  every list. **The server fix alone is enough** for 1.5.x apps.
- **What you say after unmuting is in the recording.** After a mute, a
  released push-to-talk key or a phone's closed microphone, the
  recorder put your next words where you had stopped, in the past, and
  dropped them: after ten seconds muted, about the first nine seconds
  of what you said, until your next pause. Transcripts lacked the same
  words. Server fix; every app version is covered.
- **A long silence in a recording no longer eats the server's
  memory.** With every microphone in the room muted or on
  push-to-talk, nothing reaches the recorder, and the first word after
  such a silence made it build the whole silence in memory first: half
  a gigabyte for half an hour, four for four hours. (An open, quiet
  microphone still sends a little, so a room of those was never
  affected.)
- **Speech a bad link delivers in one burst is recorded whole.** When
  a link held a third of a second of speech or more and delivered it
  at once, most of it was laid on one spot of the recording: a click,
  and the words gone. It is laid end to end now, late by what the link
  held, until the speaker's next pause.
- **The `recorder` role exists on servers first installed with
  1.5.x.** There it was never made, and every guest wore its mic
  glyph. Updating the server adds the role and clears the glyph;
  servers upgraded from before 1.5 already had it and keep theirs.
- **A custom role keeps its rank when you edit it.** A role made
  before 1.5 as "member plus something" fell below the members at its
  next edit, a rename included, because 1.5 gave members the camera.
- **A camera goes off when its channel is deleted or renamed under
  you**, as it does when you move. It stayed on, uploading from the
  lobby.
- **A sharing restriction covers the camera too.**
- **An admin's move cannot put an old app into a channel that is
  being recorded**, as joining it could not.
- **Deleting your account takes you out of the server's list of who
  may fetch a recording at once**, not at its next restart. The
  recordings you were in stay for the others (`web/privacy.html` and
  `web/delete-account.html` now say what a recording is and how long
  it is kept: read them over before the site deploys).
- **A recording can only be downloaded in parts.** Asked for whole —
  no released app does — the server read up to gigabytes into memory.
- **A deleted message in a conversation reads "Message deleted"**, not
  "Mess".
- **On a phone, a tap on a conversation's time in the inbox no longer
  closes the conversation.**
- **On a narrow phone, the picture viewer's Close stays on screen**
  under a long sender name; the name is cut instead.
- **Admin → Channels follows the channel list.** After a delete the
  row stayed, and the rows under it then named other channels: a
  second Delete or Edit acted on the wrong one. A channel's Edit
  dialog left open while the list changes follows its channel, and
  closes if that channel is gone.
- **macOS: a microphone or speaker whose sample rate changes comes
  back by itself** (Audio MIDI Setup, an app that switches the
  device's rate). It stayed silent until picked again.
- **Settings → Camera's preview closes the camera when the window is
  hidden or minimized.**
- **Wording.** About fifty messages say what happened and what to do
  next, in all three languages: connect failures ("Can't reach the
  server" no longer blames packet loss), the kick dialog (it forgets
  every device and role, not "this device"), camera and download
  failures, the admin confirmations. In Spanish the Keyboard tab is
  "Teclado", as the hint that sends you there says.
- **Your own camera is as smooth as everyone else's.** Your tile in
  Channel view, and Settings → Camera's preview, showed every second
  picture of your camera — 15 a second from a 30 fps camera — while
  the others saw all of them. It shows every one now. While nothing
  shows it (the window in the tray, Settings or the channel list in
  front; minimized too on macOS and X11), the app no longer makes
  those pictures or wakes up for them, which it did 15 times a second.

- **A minimized window is hidden on Windows and Wayland too.** The
  system never said so there, so a minimized app went on receiving,
  decoding and drawing every camera in the channel, and kept the chat's
  and the timers' work going. It stops now, as it did on macOS and X11.
- **A camera nobody watches is not sent.** With nobody's Channel view
  open, the camera's pictures were encoded and uploaded for nothing.
  After three seconds unwatched it rests, and starts again with a sharp
  picture as soon as someone looks.
- **Cameras cost less to watch.** A tile decodes its camera at 640×360,
  the most a tile shows, instead of the camera's full size.
- **A phone in the background stops receiving the camera of the stream
  it was watching** (1.5.2): 1.7 Mbit/s for nothing.
- **A camera that stops sending pictures turns off** with a notice
  (a virtual camera whose source closed), instead of hanging until the
  app restarts. On Windows, a camera's every format is listed, each
  once, and raising the quality while it is on takes effect.
- **Blocking someone takes their camera off your screen**, and a quick
  camera off and on no longer comes back off.
- **A sharing restriction stops a share or camera already running.**
- **Cancel on a recording's download cancels it**, and Save works again
  at once. A download the server refuses ends with an error instead of
  waiting for ever. Phones save a recording without reading it into
  memory whole (346 MB per hour recorded).
- **Many files at once no longer hold up the cameras.** A new device
  fetching dozens of pictures could leave no room for a camera's next
  pictures.
- **Linux (X11): push-to-talk works while another program holds the
  keyboard** (a game, a VM window).
- **Phones: scrolling the emoji palette or a list no longer closes it.**
  Buttons are 44 points tall on touch screens.
- **Messages that need reading stay on the connect card** until you
  close them: the server's identity changed, a version mismatch, the
  reconnect gave up. They vanished after five seconds.
- **Microphone, device, screen-share, camera, decoder and update
  failures are in your language**, and say what to do.
- **Settings → Profile's identity buttons fit a phone.** Regenerate
  acts at once and offers Undo, instead of asking first; Import keeps
  the old key so Undo can bring it back.
- **Tab stays inside an open dialog or menu**; a new stream window takes
  its keys (F, M, C, +, −, 0) without a click first; the camera box's
  handles no longer catch taps while hidden on a touch screen.
- **Spanish and Portuguese fit**: buttons and checkbox titles that were
  cut or overflowed grow or wrap. A file's name shows two lines before
  it is cut. Reports and Audit show the whole evidence, the reporter's
  note included, on every width; Admin → Files shows a long name whole.
- **Android: a message notification tapped after the app was closed
  opens the conversation.**
- **Less waking up.** The sound output sleeps while nothing plays (it
  woke 100 times a second to mix silence whenever a device was open);
  the microphone's worker wakes once per frame, not twice; the device
  poll no longer runs where it cannot find anything (Linux, a phone in
  the lobby); the link statistics, the resource line and Settings' log
  view work only while something shows them; the chat's follow timer
  stops while the chat is hidden; the admin panel's long tabs build
  only the rows on screen. A stream window that is wholly covered
  (macOS, X11) stops decoding. Pasting a picture no longer stalls the
  window. Old cached avatars are pruned after 60 days.
- **Windows: a server that goes away is one log line**, not one per
  packet, and the batch of packets around it is no longer dropped.
- **Updates download on a slow line.** A download that took longer
  than 30 seconds always failed; now only a link that stalls for 30
  seconds does. A 1.5.2 desktop updating while its dedicated server
  runs finishes the update and leaves that server for the next one.

- **A transcript's text file shows TXT on its card**, not the end of
  `text/plain; charset=utf-8` spilling out of the tile. A file's card
  names its type by its extension, at most five letters.
- **Transcripts lose fewer words.** Someone who talked for more than
  12 seconds and stopped just after the transcriber cut the stretch
  lost the words after the cut (ramble-core 0.3.1); stretches are now
  cut at 30 seconds, as Ramble's own app cuts, so a reader who only
  breathes between sentences is cut less than a third as often; and
  audio the mixer laid a little over the end of the speaker's last
  (a phrase that arrived sooner than the one before) is no longer
  skipped, which cut the start of the phrase. With `logging.level:
  info,server::recorder::transcribe=debug` the server logs each
  stretch it transcribed: when, how long, and how many words, without
  the words. (`logging.level` takes env_logger's directives now, so
  one part of the server can say more than the rest.)

### For server hosts

- **The database is copied before a migration**, whole and consistent,
  to `baucord.db.schema-<n>` beside it. Delete it once the new version
  runs well.
- **Recordings no longer count against `files.total_cap_gb`**; they have
  `recording.total_cap_gb`. A recording that finishes while the server
  shuts down keeps its row; `server backup` includes running
  recordings' spool; pruning a recording no longer logs a false
  warning. `recording.transcribe` downloads the model into `models/`
  in the identity folder unless `RAMBLE_MODELS_DIR` is set.
- **Renaming an occupied channel keeps its people and its recording.**
  They were all sent to the lobby.
- **A restarted server resets the old sessions at once**: clients
  reconnect in a second, not after 30.
- **Cameras are no longer capped by the screen shares' viewer limit**:
  on the official server the ninth person of a room of ten saw no one's
  camera. A camera's viewers are its channel. Auto-AFK leaves people
  with their camera on alone.
- **`logging.stats_interval_secs: 0` turns the stats line off.** The
  relay line counts cameras apart from screens.
- **ONNX Runtime is in the third-party notices.**

### Bot gateway

- A bot dropped for not reading its frames is told why (a close
  frame). One bot's `STOP` no longer drops another bot's queued audio.
- Without `--token`, requests a web browser sends are refused, so a web
  page cannot drive a bot on the same machine; the token is compared
  in constant time.
- `--server` is resolved again at every reconnect, and IPv6 servers
  work. The gateway announces only what it reads (no camera,
  transcripts or admin feeds). A graceful server restart no longer
  ends every bot; a playing bot reconnects with a backoff; the voice
  queue is bounded; each bot costs no wakeups while idle.

## 1.5.2 (2026-11-13)

Fixes to 1.5.1, and a streamer's camera in their stream.

- **Cameras that would not open on Windows now do.** (Listed for
  1.5.1, but that release was built without it.) A camera that
  states its frame rates as fractions (29.97 fps as 30000/1001) —
  common for capture cards, virtual cameras and phone-as-webcam apps —
  listed no formats, and turning it on failed with "Failed to fulfill
  requested format". Its rates are now rounded. A camera that offers
  only formats baucord cannot read still fails, and the log now names
  the camera and what it offers.
- **Cameras that would not open on Linux now do.** A USB webcam
  appears to Linux twice (`/dev/video0` for the picture, `/dev/video1`
  for metadata, same name), and both were listed in no set order: the
  camera picked could be the one with no picture, and turning it on
  failed with "Failed to Fufill". Only the picture one is listed now,
  once. The Windows fraction problem was there too, and more: a
  virtual camera (v4l2loopback: phone apps, OBS) that offers a range
  of sizes or rates instead of a list, or only the YU12/YV12 pixel
  layouts, listed nothing. Ranges now offer the usual sizes and rates
  inside them, and YU12/YV12 are read.

- **GIFs send again.** An animated GIF picked, dropped or pasted into
  chat showed in the preview, then failed with "cannot send
  picture.png: only PNG, JPEG and WebP images are accepted". Pictures
  moved to the server's file storage with the avatar's list of types,
  which has no GIF, and every picture was announced as `picture.png`.
  The server now takes GIF pictures (never as avatars), and the app
  names and types each picture for what it is. **The server fix alone
  is enough** for 1.5.0 and 1.5.1 apps; the app's part is the name in
  the toast. A GIF over the picture size cap (the avatar cap, 256 KB by
  default) goes as a file, as a large PNG does, and needs the files
  permission.

### New

- **A streamer's camera in their stream.** In Channel view, the Live
  badge on someone's tile opens their stream. If their camera is on,
  it shows in the stream's window as a small box over the picture, the
  way a streamer's face sits over their game: drag it anywhere, resize
  it from its inner corner, hide it with its ✕, the bar's camera button
  or C, and double-click it to put it back top-right. While you watch,
  their tile shows their picture with a **Watching** badge (a click
  brings the stream's window forward); closing the stream puts their
  camera back on the tile. Needs no server update.
- **Channel view's tiles are nearly square** (5:4, square on a phone
  held upright), so more people fit: six on a phone. Someone without a
  camera shows as their picture in the roster's rounded square,
  floating on a ground of the picture's own main color (a cream dog on
  warm tan), not on a dimmed copy of it over a color picked from their
  name; someone with no picture keeps their initial on their name's
  color. The columns are the ones that make the tiles biggest, and a
  tile is never wider than 560 px on a big screen. In a narrow window,
  Leave call shows its icon alone.

## 1.5.1 (2026-11-13)

Fixes to 1.5.0.

- **The Android and iPhone apps build again.** 1.5.0's phone builds
  failed on a camera decoder only the desktop build had; the pull
  request check now compiles both apps for their targets.
- **Clearer logs when a camera tile stops moving.** The log now says
  when Channel view starts and stops watching each camera, a camera's
  per-stream lines name it ("viewing 1234 (camera)") instead of a
  19-digit number, and they count the frames that reached the tile
  ("shown …/s"), as a stream's always did. Nothing changes on screen.

## 1.5.0 (2026-11-12)

Recording a voice channel, the channel timer, and a new way around the
app: Channel, Chat and Messages. Built on 1.4.0; the two can ship
together.

### Before you update a server

- **The database moves to schema 8, one way.** Migration
  `0008_recordings` adds the `recordings` and `recording_access`
  tables and the `recorder` role. A server older than this release
  refuses the upgraded database; to go back, restore a backup taken
  before.
- **The server image now builds libopus** (the recorder decodes
  voice); building it yourself needs `cmake`, as the gateway's does.
- **A new `recording:` section** in `server.yaml` (readme): on by
  default on a persistent server, 4 hours at most a recording, 2 at
  once, 10 GB on disk, kept 30 days — `retain_days: 0` keeps them for
  good. Running recordings spool to `recordings/` beside `blobs/`.

### Recording

- **Record a voice channel, natively.** Someone with the new `record`
  permission — admins, and the new built-in `recorder` role — starts
  it from the channel's right-click menu or `/record`, and stops it
  from the REC label, the menu or `/record stop`. The
  channel shows a bordered **REC** label to everyone (the same in
  every language) and a chime plays in the room; a client too old to
  show the label cannot join while it records, and a recording does
  not start while such a client is in the room.
- **One WAV of every voice**, mixed on the server from the voice it
  already relays — no bot, nothing extra from the clients. It ends by
  hand, when the room empties, at `max_minutes`, or at shutdown (the
  file is finished at the next start).
- **Delivered by Server, to the people in it.** Everyone who was in
  the channel while it recorded gets the file in a "Server"
  conversation at the top of Messages, named with the channel, date, time
  and length; nobody else can fetch it. Large files download in
  pieces straight to disk.
- **Logged.** Start and stop are activity lines for everyone and
  audit entries (`recording.start`, `recording.stop`).
- **Recorded alone, too.** The app only sends your voice when someone
  is there to hear it; a recording counts as someone, so a channel you
  record by yourself keeps your voice.

### The channel timer

- A voice channel with people in it shows how long it has been
  occupied, `HH:MM:SS`, from the first join to the last leave, beside
  its member count.

### Channel, Chat and Messages

- **One typeface everywhere: Inter**, built into the app (about 1 MB,
  the weights it uses, cut to Latin, Greek and Cyrillic; anything else
  falls back to the system's fonts), so a Mac, a Windows PC, Linux and
  the phones look alike. Chat messages are a step larger (14 px) and
  brighter, with a little more room between people.
- **A rail down the left, at every width** — a phone's too. Its first
  two buttons pick the main column, the channel list or (in a call)
  Channel view; pressing the one showing hides it, leaving the chat.
  Chat shows or hides the chat beside it. Then Messages, and the admin
  panel and Settings at the foot. Too narrow for two columns, one
  shows: the list or Channel view, or the chat in their place. The
  layout is kept; the Messages section and its view bar are gone.
- **Joining a channel opens Channel view**: your channel as a grid of
  tiles, with its name, timer and REC label, and the call's bar at the
  bottom — mic, headphones, screen, camera and **Leave call**. Its back
  arrow swaps it for the channel list; the chat's arrow hides the chat,
  and Messages has one back to the channels.
- **Chat counts what you missed while hidden.** With the chat hidden
  beside the list or Channel view, or while you are in Messages, new
  lines in it add to the count on the rail's Chat button; showing the
  chat clears it.
- **The chat is a step lighter** beside another column, so its edge
  reads, and the strips between columns carry a grip to drag them.
- **Messages is an inbox** ("Mensajes" in Spanish): each conversation
  with the person, the newest line and its time, unread counts, and a
  search; pick one and it opens beside the inbox as bubbles, ours on
  the right, with where the person is in its header. The window shows
  nothing else, and in a call the inbox's foot keeps mute, deafen and
  leave. Messaging someone from their menu opens Messages on them. A
  server sends the newest lines with the list (new feature bit
  `DM_PREVIEW`); an older server's inbox fills them in as messages
  come.
- **Telemetry can be turned off.** Settings → General → Privacy has
  *Send telemetry to servers*; off, no telemetry line or event leaves
  the app (calls work the same). The line now also names your camera
  when it is on.
- **Tiles show the whole picture**, with the person's role icon and
  level beside their name and their progress to the next level along
  the bottom.
- **"General" is now "Chat"**: there is one text room, so it is named
  for what it is.
- **Admin logs moved to the admin panel.** The audit is the panel's
  Audit tab, live while it is open; the "Admin logs" conversation is
  gone. Slash commands work in any conversation, as before.
- **Cameras in Channel view, from the desktops.** The camera button,
  beside the screen-share button, turns yours on — at 720p and 30 fps
  by default, or 1080p or 480p (240p for a camera with no more),
  stepping down a size when the people watching lose packets, never
  below 480p; it shows on your tile for everyone in the channel and,
  mirrored, for you. Leaving the channel turns it off. Members and up
  may (the new `camera` permission). **Settings → Camera** picks the
  camera and its quality (the sizes it really has), previews it, and
  mirrors your own picture (on by default). The phones show cameras; sending from them is
  next. macOS asks for camera access the first time. The app opens the
  camera in a format it really lists (a Mac's camera has no MJPEG), at
  the closest size of 24 fps or more.

### Calls

- **Leave call, without leaving.** In a voice channel the red button
  is **Leave call**: it takes you back to the lobby, still connected
  and unseen, with chat and messages where they were. From the lobby
  the button is **Disconnect**, as before. A server without a lobby
  (older than 1.1.5) disconnects either way.
- **The join chime is for joining voice.** Connecting into the lobby
  is silent; picking a channel plays it, and leaving a call (or
  disconnecting from one) plays the leave sound.
- **No DM chime while you are reading it.** A direct message chimes
  only when the app is not focused or that conversation is not on
  screen.
- **Watching a stream is not idle.** Auto-AFK leaves alone anyone
  subscribed to a screen share, however quiet they are.

## 1.4.0 (not released on its own: shipped in 1.5.0)

Numbered for the bot and plugin framework planned on it (the spec is
in the 2026-10-27 review document), on top of the 2026-10 review fixed
whole: what costs while nothing happens, pictures and memory, Windows
audio, Settings that save only when asked, and the release pipeline.
The 1.3.0 that was next became this.

### Bots

- **`baucord-gateway`: bots in any language.** A new binary
  (`crates/gateway`) connects to a server as a user with a key of its
  own and serves a WebSocket on the loopback where a bot reads JSON
  events (`READY`, `MESSAGE_CREATE`, `MEMBER_ADD`, `VOICE_STATE`, …),
  sends JSON actions (`CREATE_MESSAGE`, `CREATE_DM`, `JOIN_CHANNEL`,
  `SET_NICKNAME`, `FETCH_HISTORY`, …) and streams PCM that the gateway
  encodes as Opus and plays into the bot's voice channel, one 20 ms
  frame every 20 ms whatever the bot's pace. Admission is an invite
  code on the first run and the key alone after; the server's identity
  is pinned on first use like the app does. A Python echo bot and a
  `yt-dlp`/`ffmpeg` music bot are in `crates/gateway/examples`, the
  wire is `crates/gateway/README.md`. Tested against a real server on
  the in-process network (admission, chat both ways, voice reaching a
  listener, a refusal) and live on Linux. Slash commands and the `bot`
  role come with the server's side of the bot work; until then a bot
  reacts to chat lines and is an ordinary member.
- **A bot in Rust is one binary.** The gateway is also a library,
  `gateway::bot::Bot` (`connect`, `events`, `act`, `play`,
  `stop_playing`), and `crates/gateway/examples/music.rs` is a music
  bot built on it with nothing to install: `!play <file or url>`,
  `!skip`, `!stop`, `!queue`, files from a `--library` folder and
  never outside it, URLs and internet radio fetched as they play,
  decoded in-process (symphonia, rubato — the audio engine's crates).
  Run live against a real server: a 6 s file lights the bot's speaking
  light for 6.2 s, a queued track follows by itself, `!skip` starts
  the next within 30 ms, `!stop` goes quiet within 0.2 s.
  A link to a YouTube, Spotify, SoundCloud or Bandcamp page — the
  page about a track, not the track — gets a line saying so and what
  the bot does play, instead of a decoder error after a megabyte of
  HTML (the first live test tried all four).
- **A bots guide on the website**, `baucord.com/bots.html`, in the
  hosting guide's shape: the music bot and its commands, a bot of your
  own in thirty lines of Python, what a bot sees and does, playing
  audio, keeping it running, the rules, and what is coming. Linked
  from the front page in all three languages.

### Before you update a server

- **The database moves to schema 7, one way.** Migration
  `0007_drop_unused` drops seven columns nothing read:
  `users.profile_locked`, `user_keys.label`, `channels.is_afk`,
  `channels.position`, `blobs.declared_mime`, `telemetry_samples.sample`
  and `telemetry_events.event`. A server older than this release
  refuses the upgraded database. To go back, restore a backup taken
  before the update (`server backup FILE.tar` now, `server restore
  FILE.tar` then).
- **The 1.0 `authentication:` section is gone from the code.** It has
  been ignored since 1.1 and still is, with the same warning at start.
  Any other top-level section the server does not know (a misspelt
  `chanels:`, say) is now named in a warning too, instead of being
  skipped without a word.
- **Docker:** the example config writes the database path out,
  `persistence.path: /app/data/baucord/baucord.db`. That is where the
  relative default already put it, so nothing moves; it just no longer
  depends on the container's working directory. The official server's
  own `config/baucord.yaml` says port 51000, like the compose file.
- **The image is built on Debian 12 (bookworm)**, like the distroless
  runtime it runs on, and is started once before it is pushed. `latest`
  only moves for the newest stable release: rebuilding an older tag or
  publishing a backport no longer moves it backwards (which made hosts
  that pulled it refuse their newer database). The same rule now holds
  for the version file the apps check for updates and for the website.

### Server

- A client that vanishes (no goodbye) is noticed after up to about 50
  seconds instead of about 30: the server now sends a keep-alive every
  20 seconds, so a phone in the lobby with its screen off keeps its
  session, and the 30-second idle timeout counts from the last one.
- Upload budgets: pictures and files have separate per-person buckets,
  so one large file no longer blocks every picture on the server for a
  minute. The server-wide budget counts them apart too, and the file
  bucket is never below the largest allowed file.
- Chat pictures larger than 4096 pixels on a side are dropped by the
  relay (no app makes them; a crafted one could exhaust a receiver).
- `limits.max_chat_bytes` is capped at 4096 (one message has to fit a
  history page), with a warning; an oversized newest message is
  truncated instead of giving an empty page.
- A ban made from the admin panel can no longer drop out of memory
  after a run of failed reloads.
- A direct message whose save timed out keeps its file; the server
  recounts the file's references when the store answers.
- The command line applies the panel's limits: at most as many roles,
  and restriction reasons cut to the same length.
- Telemetry: the server stores the figures it reports on (round trip,
  loss, sharing figures, audio device names) and the kind of each
  event, not the whole sample; the full line still goes to the log when
  `logging.telemetry` is on. Idle clients send it once a minute instead
  of every 10 seconds.
- A server that is full now says so: apps show "The server is full
  right now." and retry after 5 to 60 seconds. Every reconnect wait has
  a random spread (±50%), so a restart no longer brings everyone back
  in the same instant.

### Desktop

- **Settings → Stream.** A tab for how your screen share starts:
  resolution and frame rate (the presets, as two pickers), the encoder
  — Automatic, GPU or CPU — visibility (My channel / Everyone, as in
  the share dialog) and the mouse pointer. The share dialog opens on
  these and writes its own picks back, so the two never disagree.
- **Streams no longer starve behind a game (Windows).** A game that
  keeps the GPU at 99 % made the share wait its turn — the stream
  dropped to a few frames a second while the game ran fine, until the
  game's frame rate was capped. That was not a shortage of GPU (the
  share needs a few percent) but the GPU scheduler's queue: the share's
  copies and encodes sat behind the game's work. While sharing, baucord
  now asks Windows for a higher GPU scheduling priority, as OBS does
  (`D3DKMTSetProcessSchedulingPriorityClass`: realtime when started as
  administrator, high otherwise) and sets its capture device's thread
  priority to the maximum; it goes back to normal when the share stops.
  The game gives up a frame or two a second to the stream. The switch
  is Settings → Stream → "Stream encoding priority", on by default,
  Windows only (macOS and Linux have no such knob).
- **GPU or CPU encoding is a choice.** Automatic (as before: NVENC,
  Quick Sync, AMF or VideoToolbox when one opens, x264 otherwise), GPU
  only (the share refuses to start without a hardware encoder instead
  of quietly costing the processor) or CPU only (x264 whatever the GPU
  offers — the way around a driver whose encoder opens but streams
  badly). A mid-share encoder switch stays within the choice.
- Settings' switch rows measure a hint that wraps to two or three
  lines; before, one ran into the row below.
- **Settings say what they are.** Labels name the setting in a few
  words and keep at most one line under them: "Connect on launch",
  "Check for updates on launch", "Message timestamps", "Image upload
  size"; Audio's "Microphone", "Output", "Gain", "Sensitivity",
  "Volume" under their headers; a one-line Debug lead. The share
  dialog's "Visible to" is "Visibility".
- **macOS: a real app.** The Mac download is now `baucord.app` in a
  disk image: open it and drag baucord into Applications. One app for
  Apple silicon and Intel Macs. It opens its window without a Terminal
  window first, has its icon in the Dock, and asks for the microphone
  as baucord. Signed with a Developer ID and notarized by Apple once
  those are set up (macos/README.md).
- An installed `baucord.app` updates itself whole, and keeps its
  settings and identity in `~/Library/Application Support/baucord`,
  never inside the app. Copies still running from the old zip go on
  updating from it. **Moving from the zip to the app:** before the
  app's first start, copy `settings.json` and `identity.key` from the
  zip's folder into `~/Library/Application Support/baucord`; otherwise
  the app starts as a new user with a new identity (macos/README.md §1).

- **Sharper 1080p streams.** 1080p at 60 fps encodes at 10 Mbit/s (was
  8) and at 30 fps at 7.5 (was 6). A frame too large to send no longer
  costs the share minutes of quality: the encoder's quality floor
  (since 1.1.9, the remedy for AMD's oversized keyframes; it binds
  every frame, not only keyframes) now rises only as far as that frame
  needed and comes back down once keyframes fit with room, instead of
  jumping four steps at a time and reopening every 30 s into another
  oversized keyframe. It was most of what AMD and Mac sharers lost.
- **Settings save only on "Save and close".** Close, Escape and Back
  put everything back as it was when the page opened; Reset to
  defaults only changes the values on the page. Quitting with unsaved
  changes (the tray's Quit, `/quit`, closing the window without a tray,
  or restarting for an update) asks first: Save and quit, Quit without
  saving, or Cancel. When the system ends the app, nothing unsaved is
  kept.
- **Windows: other apps are no longer turned down in the lobby.** The
  call path (the communications device, which Windows ducks other apps
  for) opens only in a voice room, and under the Automatic echo
  setting only on speakers; headphones never use it. Stream audio
  in a room is opened by device id rather than as a communications
  stream, aimed at reports that watching a stream on Windows 11 still
  lowered other apps (not yet confirmed on hardware).
- A device you picked stays picked while it is unplugged; the system
  default stands in until it returns. Closing Settings or resetting it
  no longer reopens the microphone and speakers mid-call.
- Windows: with an output or microphone picked, a USB or Bluetooth
  device that becomes Windows' default no longer sends the app's voice
  thread spinning at a full core until a re-pick or a restart (a
  side effect of October's fewer wake-ups).
- Screen sharing on Windows: a portrait (rotated) monitor is shared
  upright through the screenshot path instead of sideways; locking the
  screen no longer demotes the share to screenshots for good (streaming
  is retried every 10 seconds); 1440p and 4K screens are halved on the
  GPU when the stream is at most half their size; moving the pointer
  over a still desktop no longer re-reads the whole screen; an encoder
  that starts failing (a driver reset, sleep) is reopened. (The GPU
  halving and the pointer path are type-checked, not yet run on
  Windows hardware.)
- Screen sharing on Linux (X11) reads only what changed (DAMAGE); the
  screenshot path (macOS, Wayland, Windows' fallback) slows to five
  grabs a second after two still seconds. A share nobody watches runs
  at the still-screen pace on every platform.
- Dropping or picking a huge file no longer freezes the app: files are
  read and hashed off the UI and network threads, and the size is
  checked first.
- A minimized or hidden stream viewer keeps its sound and stops
  decoding video. A viewer minimized once no longer blanks that
  sharer's *next* stream for the rest of the run (it was dropped
  before decoding: black, silent, nothing in the log).
- A received program (`.exe`, a script, an installer) is marked as
  coming from the internet (Windows' Mark of the Web, macOS'
  quarantine) and opens its folder instead of running.
- The log is `baucord.log` in the config folder (beside
  `settings.json`), rolled over to `baucord.log.1` at 5 MB; it was in
  the working directory and grew without limit.
- When settings move to another folder, the identity key and your
  avatar move with them: you no longer turn into a new account.
- Received file names are made safe to save on Windows (reserved
  names, `< > " | ? *`, direction controls, long names).
- A failed update download is cleaned up, and installing no longer
  freezes the window.
- BMP and TIFF pictures can still be pasted and attached on the
  desktop (the phones no longer carry those decoders).

### Phones

- **iPhone: a TestFlight beta.** The release workflow uploads each
  build to TestFlight; testers install it from the TestFlight app, no
  cable or registered device needed.
- **Android: a Play internal-testing track.** The release workflow
  uploads the app bundle to Play's internal track itself once a
  service account is set up (android/README.md §6a); the release
  notes it shows live in `android/play/whatsnew/`. Promotion to closed
  testing and production stays a click in Play Console.
- iPhone: a phone call taken in the lobby no longer leaves the app
  spinning in the background afterwards, where iOS ended it.

- A stream you watch stops when the app goes to the background and
  resumes by itself when you come back: no video or sound is downloaded
  for a screen nobody sees.
- Android: a phone in the lobby with the screen off keeps its session.
  The AFK room no longer counts as a voice room for the foreground
  service and wake lock.
- iPhone: connecting no longer stops other apps' audio (only a voice
  room takes over the audio session).
- A mention plays the mention chime; a burst of direct messages makes
  one sound and one banner, not one each.
- Settings fits an iPhone SE, the emoji palette scrolls with a finger,
  toasts and menus stay clear of the status and navigation bars, and
  dialogs sit above the keyboard. Touch targets are at least 40 px,
  Back cancels an edit, and Clear chat asks first.
- Quitting from Android with unsaved Settings changes asks, as on the
  desktop (the three buttons stack on a narrow screen).
- A stream whose decoder lost its session asks for a fresh picture
  instead of staying frozen.
- iPhone: builds can go to TestFlight, uploaded by the release workflow
  (with an App Store profile and an App Store Connect API key). The app
  carries a privacy manifest, and its icon no longer has transparent
  corners, which iOS showed as black.

### Everyone

- Pictures you send have their EXIF data removed (camera, GPS
  location) and are turned the right way up first; a portrait photo no
  longer arrives sideways.
- Pictures and avatars decode off the UI thread; an avatar larger than
  512 px is refused and shows the initial. Chat pictures are no longer
  also kept as avatars (they were written to disk for good).
- A person's menu acts on the person you opened it on, even if the
  roster moved meanwhile.
- Tabs in a message become four spaces, so pasted code keeps its
  indentation. Messages keep emoji variation selectors as typed (they
  were stripped for good on sending), and the picker no longer lists
  five glyphs twice.
- A picture in a direct message is downloaded once (it was fetched
  twice), and one whose download failed is tried again.
- "Load earlier" stops, with a line saying so, where the chat would
  start dropping the rows being read.
- The latency line's "loss" is translated.
- The roster sorts names without regard to case ("ana" before "Zoe").
- A stream's mute and volume set before its sound starts are kept.
- Cancelling a download stops the server sending it.
- Invite codes no longer appear whole in the app's log.
- Changing the language updates the tray, the roster and the admin
  channel's name at once.
- The connect card holds only the form. A connection error, a ban or
  kick verdict and a missing device show as toasts at the top of the
  window, the last two until they no longer apply (a click on the
  device one opens Settings), and the card centres below them. A
  window shorter than the card scrolls.
- Settings' and the admin panel's footer is a bar across the whole
  window, with its buttons in the bottom-right corner; on a big window
  they stopped in the middle of it. Both scroll with the bar at the
  window's edge (the admin lists' bar ran over the role pickers), and
  the admin panel's rows may grow to 960 px.
- A stream ending in your channel plays the start's two notes falling
  (the setting is now "starts or stops sharing"). A sharer who quits or
  leaves gets the leave chime alone.
- Editing or making a role opens its own page in the Roles tab, in place
  of the list, with an arrow back; Escape and Back leave the editor
  before the panel.
- A ban says its length and reason with spaces between them ("…from
  this server for 2 h: spam", not "…from this serverfor 2 hspam").

### Under the hood

- Far fewer wake-ups with nothing happening: the voice thread, the
  network watcher, the capture and encoder workers, the key watcher
  (its check on whether key events arrive now backs off to every 4
  seconds and is settled once per run), timers paused while nothing is
  shown, and no Opus encoding when nobody can hear it (a microphone
  test, the Settings meter, a room with nobody else).
- FFmpeg 7.1.2 on every desktop, the Linux and macOS source checked
  against its SHA-256; the unused avfilter and swresample libraries are
  no longer linked, nor built on Linux and macOS (Windows' prebuilt
  FFmpeg still contains them, unused, until it is next rebuilt).
- The app reads its own CPU and memory figures directly on every
  platform (`sysinfo` is gone).
- Release builds take `Cargo.lock` as written on every platform;
  signed Android builds come only from release tags, and their
  workflow artifacts are kept for 7 days.
- Releases wait for the checks: every release workflow runs the
  format, lint and test gate on the tagged commit and attaches, pushes
  or uploads nothing until it passed (a tag on a commit whose check
  the next push had cancelled released untested). The Windows build's
  prebuilt FFmpeg is checked against a pinned SHA-256 before it is
  unpacked. The website names the version whose files are there (the
  `version` file's), not `main`'s `Cargo.toml` — bumping the version
  before its release advertised downloads that did not exist — and
  hides a download whose file is missing.
- CI: one lint pass instead of a check and a lint, a pinned nightly for
  formatting, the chat-scroll harness, and a Windows type-check from
  Linux on every change.
- The third-party notices list our own crates out (a hand-written list
  had missed `keywatch`) and the website's Alpine.js in.
- House style, measured against Google's Rust style guide (the
  "Google's Rust guide vs baucord" doc, SESSION-GUIDE.md §4): every
  `unsafe` block says why it is sound (65 new `// SAFETY:` comments, and
  clippy now warns about a missing one); every public item of the
  `protocol` and `transport` crates is documented (`missing_docs`);
  `VoiceChat::set_presence` takes a `Presence` (lobby, live, muted)
  instead of two booleans; `get_`-prefixed getters renamed
  (`AudioStats::summary`, the server's `username_of`); a few `&String`
  and `&Option<String>` parameters take `&str` and `Option<&str>`; doc
  tests on `encode_client_message`, `Driver::new_client` and
  `Bot::connect`; `cargo bench -p audio` times the resampler and a
  jitter-buffer tick; imports are one `use` per module.
