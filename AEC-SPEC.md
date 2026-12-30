# baucord — Acoustic echo cancellation (AEC) technical spec

> In use on Windows (§4), Android and iPhone. Open: macOS and Linux (§9,
> PRODUCTION-PLAN PRD-5), a canceller of our own where the platform has
> none (§8). The decisions since the first draft are rows in
> `docs/DECISIONS.md`, `AEC E1` to `E16`, and win where the text differs.

## 0. Purpose and scope

People on laptops using the built-in speakers and microphone send
everyone else their own voices back. Until 1.1.7 baucord had no echo
cancellation — not in software, and not from the OS, because of one
omission (§2). The design is **platform-first**: every OS ships a
tuned canceller that already has the hard part solved — the reference
signal, i.e. knowing exactly what the speakers played and when — so
the app asks the platform first and would carry its own canceller
only where the platform has none (§8).

Windows came first (§4), because it is where the users are. The
contract (§3) is what every platform implements: Android's
`VoiceCommunication` path (`ANDROID-SPEC.md` §6) and iOS's VPIO unit
(`IOS-SPEC.md` §6.3) are its second and third; macOS and Linux are
§9.

Out of scope: noise suppression and AGC beyond what the platform chain
does (RNNoise stays as it is, §3.4), any change to the encoder
ladder.

## 1. Decisions

| # | decision | why |
|---|---|---|
| D1 | Platform AEC first; software AEC only as a measured fallback | the platform has the reference signal and the tuning; we have neither |
| D2 | One setting, `audio.echo_cancellation`: **Auto** (default) / Always / Off | Auto = only when the output is speakers; nobody on headphones sees any change |
| D3 | In AEC mode the streams are opened in Windows' **Communications** category; otherwise the category stays as today (`Other`) | that category is what turns the OS voice chain on — and what triggers Windows' "reduce other sounds" ducking, which headphone users must not get |
| D4 | In AEC mode "Default" resolves to the **Default Communications Device**; otherwise the console default, as today (since 1.2.1 the Communications default unless the setting is Off, for the decision too: E13) | it is the device Windows users assign to calls; Discord and Teams follow it |
| D5 | The active tier is *verified*, not assumed, and reported in `/audio`, the log and telemetry | an AEC that isn't there is the next bug report; the report is what tells tier 2 apart from "works" |
| D6 | RNNoise stays on (it has no setting any more) | the OEM chain's own NS is device-dependent; removing ours on faith would regress quiet-room users |
| D7 | The fallback (§8) is chosen after the tier reports from the users' machines, not now | two candidates with different costs; the probe data decides |

## 2. Why Windows had none

Windows applies its voice-processing chain — the OEM's APOs (Realtek,
Intel, Synaptics, Cirrus ship AEC/NS/AGC on nearly every laptop) and,
on Windows 11, Microsoft's own where the driver opted in — **only to
streams in the `Communications` category**. `wasapi.rs` used to open
its streams without a category (`AudioCategory_Other`), so no
canceller ever ran on our microphone, whatever the laptop had. Headset
users never heard the echo, which is why it was tolerable.

## 3. The contract, in the `audio` crate

### 3.1 Setting

`AudioSettings.echo_cancellation: AecMode` with
`enum AecMode { Auto, Always, Off }`, `#[serde(default)]` → `Auto`,
serialised as the lowercase word, in `settings.json` under `audio`.
Settings → Audio gets a picker beside the device pickers; changing it
reopens both streams through the existing device-change path.

### 3.2 Policy (pure, unit-tested)

```rust
pub enum OutputKind { Speakers, Headphones, Unknown }   // from the render endpoint

pub fn wants_aec(mode: AecMode, output: OutputKind) -> bool {
    match mode {
        AecMode::Off    => false,
        AecMode::Always => true,
        AecMode::Auto   => !matches!(output, OutputKind::Headphones),
    }
}
```

`Unknown` counts as speakers: a device that does not say what it is
gets AEC, because the failure mode of a missing canceller (echo for
everyone) is worse than the failure mode of an unneeded one (a few ms
of latency and possible ducking for one user, who can pick Off).

### 3.3 What the backend reports

`AudioStats.aec` (E1):

```rust
pub struct AecReport {
    pub mode: AecMode,
    pub tier: AecTier,               // Platform, None (a software tier would join it, §8)
    pub output: OutputKind,
    pub reference: Option<String>,   // the render endpoint used as reference, if known
    pub reason: &'static str,        // why this tier: `aec::reasons` ("headphones", "off", …)
    pub lowers_others: bool,         // Windows would not take "do not lower the others" (E15)
}
```

No vendor: Windows cannot tell an inbox canceller from an OEM one
(E2). Filled when the streams open, refreshed on every reopen.
`voice.stats_summary()` appends `aec: platform (speakers)` /
`aec: none (headphones)` / `aec: none (no canceller on this device)`
to the 10-second `audio stats:` line, and the settings page shows the
same words under the picker so the user can see what they got.

### 3.4 The processing chain

Platform AEC (when active) → our capture ring → the voice chain
(`crates/audio/src/processor/mod.rs`, RNNoise first) → Opus. The platform chain may add its own NS and AGC ahead of
RNNoise; that is accepted for this release (D6) and revisited only
with a recording that shows it hurting.

## 4. Windows

All against `wasapi` 0.24, which the backend already uses and which
wraps every call below. Verified in its source, not from memory.

### 4.1 Open sequence (capture)

```
1. device      = enumerator.get_default_device_for_role(Capture, role)     // role: §4.3
                 or the named device, as today
2. client      = device.get_iaudioclient()
3. if wants_aec:
     client.set_properties(AudioClientProperties::new()
                           .set_category(AudioCategory_Communications))     // BEFORE initialize
4. client.initialize_client(...)                                            // existing, with the
                                                                            // autoconvert fallback
5. if wants_aec:
     match client.get_aec_control() {                                       // Windows 11 22H2+
       Ok(ctl)  => ctl.set_echo_cancellation_render_endpoint(&render_id),  // our output device
       Err(E_NOINTERFACE) => {}                                             // older Windows, or the
                                                                            // effect picks its own
       Err(e)   => log, continue
     }
     tier = match client.get_audio_effects_manager()
                        .and_then(|m| m.get_audio_effects()) {
       Ok(Some(effects)) if effects has ACOUSTIC_ECHO_CANCELLATION on
                          => Platform
       Ok(_)              => None ("no canceller on this device")
       Err(_)             => Platform, unverified, if the category was set
                             (Windows 10: no effects manager, effects may still run)
     }
6. proceed as today (capture client, event handle, worker thread)
```

Step 3 is the whole fix on most laptops. Step 5 is what makes D5 true.

Render opens the same way with the same category decision, so that
Windows sees one communications session (ducking and communications
routing behave coherently) — verify on the first laptop that the OEM
render chain does not change the sound audibly when the category
flips; if it does, render stays `Other` and a row in DECISIONS says so.

### 4.2 Output kind

`OutputKind` comes from the render endpoint's
`PKEY_AudioEndpoint_FormFactor` (`Speakers`, `Headphones`, `Headset`,
`LineLevel`, `SPDIF`, `HDMI`, `UnknownFormFactor`…):
Headphones/Headset → `Headphones`; Speakers → `Speakers`; everything
else → `Unknown` (→ speakers, §3.2). The `wasapi` crate reads
properties but keeps the accessor private, so the backend adds a
20-line helper using the `windows` crate directly
(`IMMDeviceEnumerator::GetDevice(id)` → `OpenPropertyStore` →
`GetValue`), pinned to the **same `windows` version `wasapi` 0.24
depends on (0.62)** so there is one windows tree, the rule `video`
already follows.

### 4.3 Default devices

Since 1.2.1 (E13): the Communications default unless echo cancellation
is Off, then the Console one (`communications_default`). That one
answer is used for the Automatic decision, for both streams on or off
the call path, and for the device watcher. The Sound panel shows these
as two separate "Default" entries; the settings page's device list
keeps one "Default" row and the tooltip says which one applies.

### 4.4 Vendor

Dropped (E2): `AUDIO_EFFECT` carries the effect's *type*, not who
implemented it, so the report says `platform` and nothing more.

### 4.5 Device and setting changes

The existing default-device and device-loss paths reopen the streams;
the open sequence re-evaluates `wants_aec` from the *new* render
endpoint every time, so plugging in headphones drops out of AEC mode
and unplugging them re-enters it, with the stats line saying so. An
output change that moves the plan or the reference reopens both sides
(`VoiceChat::reconcile`, a re-plan; E13); there is no in-place
reference update.

### 4.6 Ducking

A Communications session makes Windows apply the user's "When Windows
detects communications activity" setting (default: reduce other sounds
by 80 %). Auto confines this to speaker users, and since E16 to a voice
room: out of one (the lobby, the AFK room) every platform plays on a
plain stream and captures nothing. The setting's help
string says it plainly, in all three catalogs: "On speakers, Windows
may lower other apps while you talk (Sound settings →
Communications)." Since E11 each voice stream also asks Windows not to
duck others (`IAudioClientDuckingControl`, Windows 11); the stream's
log line says whether it was granted. Users still ducked: Sound
settings → Communications → "Do nothing" (`control mmsys.cpl,,3`) —
which Settings → Audio now says, with a button, to exactly the users
Windows would not take the request from (E15).

What is and is not covered (E14, E16, read from the code on
2026-10-16; none of it run on Windows):

| Who | Streams | Does Windows lower other apps? |
|---|---|---|
| Anyone, connected but not in a voice room (the lobby, the AFK room) | plain: the call path is a room's (E16) | no — since E16; before it a speakers user under Automatic opened the Communications streams at connect |
| Echo cancellation Off | plain, console default or the picked device | no: nothing says "call" |
| Automatic on headphones, a device picked | plain, by name | no |
| Automatic on headphones, "Default" | plain, the Communications default **opened by its id** | no — since E14; 1.2.1 as first written opened it through the Communications role, which is a call to Windows whatever the category |
| Automatic on speakers / unknown, or Always, in a room — Windows 11 | Communications category, the Communications default **opened by its id** (E16) | render asks not to and Windows documents that it works; capture asks too, and whether Windows offers it there is not known; with the role gone (E16), whether the category alone still counts as a call is not known either |
| the same — Windows 10 | Communications category, opened by its id | **yes, as far as is known**: the opt-out does not exist before build 20348; whether the category without the role still triggers it is what a Windows 10 machine has to say (E16) |

"Speakers" is what most desktop jacks report with headphones plugged
in, and unknown counts as speakers, so the last two rows are most
desktop users, headphones or not. On headphones, Echo cancellation →
Off is the in-app way out.

Our own sound is a separate matter: Windows lowers every session that
is not part of a call, baucord's included — a watched stream on
another endpoint than the voice, or everything when the call is
another app's. Each render stream therefore sets the session's
ducking preference (`IAudioSessionControl2::SetDuckingPreference`,
every Windows), and a watched stream's own output does the same for
its endpoint. The render line logs `own-volume=` and what the user's
Windows setting is (`Windows during calls:`).

### 4.7 Latency

The platform chain adds processing delay on capture (typically
10–20 ms). The jitter buffer and the ladder do not care; the
mute/unmute and PTT paths do not either. Noted so nobody chases it as
a regression: the `audio stats:` line already prints capture latency.

## 5. Settings UI and strings

Settings → Audio: **Echo cancellation** picker (Auto / Always / Off)
under the device pickers, with the one-line status from §3.3 beneath
it (`aec-status-*` strings). Settings → General: **Log level** picker
(error / warn / info / debug / trace), writing `logging.level` and
applied live (`log::set_max_level` plus the file logger's filter);
`RUST_LOG` still wins at startup when set. Every new string in the
three Fluent catalogs, every `Tr` property in `fill_tr`; the Slint
changes checked and rendered before hand-over (guide §1).

## 6. Telemetry and logs

- At open: `info!("audio: capture <name> category=<Other|Communications>
  aec=<tier> ref=<render name> output=<kind>")`.
- `audio stats:` every 10 s carries the `aec:` field (§3.3).
- `telemetry_samples` gets the tier as a small integer when the
  telemetry columns are extended; until then the log is the record.

## 7. Verification on the users' machines

In order, each one recorded with machine and result:

1. Laptop on speakers, one far-end talker: they must not hear
   themselves. `/audio` shows `aec: platform (speakers)`.
2. Same laptop, headphones plugged: `aec: none (headphones)`, no
   ducking of other apps, sound as before.
3. Plug/unplug during a call: the stats line flips within a second,
   no stream restart audible beyond the device change itself.
4. A Windows 10 machine with a USB microphone and no OEM effects:
   expected `aec: none (no canceller on this device)` — this is the case §8
   exists for; count how many users land here.
5. Windows 11 22H2+: the log shows the reference endpoint accepted
   (`set_echo_cancellation_render_endpoint` succeeded).

An optional `baucord --audio-probe` prints, for every capture endpoint:
form factor of the current output, whether the effects manager
exists, and the effect list with states — one paste from a user
answers tier questions without a call.

## 8. Tier 2: when the endpoint has no AEC

Decided after §7 step 4 has numbers (D7). The two candidates:

| | Voice Capture DSP (Microsoft DMO) | WebRTC AEC3 in-app |
|---|---|---|
| availability | every Windows since Vista, in the box | source build (C++), `webrtc-audio-processing` crate |
| quality | 2000s-era AEC+NS+AGC+VAD; wideband at most (≤ 22.05 kHz mono output — verify), i.e. Opus WB instead of our SWB/FB | state of the art; full band |
| integration | replaces our WASAPI capture in that tier (the DMO in source mode owns both devices); COM + property stores | our capture + a loopback capture of the render endpoint (`AUDCLNT_STREAMFLAGS_LOOPBACK`, which `wasapi` supports) → APM `process_reverse`/`process` per 10 ms; alignment is on us |
| reuse | Windows only | Linux (no PipeWire), Android without platform AEC, macOS if VPIO ever fails |
| build risk | none | MSVC build of the WebRTC APM; binary size |

If fewer than ~1 in 10 users hit step 4, tier 2 waits. If more, the
DMO is the fast route and AEC3 the right one; the pick gets a row in
`docs/DECISIONS.md`, with the numbers.

## 9. Other platforms (the same contract)

- **Android** (done, E4, E9): `Usage::VoiceCommunication` +
  `InputPreset::VoiceCommunication` + `MODE_IN_COMMUNICATION`, as in
  `ANDROID-SPEC.md` §6; `OutputKind` from the current route (speaker
  vs earpiece/headset). Both streams in performance mode *None* and
  capture on an audio session of its own, with an
  `AcousticEchoCanceler` created on that session and read back.
- **iOS** (done, E10): the VPIO unit in the `voiceChat` mode
  (`native::vpio`, `native::avsession`); `OutputKind` from the session
  route's output ports.
- **macOS** (open, PRD-5): the same VPIO unit, with the device chosen
  through `kAudioOutputUnitProperty_CurrentDevice` (E8) — cpal's
  CoreAudio path does not expose the voice unit. `OutputKind` from the
  output device's transport type / data source.
- **Linux** (open, PRD-5): PipeWire's `module-echo-cancel`
  (WebRTC-based) does the job system-wide when the user enables it;
  the app's part is the Communications-equivalent stream role
  (`media.role = Communication`) so PipeWire can apply it, and
  reporting whether the echo-cancel source is what we opened. Without
  PipeWire, tier 2's software path.

Each reports through the same `AecReport`, so `/audio` reads the same
on every OS.

## 10. Where it lives

`audio/src/aec.rs` (the contract and its tests: `AecMode`,
`OutputKind`, `wants_aec`, `AecReport`, the output-kind classifiers),
`audio/src/lib.rs` (`VoiceChat::plan_aec`, the report), the backends
in `audio/src/native/` (`wasapi.rs`, `aaudio.rs` + `android.rs`,
`vpio.rs` + `avsession.rs`), `client/src/config.rs`
(`echo_cancellation`), `client/src/voice.rs` (the stats line),
`frontend/src/settingsui.rs` and `ui/slint/settings.slint` (the picker
and its status line).

## 11. Risks

| risk | retire by |
|---|---|
| an OEM render chain changes the sound when the category flips | §4.1 last paragraph; render stays `Other` if so |
| Communications routing surprises a user whose "Default Communications Device" is set to something odd | the settings tooltip names the device in use; `/audio` prints it |
| the effects manager reports AEC "present" but the OEM effect is a no-op | step 1 of §7 is the test, not the report |
| double NS (OEM + RNNoise) sounds worse on some laptop | D6; needs a recording to act |
| `windows` crate version drift between `wasapi`, `video` and the new helper | one version, 0.62, checked in `Cargo.lock` |

## 12. Decisions

`docs/DECISIONS.md` has one row per decision (`AEC E1` to `E16`) with
its status. The reasoning, as it was written on the day, is in
`docs/history/decisions-aec.md`.
