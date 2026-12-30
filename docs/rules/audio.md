# Rules: audio

`crates/audio`, `crates/client/src/voice.rs`. Design: AEC-SPEC.md, ARCHITECTURE.md §7.3.

- **Which streams are open is decided in one function.** A new rule is a branch in `VoiceChat::decide` and a scenario in `supervision_tests.rs`, run on the stand-in machine (`fake.rs`). The fake must behave as the streams do where the engine relies on it. `VoiceChat::decide`, `plan_and_open`, `apply_sides`
- **A platform difference in a decision is a `Traits` field, never a `cfg`.** A `cfg` branch cannot be tested on another host. `Traits::HOST`
- **The microphone opens in a voice room only, on every platform.** The system shows an open microphone, and an open stream wakes the machine about a hundred times a second. The lobby and the AFK room are not voice rooms. A phone also closes or mutes it while muted. What needs it elsewhere (the Audio section's meter, the microphone test) must count in `voice_room_wanted`. `VoiceChat::capture_wanted`, `sync_voice_room`
- **An engine survives a side that did not open.** Keep it on `NoMicrophone`, or a missing microphone silences playback too. `service()` retries the closed side, from 2 s up to a minute apart. `StartOutcome`, `input_pending`, `output_pending`, `RETRY_MAX`
- **Voice packets never pass through the voice thread.** They go between the network thread and the engine, so a busy loop cannot delay sound. A new per-packet duty belongs in one of those two. `VoiceLink`
- **An audio worker waits on its device's latch, never on a short timer.** Its owner rings the latch to stop it at once. `latch::Wait::wait`, `LATCH_SAFETY_WAIT`, `stop_ring`
- **The output worker rests when nothing is to be played.** Whatever queues new sound must wake it. `AdaptiveJitterBuffer::is_quiet`, `Ring::ring_if_resting`, `RESTING_WAIT`
- **The playback cushion is sized from the device's callback, never a fixed number of ms.** 20 ms is two periods on a desktop and half of one Android callback. The sign of a wrong one is `Underruns` climbing about once per callback with `Lost 0`. `output::Cushion`
- **A watched stream has no worker.** The decoder writes the ring and the callback reads it through the pacer. `stream::pace::Pacing::own_output`
- **On a phone's call path, whatever sounds with the call goes into the voice output's mix.** A second output is media: the wrong volume, the wrong route and outside the echo canceller. Deafen and the voice volume leave the stream alone. `stream::mix`
- **An echo canceller is verified on the stream we opened.** The device saying it has one proves nothing: a low-latency Android stream skips every effect. `AcousticEchoCanceler.getEnabled`, `AecReport`
- **Windows' "Default" is one answer.** It is the Communications device unless echo cancellation is Off, for the decision, both streams and the watcher. Never resolve it per call site. `communications_default`
- **Never open a stream on a device fetched by the Communications role.** Windows then lowers every other app. Open it by its id, and ask not to duck on every stream. Windows 10 cannot be asked. `stream_device`, `ask_not_to_duck`
- **Windows opens the native WASAPI streams first.** cpal is the fallback only: asked first, its failure kept the native path from being tried. `native/wasapi.rs`
