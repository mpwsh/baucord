//! Headless encode→decode integration test with synthetic frames.
//!
//! Runs without a display or capture permission, so it works in CI.
//! Skips (with a message) if no H.264 encoder is available in the local
//! `FFmpeg` build.

use video::codec::{FfmpegDecoder, FfmpegEncoder, KEYFRAME_INTERVAL_MS};
use video::{Frame, PixelFormat, Quality, VideoDecoder, VideoEncoder};

/// Synthetic RGBA frame: gradient background + a moving white square, so
/// the encoder has real motion to chew on.
fn synth_frame(w: u32, h: u32, i: u64, timestamp_ms: u64) -> Frame {
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            data[o] = (x * 255 / w) as u8;
            data[o + 1] = (y * 255 / h) as u8;
            data[o + 2] = 128;
            data[o + 3] = 255;
        }
    }
    // Moving 64×64 white square
    let bx = ((i * 8) % (u64::from(w) - 64)) as u32;
    let by = ((i * 5) % (u64::from(h) - 64)) as u32;
    for y in by..by + 64 {
        for x in bx..bx + 64 {
            let o = ((y * w + x) * 4) as usize;
            data[o..o + 3].copy_from_slice(&[255, 255, 255]);
        }
    }
    Frame {
        data,
        width: w,
        height: h,
        timestamp_ms,
        format: PixelFormat::Rgba,
    }
}

fn solid_frame(w: u32, h: u32, rgb: [u8; 3], timestamp_ms: u64) -> Frame {
    let mut data = vec![255u8; (w * h * 4) as usize];
    for px in data.as_chunks_mut::<4>().0 {
        px[0] = rgb[0];
        px[1] = rgb[1];
        px[2] = rgb[2];
    }
    Frame {
        data,
        width: w,
        height: h,
        timestamp_ms,
        format: PixelFormat::Rgba,
    }
}

#[test]
fn synthetic_roundtrip() {
    let quality = Quality::HD30;
    let mut encoder = match FfmpegEncoder::new(quality) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("SKIP: no usable H.264 encoder in this environment: {e}");
            return;
        }
    };
    let mut decoder = FfmpegDecoder::new().expect("decoder init");

    // ── Phase 1: 90 frames of 1920×1200 (16:10) at ~30fps ──────────
    // Must encode as 1152×720 (aspect-preserving fit into 1280×720).
    let mut aus = 0usize;
    let mut keyframes = 0usize;
    let mut decoded = 0usize;
    for i in 0..90u64 {
        let frame = synth_frame(1920, 1200, i, i * 33);
        for ef in encoder.encode(&frame).expect("encode") {
            assert!(!ef.data.is_empty(), "encoder must never emit empty AUs");
            // The app's chunked transport can't carry frames past
            // 255 × 1080 B; the VBV cap must keep every AU under it.
            assert!(
                ef.data.len() <= 255 * 1_080,
                "AU of {} bytes exceeds the transport per-frame limit",
                ef.data.len()
            );
            assert_eq!(
                (ef.width, ef.height),
                (1152, 720),
                "1920x1200 @ HD30 must fit to 1152x720"
            );
            if ef.is_keyframe {
                keyframes += 1;
            }
            aus += 1;
            if let Some(d) = decoder.decode(&ef).expect("decode") {
                assert_eq!((d.width, d.height), (1152, 720));
                decoded += 1;
                video::pool::recycle(d.data);
            }
        }
    }
    assert!(aus >= 85, "expected ~90 AUs, got {aus}");
    assert!(decoded >= 85, "expected ~90 decoded frames, got {decoded}");
    // 90 frames × 33ms ≈ 3s of capture time → IDR at t=0 and t≈2s.
    // Allow codec-inserted extras (scene cuts) but require the cadence.
    let expected_min = 1 + (89 * 33) / KEYFRAME_INTERVAL_MS;
    assert!(
        keyframes as u64 >= expected_min && keyframes <= 8,
        "keyframe cadence off: {keyframes} keyframes over ~3s"
    );

    // ── Phase 2: force_keyframe() produces an immediate keyframe ────
    encoder.force_keyframe();
    let frame = synth_frame(1920, 1200, 90, 90 * 33);
    let forced = encoder.encode(&frame).expect("encode");
    assert!(!forced.is_empty());
    assert!(
        forced[0].is_keyframe,
        "force_keyframe must yield a keyframe on the next encode"
    );

    // ── Phase 3: mid-stream source resolution change ────────────────
    // 800×600 fits inside the bound untouched; the decoder must follow
    // without any flush() choreography.
    let mut saw_new_dims = false;
    for i in 91..111u64 {
        let frame = synth_frame(800, 600, i, i * 33);
        for ef in encoder.encode(&frame).expect("encode") {
            assert_eq!((ef.width, ef.height), (800, 600));
            if let Some(d) = decoder.decode(&ef).expect("decode after resize") {
                assert_eq!((d.width, d.height), (800, 600));
                saw_new_dims = true;
                video::pool::recycle(d.data);
            }
        }
    }
    assert!(
        saw_new_dims,
        "decoder never produced frames at the new size"
    );

    // ── Phase 4: colorspace sanity ──────────────────────────────────
    // Encode solid mid-tones and verify they roundtrip close to the
    // original. Catches gross colorspace/range mistakes (601-vs-709 skew
    // shows up as ~10–25 unit channel errors on saturated mid-tones;
    // range mismatch shows up as crushed blacks / gray whites).
    let mut enc2 = FfmpegEncoder::new(quality).expect("encoder 2");
    let mut dec2 = FfmpegDecoder::new().expect("decoder 2");
    for (i, rgb) in [
        [200u8, 60, 60],
        [60, 200, 60],
        [60, 60, 200],
        [235, 235, 235],
    ]
    .iter()
    .enumerate()
    {
        // A few identical frames each so quantization settles.
        let mut last: Option<Vec<u8>> = None;
        for j in 0..5u64 {
            let ts = (i as u64 * 5 + j) * 33;
            let f = solid_frame(640, 360, *rgb, ts);
            for ef in enc2.encode(&f).expect("encode solid") {
                if let Some(d) = dec2.decode(&ef).expect("decode solid") {
                    last = Some(d.data);
                }
            }
        }
        let data = last.expect("decoded at least one solid frame");
        let center = ((180 * 640 + 320) * 4) as usize;
        for c in 0..3 {
            let got = i32::from(data[center + c]);
            let want = i32::from(rgb[c]);
            assert!(
                (got - want).abs() <= 12,
                "channel {c} drifted: encoded {want}, decoded {got} (colorspace/range bug?)"
            );
        }
    }
}

/// Decoded pictures are tight RGBA whatever the width, every pixel
/// written, the right edge included: a width that is a multiple of 16 is
/// converted straight into the pooled buffer, others (a 1366-wide laptop
/// screen, a portrait window) through a padded frame first (review
/// P1-11, `codec::DIRECT_WIDTH_MULTIPLE`). Decoded buffers go back to the
/// pool between sizes, so a pixel left unwritten would show an older
/// picture's bytes.
#[test]
fn every_width_decodes_to_a_whole_tight_picture() {
    let rgb = [60u8, 200, 60];
    for (w, h) in [(1360u32, 768u32), (1366, 768), (404, 720), (1360, 768)] {
        let mut encoder = match FfmpegEncoder::new(Quality::FHD30) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("SKIP: no usable H.264 encoder in this environment: {e}");
                return;
            }
        };
        let mut decoder = FfmpegDecoder::new().expect("decoder init");
        let mut last = None;
        for j in 0..5u64 {
            for ef in encoder
                .encode(&solid_frame(w, h, rgb, j * 33))
                .expect("encode")
            {
                assert_eq!((ef.width, ef.height), (w, h));
                if let Some(d) = decoder.decode(&ef).expect("decode")
                    && let Some(old) = last.replace(d.data)
                {
                    video::pool::recycle(old);
                }
            }
        }
        let data = last.expect("decoded at least one frame");
        assert_eq!(data.len(), (w * h * 4) as usize, "{w}x{h}: tight RGBA");
        for row in [0, h / 2, h - 1] {
            for col in [0, w / 2, w - 8, w - 2, w - 1] {
                let o = ((row * w + col) * 4) as usize;
                for c in 0..3 {
                    let (got, want) = (i32::from(data[o + c]), i32::from(rgb[c]));
                    assert!(
                        (got - want).abs() <= 12,
                        "{w}x{h} pixel ({col}, {row}) channel {c}: {got}, want {want}"
                    );
                }
            }
        }
        video::pool::recycle(data);
    }
}

/// A still screen makes no `encode` calls, so `drain` is how what a
/// hardware encoder still holds gets out. Whatever this
/// machine's encoder is, the frames it reports in flight are exactly
/// those submitted and not yet handed out, and a drain hands out no
/// more than those.
#[test]
fn frames_in_flight_and_drain_agree() {
    let mut encoder = match FfmpegEncoder::new(Quality::HD30) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("SKIP: no usable H.264 encoder in this environment: {e}");
            return;
        }
    };
    let (mut sent, mut out) = (0usize, 0usize);
    for i in 0..10u64 {
        out += encoder
            .encode(&synth_frame(640, 360, i, i * 33))
            .expect("encode")
            .len();
        sent += 1;
        assert_eq!(encoder.frames_in_flight(), sent - out);
    }
    let drained = encoder.drain().expect("drain").len();
    assert!(drained <= sent - out);
    out += drained;
    assert_eq!(encoder.frames_in_flight(), sent - out);
    assert!(
        encoder.encoder_name() == "h264_amf" || !encoder.output_needs_input(),
        "only AMF keeps its output until the next frame"
    );
}

/// A still screen's refreshes stay out of the keyframe cadence: ten seconds of once-a-second repeats bring no keyframe, a
/// forced one still comes at once, and the cadence carries on where it
/// was when the picture moves again. The same ten seconds through
/// `encode` are a keyframe every [`KEYFRAME_INTERVAL_MS`], as before.
#[test]
fn a_still_picture_gets_no_keyframes_until_someone_asks() {
    let open = || match FfmpegEncoder::new(Quality::HD30) {
        Ok(e) => Some(e),
        Err(e) => {
            eprintln!("SKIP: no usable H.264 encoder in this environment: {e}");
            None
        }
    };
    let Some(mut encoder) = open() else { return };
    if !encoder.supports_forced_keyframes() || encoder.output_needs_input() {
        eprintln!(
            "SKIP: {} keeps its own keyframe period",
            encoder.encoder_name()
        );
        return;
    }
    let keyframes = |aus: Vec<video::EncodedFrame>| aus.iter().filter(|f| f.is_keyframe).count();

    // Half a second of motion, opening with the session's keyframe.
    let mut seen = 0;
    for i in 0..15u64 {
        seen += keyframes(
            encoder
                .encode(&synth_frame(640, 360, i, i * 33))
                .expect("encode"),
        );
    }
    seen += keyframes(encoder.drain().expect("drain"));
    assert_eq!(seen, 1, "the session's first frame");

    // Ten seconds still.
    let mut still = 0;
    for second in 1..=10u64 {
        let frame = synth_frame(640, 360, 14, 462 + second * 1000);
        still += keyframes(encoder.encode_repeat(&frame).expect("encode"));
    }
    still += keyframes(encoder.drain().expect("drain"));
    assert_eq!(still, 0, "an unchanged picture needs no keyframe");

    // A viewer asks: the next refresh is one.
    encoder.force_keyframe();
    let frame = synth_frame(640, 360, 14, 11_462);
    let mut forced = keyframes(encoder.encode_repeat(&frame).expect("encode"));
    forced += keyframes(encoder.drain().expect("drain"));
    assert_eq!(forced, 1, "a forced keyframe does not wait");

    // Motion again: the next keyframe is one interval of motion later.
    let mut first_keyframe_at = None;
    for i in 0..90u64 {
        let ts = 11_462 + (i + 1) * 33;
        let mut n = keyframes(
            encoder
                .encode(&synth_frame(640, 360, 15 + i, ts))
                .expect("encode"),
        );
        n += keyframes(encoder.drain().expect("drain"));
        if n > 0 && first_keyframe_at.is_none() {
            first_keyframe_at = Some(ts - 11_462);
        }
    }
    let at = first_keyframe_at.expect("the cadence carries on");
    assert!(
        (KEYFRAME_INTERVAL_MS..KEYFRAME_INTERVAL_MS + 100).contains(&at),
        "next keyframe {at} ms into the motion"
    );

    // The same still stretch through `encode`: the old cadence.
    let Some(mut encoder) = open() else { return };
    let mut plain = keyframes(
        encoder
            .encode(&synth_frame(640, 360, 0, 0))
            .expect("encode"),
    );
    for second in 1..=10u64 {
        let frame = synth_frame(640, 360, 0, second * 1000);
        plain += keyframes(encoder.encode(&frame).expect("encode"));
    }
    plain += keyframes(encoder.drain().expect("drain"));
    assert_eq!(plain, 6, "0, 2, 4, 6, 8 and 10 s");
}

/// What iOS's decoder receives (IOS-SPEC.md D30): the real encoder's
/// access units, re-framed by `annexb::split` into parameter sets plus
/// length-prefixed NAL units. Rebuilt into Annex-B and decoded, they must
/// give the same pictures as the originals — so the re-framing loses and
/// adds nothing, on this machine's actual encoder output.
#[test]
fn avcc_reframing_keeps_every_picture() {
    use video::annexb;

    let mut encoder = match FfmpegEncoder::new(Quality::HD30) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("SKIP: no usable H.264 encoder in this environment: {e}");
            return;
        }
    };
    let mut direct = FfmpegDecoder::new().expect("decoder init");
    let mut reframed = FfmpegDecoder::new().expect("decoder init");
    let (mut keyframes, mut compared) = (0, 0);
    for i in 0..75u64 {
        let frame = synth_frame(1280, 720, i, i * 33);
        for ef in encoder.encode(&frame).expect("encode") {
            let split = annexb::split(&ef.data, Vec::new());
            if ef.is_keyframe {
                keyframes += 1;
                assert!(
                    !split.sps.is_empty() && !split.pps.is_empty(),
                    "keyframe without in-band SPS/PPS: {}",
                    video::describe_annexb_nals(&ef.data)
                );
            }
            assert!(
                !split.avcc.is_empty(),
                "an access unit with no picture data"
            );

            // AVCC back to Annex-B: parameter sets, then each
            // length-prefixed unit behind a start code.
            let mut rebuilt = Vec::new();
            for unit in split.sps.iter().chain(&split.pps) {
                rebuilt.extend_from_slice(&[0, 0, 0, 1]);
                rebuilt.extend_from_slice(unit);
            }
            let mut rest = split.avcc.as_slice();
            while !rest.is_empty() {
                let (len, tail) = rest.split_at(annexb::AVCC_LENGTH_BYTES);
                let len = u32::from_be_bytes(len.try_into().unwrap()) as usize;
                assert!(len > 0 && len <= tail.len(), "bad length prefix {len}");
                rebuilt.extend_from_slice(&[0, 0, 0, 1]);
                rebuilt.extend_from_slice(&tail[..len]);
                rest = &tail[len..];
            }
            let again = video::EncodedFrame {
                data: rebuilt,
                timestamp_ms: ef.timestamp_ms,
                is_keyframe: ef.is_keyframe,
                width: ef.width,
                height: ef.height,
            };
            let a = direct.decode(&ef).expect("decode original");
            let b = reframed.decode(&again).expect("decode re-framed");
            match (a, b) {
                (Some(a), Some(b)) => {
                    assert_eq!((a.width, a.height), (b.width, b.height));
                    assert!(a.data == b.data, "frame {i}: pictures differ");
                    compared += 1;
                }
                (None, None) => {}
                _ => panic!("frame {i}: one decoder produced a picture, the other not"),
            }
        }
    }
    assert!(keyframes >= 1, "no keyframe in 75 frames");
    assert!(compared >= 70, "only {compared} pictures compared");
}

/// A frame too large to send raises a quantizer floor that the next
/// session opens with (`qmin`), and the encoder honours it from the
/// first frame: the remedy for AMF's oversized first-frame IDRs
/// (`codec::QP_FLOOR_FIRST`), checked on whichever encoder this machine has
/// (libx264 in CI). Content the rate control would spend freely on —
/// here a gradient, which it encodes at a low QP — comes out far
/// smaller under the floor. (Content already at a high QP is not
/// changed: the floor only bounds the top quality.)
#[test]
fn a_quantizer_floor_shrinks_the_first_keyframe() {
    let quality = Quality::HD30;
    let mut plain = match FfmpegEncoder::new(quality) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("SKIP: no usable H.264 encoder in this environment: {e}");
            return;
        }
    };
    let (w, h) = (quality.width(), quality.height());
    let first_keyframe = |enc: &mut FfmpegEncoder| -> usize {
        for i in 0..10u32 {
            let out = enc
                .encode(&synth_frame(w, h, u64::from(i), u64::from(i) * 33))
                .expect("encode");
            if let Some(k) = out.iter().find(|f| f.is_keyframe) {
                return k.data.len();
            }
        }
        panic!("no keyframe in 10 frames");
    };
    let unbounded = first_keyframe(&mut plain);

    let mut floored = FfmpegEncoder::new(quality).expect("second encoder");
    assert_eq!(floored.qp_floor(), None);
    let mut floor = None;
    // Frames twice the protocol's limit (255 × 1080 B) push it up.
    while let Some(q) = floored.frame_too_large(2 * 275_400, 275_400) {
        floor = Some(q);
    }
    assert_eq!(floor, Some(36), "steps up to the highest floor, then stops");
    assert_eq!(floored.qp_floor(), Some(36));
    let bounded = first_keyframe(&mut floored);
    eprintln!("keyframe: {unbounded} bytes, {bounded} at QP ≥ 36");
    assert!(
        bounded * 2 < unbounded,
        "QP ≥ 36 keyframe {bounded} bytes, unbounded {unbounded}"
    );
}

/// An SPS the sharer wrote by hand: the fields before the picture size
/// copied from a real encoder's, the size replaced, the rest copied.
mod sps {
    /// `start code + NAL unit` of each unit in `au`, without the start
    /// codes' leading zero.
    fn units(au: &[u8]) -> Vec<&[u8]> {
        let starts: Vec<usize> = (0..au.len().saturating_sub(3))
            .filter(|&i| au[i..i + 3] == [0, 0, 1])
            .collect();
        starts
            .iter()
            .enumerate()
            .map(|(n, &start)| &au[start + 3..starts.get(n + 1).copied().unwrap_or(au.len())])
            .collect()
    }

    /// A NAL unit's payload as bits, emulation prevention removed.
    struct Bits {
        bits: Vec<bool>,
        at: usize,
    }

    impl Bits {
        fn of(unit: &[u8]) -> Self {
            let mut zeros = 0;
            let mut bits = Vec::new();
            for &byte in unit {
                if zeros >= 2 && byte == 3 {
                    zeros = 0;
                    continue;
                }
                zeros = if byte == 0 { zeros + 1 } else { 0 };
                bits.extend((0..8).rev().map(|i| byte >> i & 1 == 1));
            }
            Self { bits, at: 0 }
        }

        fn take(&mut self, n: usize) -> u32 {
            let v = self.bits[self.at..self.at + n]
                .iter()
                .fold(0, |v, &b| v << 1 | u32::from(b));
            self.at += n;
            v
        }

        fn ue(&mut self) -> u32 {
            let mut zeros = 0;
            while self.take(1) == 0 {
                zeros += 1;
            }
            (1 << zeros) - 1 + self.take(zeros)
        }
    }

    fn put_ue(out: &mut Vec<bool>, v: u32) {
        let width = 32 - (v + 1).leading_zeros();
        out.extend((1..width).map(|_| false));
        out.extend((0..width).rev().map(|i| (v + 1) >> i & 1 == 1));
    }

    /// `au` with its SPS claiming `width × height`, both multiples of 16.
    pub fn claim_size(au: &[u8], width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for unit in units(au) {
            out.extend_from_slice(&[0, 0, 0, 1]);
            if unit[0] & 0x1f != 7 {
                out.extend_from_slice(unit);
                continue;
            }
            let mut sps = Bits::of(unit);
            sps.take(8); // NAL header
            let profile = sps.take(8);
            sps.take(16); // constraint flags, level
            sps.ue(); // id
            if [100, 110, 122, 244].contains(&profile) {
                assert_eq!(sps.ue(), 1, "4:2:0");
                sps.ue(); // luma bit depth
                sps.ue(); // chroma bit depth
                sps.take(1); // transform bypass
                assert_eq!(sps.take(1), 0, "no scaling matrix");
            }
            sps.ue(); // log2_max_frame_num
            match sps.ue() {
                0 => {
                    sps.ue();
                }
                2 => {}
                other => panic!("picture order count type {other}"),
            }
            sps.ue(); // reference frames
            sps.take(1); // gaps allowed
            let mut bits = sps.bits[..sps.at].to_vec();
            sps.ue();
            sps.ue();
            put_ue(&mut bits, width / 16 - 1);
            put_ue(&mut bits, height / 16 - 1);
            bits.extend_from_slice(&sps.bits[sps.at..]);
            bits.resize(bits.len().next_multiple_of(8), false);
            let mut zeros = 0;
            for byte in bits.chunks(8) {
                let byte = byte.iter().fold(0u8, |v, &b| v << 1 | u8::from(b));
                if zeros >= 2 && byte <= 3 {
                    out.push(3);
                    zeros = 0;
                }
                zeros = if byte == 0 { zeros + 1 } else { 0 };
                out.push(byte);
            }
        }
        out
    }
}

/// The picture's size comes from the stream, not from the header the wire
/// checks: a small frame whose SPS claims a huge picture is an error from
/// `decode`, whichever of the two bounds it meets (`max_pixels`, the
/// side), and the decoder goes on with the next good keyframe.
#[test]
fn a_picture_larger_than_the_limit_is_refused() {
    let mut encoder = match FfmpegEncoder::new(Quality::HD30) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("SKIP: no usable H.264 encoder in this environment: {e}");
            return;
        }
    };
    // Mid-grey, no picture cropping (both sides multiples of 16).
    let mut aus = encoder
        .encode(&solid_frame(640, 352, [90, 90, 90], 0))
        .expect("encode");
    aus.extend(encoder.drain().expect("drain"));
    let good = aus.into_iter().next().expect("the session's keyframe");
    assert!(good.is_keyframe);
    let claiming = |w: u32, h: u32| video::EncodedFrame {
        data: sps::claim_size(&good.data, w, h),
        timestamp_ms: good.timestamp_ms,
        is_keyframe: true,
        width: good.width,
        height: good.height,
    };

    let mut decoder = FfmpegDecoder::new().expect("decoder init");
    // The patched SPS is one the decoder reads: a size within the limit
    // comes out as claimed (the macroblocks the frame lacks concealed).
    let d = decoder
        .decode(&claiming(1280, 720))
        .expect("a claim within the limit")
        .expect("a picture");
    assert_eq!((d.width, d.height), (1280, 720));

    // Over `max_pixels` FFmpeg refuses the packet, before it allocates a
    // picture; an option set after the open would leave these to the side
    // check, with the picture already made. Under it, the side check.
    for (w, h, by_ffmpeg) in [
        (8192, 8192, true),
        (4112, 4096, true),
        (16_384, 256, false),
        (256, 16_384, false),
    ] {
        let frame = claiming(w, h);
        assert!(frame.data.len() < good.data.len() + 16, "a small frame");
        decoder.flush();
        match decoder.decode(&frame).map(|_| ()) {
            Err(video::CodecError::Decode(_)) if by_ffmpeg => {}
            Err(video::CodecError::TooLarge { .. }) if !by_ffmpeg => {}
            other => panic!("{w}x{h}: {other:?}"),
        }
        decoder.flush();
        let d = decoder
            .decode(&good)
            .expect("a good keyframe after a refused one")
            .expect("a picture");
        assert_eq!((d.width, d.height), (640, 352));
    }
}

/// The largest picture the wire lets a sharer announce still decodes. No
/// `Quality` encodes that wide, so the stream comes from x264 directly.
#[test]
fn a_4096_wide_stream_still_decodes() {
    use ffmpeg_next as ffmpeg;

    for (w, h) in [(4096u32, 2160u32), (4096, 4096)] {
        ffmpeg::init().expect("ffmpeg init");
        let Some(x264) = ffmpeg::encoder::find_by_name("libx264") else {
            eprintln!("SKIP: no libx264 in this environment");
            return;
        };
        let mut ctx = ffmpeg::codec::context::Context::new_with_codec(x264)
            .encoder()
            .video()
            .expect("encoder context");
        ctx.set_width(w);
        ctx.set_height(h);
        ctx.set_format(ffmpeg::format::Pixel::YUV420P);
        ctx.set_time_base(ffmpeg::Rational(1, 1000));
        let mut opts = ffmpeg::Dictionary::new();
        opts.set("preset", "ultrafast");
        opts.set("tune", "zerolatency");
        let mut encoder = ctx.open_with(opts).expect("open x264");
        let mut frame = ffmpeg::frame::Video::new(ffmpeg::format::Pixel::YUV420P, w, h);
        for plane in 0..3 {
            frame.data_mut(plane).fill(126);
        }
        frame.set_pts(Some(0));
        encoder.send_frame(&frame).expect("encode");
        let mut packet = ffmpeg::Packet::empty();
        encoder.receive_packet(&mut packet).expect("a keyframe");

        let mut decoder = FfmpegDecoder::new().expect("decoder init");
        let d = decoder
            .decode(&video::EncodedFrame {
                data: packet.data().expect("data").to_vec(),
                timestamp_ms: 0,
                is_keyframe: true,
                width: w,
                height: h,
            })
            .expect("decode")
            .expect("a picture");
        assert_eq!((d.width, d.height), (w, h));
        assert_eq!(d.data.len(), (w * h * 4) as usize);
    }
}
