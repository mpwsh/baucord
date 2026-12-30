//! What a phone's camera path does to a picture before it is encoded,
//! apart from the phone so that it is tested everywhere: turning it the
//! way up it is seen, writing it in the encoder's own layout, and
//! keeping to the rate asked.
//!
//! A phone's camera is a small sideways desktop one: its sensor is
//! mounted along the long side, and the phone is held either way. The
//! frames are turned here, before the encoder, so that nobody who
//! receives them has to know how the phone was held.

use std::time::{Duration, Instant};

use crate::yuv::Yuv420Layout;
use crate::Frame;

/// The frame rate a phone sends at most: smooth enough for a face, and
/// a fifth less for the encoder than a webcam's thirty.
pub const PHONE_FPS: u32 = 24;

/// A turn clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Turn {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl Turn {
    /// The nearest quarter to `degrees` clockwise, any multiple of a
    /// full turn away.
    #[must_use]
    pub const fn from_degrees(degrees: i32) -> Self {
        match (degrees.rem_euclid(360) + 45) / 90 {
            1 => Self::Quarter,
            2 => Self::Half,
            3 => Self::ThreeQuarters,
            _ => Self::None,
        }
    }

    /// How a camera's picture turns to be upright on a screen turned
    /// `display` degrees from its natural way up. `sensor` is how far
    /// the camera is mounted from it. A front camera looks back at the
    /// person, so the screen's turn adds instead of taking away.
    #[must_use]
    pub const fn for_camera(sensor: i32, display: i32, front: bool) -> Self {
        Self::from_degrees(if front {
            sensor + display
        } else {
            sensor - display
        })
    }

    /// The size of a `width × height` picture once turned.
    #[must_use]
    pub const fn size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::None | Self::Half => (width, height),
            Self::Quarter | Self::ThreeQuarters => (height, width),
        }
    }
}

/// `src` (packed RGBA or BGRA, `width` pixels a row) turned into `out`,
/// which is sized to it.
///
/// # Errors
/// `src` is not whole rows of `width` pixels.
pub fn turn_into(src: &[u8], width: u32, turn: Turn, out: &mut Vec<u8>) -> Result<(), String> {
    let (pixels, rest) = src.as_chunks::<4>();
    let w = width as usize;
    if w == 0 || !rest.is_empty() || !pixels.len().is_multiple_of(w) {
        return Err(format!("{} bytes are not rows of {width}", src.len()));
    }
    let h = pixels.len() / w;
    out.resize(src.len(), 0);
    let to = out.as_chunks_mut::<4>().0;
    match turn {
        Turn::None => to.copy_from_slice(pixels),
        Turn::Half => {
            for (d, s) in to.iter_mut().zip(pixels.iter().rev()) {
                *d = *s;
            }
        }
        // Written row by row; each row reads up (or down) one column.
        Turn::Quarter => {
            for (x, row) in to.chunks_exact_mut(h).enumerate() {
                for (y, d) in row.iter_mut().rev().enumerate() {
                    *d = pixels[y * w + x];
                }
            }
        }
        Turn::ThreeQuarters => {
            for (row, x) in to.chunks_exact_mut(h).zip((0..w).rev()) {
                for (y, d) in row.iter_mut().enumerate() {
                    *d = pixels[y * w + x];
                }
            }
        }
    }
    Ok(())
}

/// `src` (packed, four bytes a pixel) shrunk into `out` until its short
/// side is `short`, its shape kept and both sides even; the size it came
/// to. `None`, with `out` as it was, when it is no larger: the encoder
/// takes it as it is. For a call that steps down while the camera stays
/// open at its own size. Each pixel is blended from the four around its
/// place, enough for the halves and two thirds asked of it.
///
/// # Errors
/// `src` is smaller than its size says.
pub fn shrink_into(
    src: &[u8],
    (width, height): (u32, u32),
    short: u32,
    out: &mut Vec<u8>,
) -> Result<Option<(u32, u32)>, String> {
    let least = width.min(height);
    if short < 2 || least <= short {
        return Ok(None);
    }
    let (w, h) = (width as usize, height as usize);
    let pixels = src.as_chunks::<4>().0;
    if pixels.len() < w * h {
        return Err(format!("{} bytes for a {w}x{h} picture", src.len()));
    }
    let to = |side: u32| side * short / least / 2 * 2;
    let size = (to(width), to(height));
    // Where each of `n` output pixels falls among `from`: the first of
    // its two neighbours, and how far to the second, of 256.
    let places = |n: u32, from: usize| -> Vec<(usize, u32)> {
        (0..n as usize)
            .map(|i| {
                let at = ((2 * i + 1) * from * 128 / n as usize).saturating_sub(128);
                (
                    (at / 256).min(from - 2),
                    if at / 256 > from - 2 {
                        256
                    } else {
                        (at % 256) as u32
                    },
                )
            })
            .collect()
    };
    let (columns, rows) = (places(size.0, w), places(size.1, h));
    out.resize(columns.len() * rows.len() * 4, 0);
    for (row, &(y, fy)) in out.chunks_exact_mut(columns.len() * 4).zip(&rows) {
        let (top, bottom) = (&pixels[y * w..][..w], &pixels[(y + 1) * w..][..w]);
        for (d, &(x, fx)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
            for (c, d) in d.iter_mut().enumerate() {
                let across = |row: &[[u8; 4]]| {
                    u32::from(row[x][c]) * (256 - fx) + u32::from(row[x + 1][c]) * fx
                };
                *d = ((across(top) * (256 - fy) + across(bottom) * fy + 32_768) >> 16) as u8;
            }
        }
    }
    Ok(Some(size))
}

/// The size of a phone's pictures as `quality` sends them: the camera's
/// own, or smaller once viewers lose packets.
#[derive(Default)]
pub struct Fit {
    smaller: Option<Frame>,
}

impl Fit {
    /// `frame`, or a smaller copy whose short side is `short`.
    ///
    /// # Errors
    /// The frame's bytes are fewer than its size says.
    pub fn fit<'a>(&'a mut self, frame: &'a Frame, short: u32) -> Result<&'a Frame, String> {
        let mut data = self.smaller.take().map(|f| f.data).unwrap_or_default();
        let size = shrink_into(&frame.data, (frame.width, frame.height), short, &mut data)?;
        Ok(match size {
            None => frame,
            Some((width, height)) => self.smaller.insert(Frame {
                data,
                width,
                height,
                timestamp_ms: frame.timestamp_ms,
                format: frame.format,
            }),
        })
    }
}

/// Packed RGBA as BT.709 limited-range 4:2:0 in an encoder's buffer,
/// laid out as `layout` says: what [`crate::yuv::to_rgba_into`] reads,
/// the other way. A chroma sample is the mean of its four pixels.
///
/// # Errors
/// `src` is smaller than the layout's picture, or `out` than its planes,
/// or the picture has an odd side.
pub fn rgba_to_yuv_into(src: &[u8], layout: &Yuv420Layout, out: &mut [u8]) -> Result<(), String> {
    let (w, h) = (layout.width as usize, layout.height as usize);
    if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 || layout.step != 1 {
        return Err(format!("{w}x{h} is not a size to encode"));
    }
    let pixels = src.as_chunks::<4>().0;
    if pixels.len() < w * h {
        return Err(format!("{} bytes for a {w}x{h} picture", src.len()));
    }
    let need = layout.required_len();
    if out.len() < need {
        return Err(format!("{} bytes where {need} are needed", out.len()));
    }
    // Q16. The luma weights add up to 219/255, the chroma ones to 0.
    let luma = |[r, g, b, _]: [u8; 4]| {
        ((11_966 * u32::from(r) + 40_254 * u32::from(g) + 4_064 * u32::from(b) + 32_768) >> 16)
            as u8
            + 16
    };
    // Of the four pixels' sums, so two bits more.
    let chroma = |r: i32, g: i32, b: i32| {
        let u = (-6_596 * r - 22_189 * g + 28_785 * b + (128 << 18) + (1 << 17)) >> 18;
        let v = (28_785 * r - 26_145 * g - 2_640 * b + (128 << 18) + (1 << 17)) >> 18;
        (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
    };
    for (pair, rows) in pixels[..w * h].chunks_exact(w * 2).enumerate() {
        let (top, bottom) = rows.split_at(w);
        for (i, row) in [top, bottom].into_iter().enumerate() {
            let start = layout.y.offset + (pair * 2 + i) * layout.y.row_stride;
            for (d, px) in out[start..]
                .iter_mut()
                .step_by(layout.y.pixel_stride)
                .zip(row)
            {
                *d = luma(*px);
            }
        }
        let four = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
        for (x, (t, b)) in four.enumerate() {
            let sum = |c: usize| {
                [t[0], t[1], b[0], b[1]]
                    .iter()
                    .map(|px| i32::from(px[c]))
                    .sum()
            };
            let (u, v) = chroma(sum(0), sum(1), sum(2));
            out[layout.u.offset + pair * layout.u.row_stride + x * layout.u.pixel_stride] = u;
            out[layout.v.offset + pair * layout.v.row_stride + x * layout.v.pixel_stride] = v;
        }
    }
    Ok(())
}

/// The size to open a phone's camera at, of those it `offers`: the
/// smallest whose short side is at least `short`, else the largest.
/// Of two as large, the squarer one: it shows more in a square tile.
#[must_use]
pub fn pick_size(offers: &[(u32, u32)], short: u32) -> Option<(u32, u32)> {
    offers.iter().copied().min_by_key(|&(w, h)| {
        let (long, small) = (w.max(h), w.min(h));
        if small >= short {
            (false, small, long)
        } else {
            (true, u32::MAX - small, long)
        }
    })
}

/// The rates to ask of a phone's camera, of the `(least, most)` it
/// `offers`: the lowest that reaches [`PHONE_FPS`], and of those the one
/// that may fall nearest to 15, for a picture in a dark room.
#[must_use]
pub fn pick_rate(offers: &[(i32, i32)]) -> Option<(i32, i32)> {
    let wanted = PHONE_FPS as i32;
    offers.iter().copied().min_by_key(|&(least, most)| {
        let rate = if most >= wanted {
            most - wanted
        } else {
            1_000 + wanted - most
        };
        (rate, (least - 15).abs())
    })
}

/// Lets through [`PHONE_FPS`] pictures a second of a camera that gives
/// more. It counts from the pictures let through, not from a clock of
/// its own: no timer.
#[derive(Debug, Default)]
pub struct Pace {
    due: Option<Instant>,
}

impl Pace {
    /// Whether the picture that came at `now` is one to send.
    pub fn take(&mut self, now: Instant) -> bool {
        const STEP: Duration = Duration::from_micros(1_000_000 / PHONE_FPS as u64);
        // Cameras are early and late by a few milliseconds: one that
        // gives exactly the rate must not lose every other picture.
        const EARLY: Duration = Duration::from_millis(8);
        match self.due {
            Some(due) if now + EARLY < due => false,
            // Behind by more than a picture (a stall): start over
            // rather than let a burst through.
            Some(due) if now < due + STEP => {
                self.due = Some(due + STEP);
                true
            }
            _ => {
                self.due = Some(now + STEP);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yuv::{to_rgba_into, ColorSpec};

    /// 3×2, each pixel its own number.
    ///
    /// ```text
    /// 1 2 3
    /// 4 5 6
    /// ```
    fn picture() -> Vec<u8> {
        (1..=6u8).flat_map(|n| [n; 4]).collect()
    }

    fn turned(turn: Turn) -> Vec<u8> {
        let mut out = Vec::new();
        turn_into(&picture(), 3, turn, &mut out).unwrap();
        out.as_chunks::<4>().0.iter().map(|px| px[0]).collect()
    }

    #[test]
    fn a_picture_turns_clockwise() {
        assert_eq!(turned(Turn::None), [1, 2, 3, 4, 5, 6]);
        assert_eq!(turned(Turn::Quarter), [4, 1, 5, 2, 6, 3]);
        assert_eq!(turned(Turn::Half), [6, 5, 4, 3, 2, 1]);
        assert_eq!(turned(Turn::ThreeQuarters), [3, 6, 2, 5, 1, 4]);
    }

    #[test]
    fn a_turned_picture_has_its_sides_swapped() {
        assert_eq!(Turn::Quarter.size(640, 480), (480, 640));
        assert_eq!(Turn::ThreeQuarters.size(640, 480), (480, 640));
        assert_eq!(Turn::Half.size(640, 480), (640, 480));
    }

    #[test]
    fn a_buffer_that_is_not_whole_rows_is_refused() {
        assert!(turn_into(&[0; 20], 3, Turn::None, &mut Vec::new()).is_err());
        assert!(turn_into(&[0; 13], 3, Turn::None, &mut Vec::new()).is_err());
    }

    /// Android's usual mounting: 90° behind, 270° in front.
    #[test]
    fn both_cameras_are_upright_however_the_phone_is_held() {
        let back = |display| Turn::for_camera(90, display, false);
        let front = |display| Turn::for_camera(270, display, true);
        assert_eq!(back(0), Turn::Quarter);
        assert_eq!(front(0), Turn::ThreeQuarters);
        // Turned on its left side, both sensors lie as the screen does.
        assert_eq!(back(90), Turn::None);
        assert_eq!(front(90), Turn::None);
        assert_eq!(back(270), Turn::Half);
        assert_eq!(front(270), Turn::Half);
        assert_eq!(back(180), Turn::ThreeQuarters);
        assert_eq!(front(180), Turn::Quarter);
    }

    /// Every encoder layout, with padding: what is written reads back
    /// as what was given.
    #[test]
    fn colours_survive_the_encoders_layouts() {
        let colours = [
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [220, 40, 40, 255],
            [40, 200, 60, 255],
            [30, 60, 210, 255],
            [128, 128, 128, 255],
        ];
        for layout in [
            Yuv420Layout::semi_planar(8, 4, 8, 4),
            Yuv420Layout::semi_planar(8, 4, 16, 6),
            Yuv420Layout::planar(8, 4, 8, 4),
            Yuv420Layout::planar(8, 4, 32, 16),
        ] {
            for colour in colours {
                let src: Vec<u8> = std::iter::repeat_n(colour, 32).flatten().collect();
                let mut planes = vec![0u8; layout.required_len()];
                rgba_to_yuv_into(&src, &layout, &mut planes).unwrap();
                let mut back = vec![0u8; src.len()];
                to_rgba_into(&planes, &layout, ColorSpec::default(), &mut back, None).unwrap();
                for (got, want) in back.iter().zip(&src) {
                    assert!(got.abs_diff(*want) <= 3, "{colour:?} came back as {back:?}");
                }
            }
        }
    }

    #[test]
    fn a_picture_that_does_not_fit_is_refused() {
        let layout = Yuv420Layout::semi_planar(8, 4, 8, 4);
        assert!(rgba_to_yuv_into(&[0; 16], &layout, &mut [0; 48]).is_err());
        assert!(rgba_to_yuv_into(&[0; 128], &layout, &mut [0; 40]).is_err());
        let odd = Yuv420Layout::semi_planar(7, 4, 8, 4);
        assert!(rgba_to_yuv_into(&[0; 128], &odd, &mut [0; 48]).is_err());
    }

    #[test]
    fn the_smallest_size_that_is_tall_enough_is_opened() {
        let offers = [
            (4000, 3000),
            (1280, 720),
            (640, 480),
            (800, 480),
            (320, 240),
        ];
        assert_eq!(pick_size(&offers, 480), Some((640, 480)));
        assert_eq!(pick_size(&offers, 720), Some((1280, 720)));
        assert_eq!(pick_size(&[(320, 240), (352, 288)], 480), Some((352, 288)));
        assert_eq!(pick_size(&[], 480), None);
    }

    #[test]
    fn a_picture_shrinks_by_its_short_side_and_never_grows() {
        let grey = |w: u32, h: u32| vec![90u8; (w * h * 4) as usize];
        let mut out = Vec::new();
        for (from, short, to) in [
            ((720, 1280), 480, Some((480, 852))),
            ((1280, 720), 480, Some((852, 480))),
            ((960, 720), 480, Some((640, 480))),
            ((480, 640), 480, None),
            ((480, 640), 720, None),
        ] {
            let size = shrink_into(&grey(from.0, from.1), from, short, &mut out).unwrap();
            assert_eq!(size, to, "{from:?} to {short}");
            if let Some((w, h)) = size {
                assert_eq!(out.len(), (w * h * 4) as usize);
                assert!(out.iter().all(|&b| b == 90), "one grey stays that grey");
            }
        }
        assert!(shrink_into(&[0; 16], (8, 8), 4, &mut out).is_err());
    }

    /// Left to right, dark to light: still in order, and the ends keep
    /// their ends.
    #[test]
    fn a_shrunk_picture_is_blended_not_shuffled() {
        let src: Vec<u8> = (0..6u8 * 6).flat_map(|i| [i % 6 * 50; 4]).collect();
        let mut out = Vec::new();
        assert_eq!(shrink_into(&src, (6, 6), 4, &mut out), Ok(Some((4, 4))));
        let row: Vec<u8> = out[..16].iter().step_by(4).copied().collect();
        assert_eq!(row, [13, 88, 163, 238]);
    }

    #[test]
    fn the_rate_is_the_lowest_that_is_smooth_and_may_fall_in_the_dark() {
        let usual = [(15, 15), (15, 24), (24, 24), (7, 30), (30, 30)];
        assert_eq!(pick_rate(&usual), Some((15, 24)));
        assert_eq!(
            pick_rate(&[(7, 30), (15, 30), (30, 30), (60, 60)]),
            Some((15, 30))
        );
        assert_eq!(pick_rate(&[(10, 15), (15, 20)]), Some((15, 20)));
        assert_eq!(pick_rate(&[]), None);
    }

    /// How many of a second's pictures go through, from a camera of
    /// `fps` whose pictures are up to 6 ms early or late.
    fn sent_in_a_second(fps: u32) -> usize {
        let start = Instant::now() + Duration::from_secs(1);
        let mut pace = Pace::default();
        (0..fps)
            .filter(|i| {
                let jitter = Duration::from_millis(u64::from(i * 7 % 13));
                pace.take(start + Duration::from_micros(1_000_000 / u64::from(fps)) * *i + jitter)
            })
            .count()
    }

    #[test]
    fn a_fast_camera_is_thinned_and_a_slow_one_is_not() {
        assert_eq!(sent_in_a_second(15), 15);
        assert_eq!(sent_in_a_second(24), 24);
        assert!((23..=26).contains(&sent_in_a_second(30)));
        assert!((23..=26).contains(&sent_in_a_second(60)));
    }

    #[test]
    fn after_a_stall_no_burst_goes_through() {
        let start = Instant::now();
        let mut pace = Pace::default();
        assert!(pace.take(start));
        let later = start + Duration::from_secs(5);
        let through = (0..10)
            .filter(|i| pace.take(later + Duration::from_millis(*i)))
            .count();
        assert_eq!(through, 1);
    }
}
