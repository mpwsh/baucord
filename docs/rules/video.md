# Rules: video

`crates/video`, `crates/client/src/screen.rs`, `camera.rs`. Design: ARCHITECTURE.md §7.3.

- **A decoder must not depend on `flush()`.** The client calls it before keyframes; MediaCodec ignores it on purpose, because it would drop the pictures in its pipeline. A keyframe resets the state by itself. `VideoDecoder::flush`
- **A decoded picture's size is bounded before anything is allocated.** The size comes from another person's stream. `max_pixels` in `video::codec`
- **swscale writes into a tight buffer only when the width is a multiple of 16.** Its SIMD writes whole blocks, past the row's end or short of it. Other widths go through the padded frame. `DIRECT_WIDTH_MULTIPLE`
- **A quantizer floor lasts the whole session.** FFmpeg 7.1 gives AMF and VideoToolbox no minimum for keyframes alone. Raise it only as far as the oversized frame needed, and ease it on measured keyframe room, not on a timer. `QP_FLOOR_FIRST`
- **AMF returns nothing from a receive without a new frame.** `drain()` cannot release its last frame, so the first still tick encodes it again. `drain_before_submit`
- **Phone pictures are 640x480 and upright when they leave the camera.** The wire has no rotation. `video::upright`, `PHONE_SHORT_SIDE`
- **The free part of a platform codec goes in a module of its own, with host tests.** It is the only part that runs off the phone. `video::yuv`, `video::held`, `video::annexb`, `video::upright`
- **One summary line per stream every 5 s; no line per frame.** A timing warning on a slow machine was 60 lines a second. A new measurement goes into those lines, a new line only on a change of state. `client::viewlog`
- **A viewer goes unseen only on the system's word.** macOS and Windows say when a window is covered, minimized or back. Asking again as frames arrive caught a window still on its way back, and the stream stopped with no event left to start it. A closed viewer says nothing more. `Sight`, `Known`
