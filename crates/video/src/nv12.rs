//! A phone camera's picture on its way to the encoder.
//!
//! The camera gives YUV and the encoder takes YUV. The picture went
//! through RGBA between the two: converted, turned, converted back, four
//! bytes a pixel each time. Here it goes once, from the camera's planes
//! to the encoder's own form, upright: [`PixelFormat::Nv12`], BT.709 in
//! limited range, a plane of luma and then one of U and V pairs, no
//! padding, both sides even. Only the self-view makes RGBA of it, and
//! only at the size it is drawn.
//!
//! Pure code, no platform dependencies: the unit tests run on the host.

use crate::upright::Turn;
use crate::yuv::{
    convert_row_halved, convert_row_interleaved, Coeffs, ColorSpec, Matrix, Yuv420Layout,
};
use crate::{Frame, PixelFormat};

/// Bytes of a `width × height` picture.
#[must_use]
pub const fn len(width: u32, height: u32) -> usize {
    width as usize * height as usize * 3 / 2
}

/// A picture's two planes: the luma, and the pairs.
///
/// # Errors
/// An odd or missing side, or fewer bytes than the size says.
pub fn planes(data: &[u8], (width, height): (u32, u32)) -> Result<(&[u8], &[[u8; 2]]), String> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err(format!("{width}x{height} is not a size of a picture"));
    }
    let need = len(width, height);
    let Some(data) = data.get(..need) else {
        let has = data.len();
        return Err(format!("{has} bytes for a {width}x{height} picture"));
    };
    let (y, uv) = data.split_at(width as usize * height as usize);
    Ok((y, uv.as_chunks::<2>().0))
}

// ── From the camera ─────────────────────────────────────────────────────

/// A 4:2:0 picture where the camera left it.
#[derive(Clone, Copy)]
pub struct CameraPlanes<'a> {
    pub y: &'a [u8],
    /// Bytes from one row of `y` to the next.
    pub y_stride: usize,
    pub u: &'a [u8],
    pub v: &'a [u8],
    /// The same of `u` and `v`.
    pub c_stride: usize,
    /// Bytes from one sample of `u` to the next: 1 in a plane of its
    /// own, 2 where U and V take turns.
    pub c_step: usize,
    pub width: u32,
    pub height: u32,
    pub color: ColorSpec,
}

/// Any [`ColorSpec`] to BT.709 limited, in Q14. Grey stays grey in every
/// one of them, so luma reaches no chroma.
struct Recolour {
    y_y: i32,
    y_u: i32,
    y_v: i32,
    /// Black, and the rounding.
    y_0: i32,
    u_u: i32,
    u_v: i32,
    v_u: i32,
    v_v: i32,
}

const Q: i32 = 14;
const ROUND: i32 = 1 << (Q - 1);

impl Recolour {
    fn from(spec: ColorSpec) -> Self {
        let q = f64::from(1 << Q);
        let fix = |x: f64| (x * q).round() as i32;
        // What a unit of each sample adds to red, green and blue.
        let co = Coeffs::new(spec);
        let unit = |c: i32| f64::from(c) / q;
        let (kr, kb) = Matrix::Bt709.weights();
        let kg = 1.0 - kr - kb;
        let from_u = [0.0, unit(co.cgu), unit(co.cbu)];
        let from_v = [unit(co.crv), unit(co.cgv), 0.0];
        let luma = |[r, g, b]: [f64; 3]| kr * r + kg * g + kb * b;
        let (ys, cs) = (219.0 / 255.0, 224.0 / 255.0);
        let cb = |rgb: [f64; 3]| (rgb[2] - luma(rgb)) / (2.0 * (1.0 - kb)) * cs;
        let cr = |rgb: [f64; 3]| (rgb[0] - luma(rgb)) / (2.0 * (1.0 - kr)) * cs;
        let y_y = fix(unit(co.cy) * ys);
        Self {
            y_y,
            y_u: fix(luma(from_u) * ys),
            y_v: fix(luma(from_v) * ys),
            y_0: (16 << Q) - co.y_off * y_y + ROUND,
            u_u: fix(cb(from_u)),
            u_v: fix(cb(from_v)),
            v_u: fix(cr(from_u)),
            v_v: fix(cr(from_v)),
        }
    }

    /// Two rows of luma and the row of chroma between them.
    fn rows(&self, from: &Rows, y: &mut [u8], uv: &mut [[u8; 2]], shift: &mut [i32]) {
        let byte = |v: i32| (v >> Q).clamp(0, 255) as u8;
        for (((shift, uv), &u), &v) in shift.iter_mut().zip(uv).zip(&from.u).zip(&from.v) {
            let (u, v) = (i32::from(u) - 128, i32::from(v) - 128);
            *shift = self.y_u * u + self.y_v * v + self.y_0;
            *uv = [
                byte(self.u_u * u + self.u_v * v + (128 << Q) + ROUND),
                byte(self.v_u * u + self.v_v * v + (128 << Q) + ROUND),
            ];
        }
        let width = y.len() / 2;
        for (to, from) in y.chunks_exact_mut(width).zip(from.y) {
            let pairs = to.as_chunks_mut::<2>().0.iter_mut();
            for ((to, from), &shift) in pairs.zip(from.as_chunks::<2>().0).zip(&*shift) {
                *to = from.map(|y| byte(self.y_y * i32::from(y) + shift));
            }
        }
    }
}

/// What [`Recolour::rows`] reads, the chroma side by side.
struct Rows<'a> {
    y: [&'a [u8]; 2],
    u: Vec<u8>,
    v: Vec<u8>,
}

/// As many samples as `to` holds, `step` bytes apart.
fn gather(from: &[u8], step: usize, to: &mut [u8]) {
    match step {
        1 => to.copy_from_slice(&from[..to.len()]),
        2 => {
            // The last one may end the buffer: its pair is not whole.
            let Some((last, most)) = to.split_last_mut() else {
                return;
            };
            *last = from[most.len() * 2];
            for (to, pair) in most.iter_mut().zip(from.as_chunks::<2>().0) {
                *to = pair[0];
            }
        }
        _ => {
            for (to, from) in to.iter_mut().zip(from.iter().step_by(step)) {
                *to = *from;
            }
        }
    }
}

/// The camera's picture, turned upright, in `out`; its size. An odd last
/// row or column is left out. `sideways` is kept by the caller from one
/// picture to the next.
///
/// # Errors
/// The planes are shorter than their size and strides say.
pub fn from_camera(
    from: &CameraPlanes,
    turn: Turn,
    sideways: &mut Vec<u8>,
    out: &mut Vec<u8>,
) -> Result<(u32, u32), String> {
    let (width, height) = (from.width / 2 * 2, from.height / 2 * 2);
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || from.c_step == 0 || from.y_stride < w {
        return Err(format!(
            "{}x{} in rows of {}",
            from.width, from.height, from.y_stride
        ));
    }
    let y_len = (h - 1) * from.y_stride + w;
    let c_len = (h / 2 - 1) * from.c_stride + (w / 2 - 1) * from.c_step + 1;
    if from.y.len() < y_len || from.u.len() < c_len || from.v.len() < c_len {
        return Err(format!(
            "planes of {}, {} and {} bytes for a {w}x{h} picture",
            from.y.len(),
            from.u.len(),
            from.v.len()
        ));
    }
    let straight = turn == Turn::None;
    let to = if straight { &mut *out } else { &mut *sideways };
    to.resize(len(width, height), 0);
    let (y, uv) = to.split_at_mut(w * h);

    // The encoder's own colours already (an iPhone's, in HD): copied.
    let recolour = (from.color != ColorSpec::default()).then(|| Recolour::from(from.color));
    let mut rows = Rows {
        y: [&[]; 2],
        u: vec![0; w / 2],
        v: vec![0; w / 2],
    };
    let mut shift = vec![0; w / 2];
    let pairs = uv.as_chunks_mut::<2>().0.chunks_exact_mut(w / 2);
    for (row, (y, uv)) in y.chunks_exact_mut(w * 2).zip(pairs).enumerate() {
        rows.y = [0, 1].map(|i| &from.y[(row * 2 + i) * from.y_stride..][..w]);
        gather(&from.u[row * from.c_stride..], from.c_step, &mut rows.u);
        gather(&from.v[row * from.c_stride..], from.c_step, &mut rows.v);
        if let Some(recolour) = &recolour {
            recolour.rows(&rows, y, uv, &mut shift);
            continue;
        }
        y[..w].copy_from_slice(rows.y[0]);
        y[w..].copy_from_slice(rows.y[1]);
        for ((uv, &u), &v) in uv.iter_mut().zip(&rows.u).zip(&rows.v) {
            *uv = [u, v];
        }
    }
    if !straight {
        out.resize(len(width, height), 0);
        let (y, uv) = sideways.split_at(w * h);
        let (to_y, to_uv) = out.split_at_mut(w * h);
        turn_plane(y.as_chunks::<1>().0, w, turn, to_y.as_chunks_mut::<1>().0);
        turn_plane(
            uv.as_chunks::<2>().0,
            w / 2,
            turn,
            to_uv.as_chunks_mut::<2>().0,
        );
    }
    Ok(turn.size(width, height))
}

/// A plane of `width` samples a row, turned. In squares: a row of one
/// is a column of the other, and a column read whole misses the cache
/// at every sample.
fn turn_plane<const N: usize>(from: &[[u8; N]], width: usize, turn: Turn, to: &mut [[u8; N]]) {
    const SQUARE: usize = 32;
    let height = from.len() / width;
    match turn {
        Turn::None => return to.copy_from_slice(from),
        Turn::Half => {
            for (to, from) in to.iter_mut().zip(from.iter().rev()) {
                *to = *from;
            }
            return;
        }
        Turn::Quarter | Turn::ThreeQuarters => {}
    }
    for left in (0..width).step_by(SQUARE) {
        let columns = left..(left + SQUARE).min(width);
        for top in (0..height).step_by(SQUARE) {
            let rows = top..(top + SQUARE).min(height);
            for x in columns.clone() {
                // Column `x`, from the top, is a row: read upwards a
                // quarter turn on, downwards three.
                if turn == Turn::Quarter {
                    let row = &mut to[x * height..][height - rows.end..height - rows.start];
                    for (to, y) in row.iter_mut().rev().zip(rows.clone()) {
                        *to = from[y * width + x];
                    }
                } else {
                    let row = &mut to[(width - 1 - x) * height..][rows.clone()];
                    for (to, y) in row.iter_mut().zip(rows.clone()) {
                        *to = from[y * width + x];
                    }
                }
            }
        }
    }
}

// ── To the encoder ──────────────────────────────────────────────────────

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
    /// The frame is not NV12, or its bytes are fewer than its size says.
    pub fn fit<'a>(&'a mut self, frame: &'a Frame, short: u32) -> Result<&'a Frame, String> {
        if frame.format != PixelFormat::Nv12 {
            return Err(format!("a phone's pictures are not {:?}", frame.format));
        }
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

/// `src` shrunk into `out` until its short side is `short`, its shape
/// kept and both sides even; the size it came to. `None`, with `out` as
/// it was, when it is no larger: the encoder takes it as it is. For a
/// call that steps down while the camera stays open at its own size.
///
/// # Errors
/// `src` is not a picture of that size.
pub fn shrink_into(
    src: &[u8],
    (width, height): (u32, u32),
    short: u32,
    out: &mut Vec<u8>,
) -> Result<Option<(u32, u32)>, String> {
    let least = width.min(height);
    if short < 4 || least <= short {
        return Ok(None);
    }
    let (y, uv) = planes(src, (width, height))?;
    let to = |side: u32| side * short / least / 2 * 2;
    let size = (to(width), to(height));
    let (w, h) = (size.0 as usize, size.1 as usize);
    out.resize(len(size.0, size.1), 0);
    let (to_y, to_uv) = out.split_at_mut(w * h);
    shrink_plane(
        y.as_chunks::<1>().0,
        width as usize,
        to_y.as_chunks_mut::<1>().0,
        w,
    );
    shrink_plane(uv, width as usize / 2, to_uv.as_chunks_mut::<2>().0, w / 2);
    Ok(Some(size))
}

/// Each sample blended from the four around its place, enough for the
/// halves and two thirds asked of it.
fn shrink_plane<const N: usize>(from: &[[u8; N]], w: usize, to: &mut [[u8; N]], to_w: usize) {
    // Where each of `n` output samples falls among `from`: the first of
    // its two neighbours, and how far to the second, of 256.
    let places = |n: usize, from: usize| -> Vec<(usize, u32)> {
        (0..n)
            .map(|i| {
                let at = ((2 * i + 1) * from * 128 / n).saturating_sub(128);
                if at / 256 > from - 2 {
                    (from - 2, 256)
                } else {
                    (at / 256, (at % 256) as u32)
                }
            })
            .collect()
    };
    let columns = places(to_w, w);
    let rows = places(to.len() / to_w, from.len() / w);
    for (row, &(y, fy)) in to.chunks_exact_mut(to_w).zip(&rows) {
        let (top, bottom) = (&from[y * w..][..w], &from[(y + 1) * w..][..w]);
        for (to, &(x, fx)) in row.iter_mut().zip(&columns) {
            for (c, to) in to.iter_mut().enumerate() {
                let across = |row: &[[u8; N]]| {
                    u32::from(row[x][c]) * (256 - fx) + u32::from(row[x + 1][c]) * fx
                };
                *to = ((across(top) * (256 - fy) + across(bottom) * fy + 32_768) >> 16) as u8;
            }
        }
    }
}

/// `src` in an encoder's buffer, laid out as `layout` says. A layout
/// smaller than the picture (a codec that wants whole macroblocks) gets
/// its middle.
///
/// # Errors
/// `src` is not a picture of that size, the layout is larger than it or
/// has an odd side, or `out` is smaller than its planes.
pub fn write_into(
    src: &[u8],
    size: (u32, u32),
    layout: &Yuv420Layout,
    out: &mut [u8],
) -> Result<(), String> {
    let (y, uv) = planes(src, size)?;
    let (w, h) = (layout.width as usize, layout.height as usize);
    let (from_w, from_h) = (size.0 as usize, size.1 as usize);
    let odd = w % 2 != 0 || h % 2 != 0;
    if w == 0 || h == 0 || odd || w > from_w || h > from_h || layout.y.pixel_stride != 1 {
        return Err(format!("a {from_w}x{from_h} picture as {w}x{h}"));
    }
    let need = layout.required_len();
    if out.len() < need {
        return Err(format!("{} bytes where {need} are needed", out.len()));
    }
    let (left, top) = ((from_w - w) / 4 * 2, (from_h - h) / 4 * 2);
    for (row, from) in y.chunks_exact(from_w).skip(top).take(h).enumerate() {
        out[layout.y.offset + row * layout.y.row_stride..][..w]
            .copy_from_slice(&from[left..left + w]);
    }
    let (u, v) = (layout.u, layout.v);
    let pairs = u.pixel_stride == 2 && v.offset == u.offset + 1 && v.row_stride == u.row_stride;
    let rows = uv.chunks_exact(from_w / 2).skip(top / 2).take(h / 2);
    for (row, from) in rows.enumerate() {
        let from = &from[left / 2..][..w / 2];
        if pairs {
            out[u.offset + row * u.row_stride..][..w].copy_from_slice(from.as_flattened());
            continue;
        }
        for (plane, c) in [(u, 0), (v, 1)] {
            let to = out[plane.offset + row * plane.row_stride..].iter_mut();
            for (to, from) in to.step_by(plane.pixel_stride).zip(from) {
                *to = from[c];
            }
        }
    }
    Ok(())
}

// ── To the screen ───────────────────────────────────────────────────────

/// Every `step`-th pixel of every `step`-th row as RGBA in `out`, rows of
/// `width / step`; with `mirror`, each right to left.
///
/// # Errors
/// `src` is not a picture of that size.
pub fn to_rgba_into(
    src: &[u8],
    size: (u32, u32),
    step: usize,
    mirror: bool,
    out: &mut [u8],
) -> Result<(), String> {
    let (y, uv) = planes(src, size)?;
    let w = size.0 as usize;
    let to_w = w / step.max(1);
    if step == 0 || to_w == 0 {
        return Err(format!("every {step}th pixel of {w}"));
    }
    let co = Coeffs::new(ColorSpec::default());
    // One row's samples side by side, then all of them at once: far
    // quicker than fetching three for each pixel.
    let (mut luma, mut u, mut v) = (vec![0; to_w], vec![0; to_w], vec![0; to_w]);
    let ys = y.chunks_exact(w).step_by(step);
    for (i, (row, y)) in out.chunks_exact_mut(to_w * 4).zip(ys).enumerate() {
        let uv = &uv[i * step / 2 * (w / 2)..][..w / 2];
        if step == 1 {
            convert_row_interleaved(&co, y, uv.as_flattened(), true, row);
        } else {
            for (to, y) in luma.iter_mut().zip(y.iter().step_by(step)) {
                *to = *y;
            }
            for (x, (u, v)) in u.iter_mut().zip(&mut v).enumerate() {
                [*u, *v] = uv[x * step / 2];
            }
            convert_row_halved(&co, &luma, &u, &v, row);
        }
        if mirror {
            row.as_chunks_mut::<4>().0.reverse();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yuv::Range;

    /// What Android's cameras give.
    const JFIF: ColorSpec = ColorSpec {
        matrix: Matrix::Bt601,
        range: Range::Full,
    };

    /// A picture of the camera's, its samples in planes of their own.
    struct Shot {
        size: (u32, u32),
        y: Vec<u8>,
        u: Vec<u8>,
        v: Vec<u8>,
        color: ColorSpec,
    }

    impl Shot {
        /// Every sample its own, as far as a byte goes.
        fn numbered(w: u32, h: u32) -> Self {
            let plane = |w: u32, h: u32, by: u32, from: u32| -> Vec<u8> {
                (0..w * h).map(|i| ((i * by + from) % 251) as u8).collect()
            };
            Self {
                size: (w, h),
                y: plane(w, h, 1, 0),
                u: plane(w / 2, h / 2, 3, 7),
                v: plane(w / 2, h / 2, 5, 90),
                color: ColorSpec::default(),
            }
        }

        fn planes(&self) -> CameraPlanes<'_> {
            CameraPlanes {
                y: &self.y,
                y_stride: self.size.0 as usize,
                u: &self.u,
                v: &self.v,
                c_stride: self.size.0 as usize / 2,
                c_step: 1,
                width: self.size.0,
                height: self.size.1,
                color: self.color,
            }
        }

        fn turned(&self, turn: Turn) -> (Vec<u8>, (u32, u32)) {
            let mut out = Vec::new();
            let size = from_camera(&self.planes(), turn, &mut Vec::new(), &mut out).unwrap();
            (out, size)
        }
    }

    /// The colour's red, green and blue, 0 to 1, or `None` for a sample
    /// that is no colour.
    fn seen(y: u8, u: u8, v: u8, spec: ColorSpec) -> Option<[f64; 3]> {
        let (kr, kb) = spec.matrix.weights();
        let (y, cs) = match spec.range {
            Range::Full => (f64::from(y) / 255.0, 255.0),
            Range::Limited => ((f64::from(y) - 16.0) / 219.0, 224.0),
        };
        let (cb, cr) = ((f64::from(u) - 128.0) / cs, (f64::from(v) - 128.0) / cs);
        let r = y + 2.0 * (1.0 - kr) * cr;
        let b = y + 2.0 * (1.0 - kb) * cb;
        let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
        [r, g, b]
            .iter()
            .all(|c| (0.0..=1.0).contains(c))
            .then_some([r, g, b])
    }

    #[test]
    fn every_colour_the_camera_can_give_is_the_same_colour_to_the_viewer() {
        for color in [
            JFIF,
            ColorSpec::default(),
            ColorSpec {
                matrix: Matrix::Bt601,
                range: Range::Limited,
            },
            ColorSpec {
                matrix: Matrix::Bt709,
                range: Range::Full,
            },
        ] {
            let mut checked = 0;
            for u in (0..=255u8).step_by(5) {
                for v in (0..=255u8).step_by(5) {
                    let shot = Shot {
                        size: (52, 2),
                        y: (0..104u8).map(|x| x % 52 * 5).collect(),
                        u: vec![u; 26],
                        v: vec![v; 26],
                        color,
                    };
                    let (out, _) = shot.turned(Turn::None);
                    let [to_u, to_v] = [out[104], out[105]];
                    for (&y, &to_y) in shot.y.iter().zip(&out) {
                        let Some(want) = seen(y, u, v, color) else {
                            continue;
                        };
                        // Rounded to a byte, it may leave the cube by a hair.
                        let (kr, kb) = Matrix::Bt709.weights();
                        let luma = kr * want[0] + (1.0 - kr - kb) * want[1] + kb * want[2];
                        let close = |got: u8, want: f64| (f64::from(got) - want).abs() <= 0.6;
                        assert!(
                            close(to_y, 16.0 + 219.0 * luma)
                                && close(
                                    to_u,
                                    128.0 + 224.0 * (want[2] - luma) / (2.0 * (1.0 - kb))
                                )
                                && close(
                                    to_v,
                                    128.0 + 224.0 * (want[0] - luma) / (2.0 * (1.0 - kr))
                                ),
                            "{color:?} {y} {u} {v} came to {to_y} {to_u} {to_v}"
                        );
                        checked += 1;
                    }
                }
            }
            assert!(checked > 10_000, "{checked} colours");
        }
    }

    /// 6×4, turned: the luma as whole rows, and the pairs with it.
    #[test]
    fn a_picture_turns_clockwise_and_its_colours_with_it() {
        let shot = Shot {
            size: (6, 4),
            y: (0..24).collect(),
            u: (100..106).collect(),
            v: (200..206).collect(),
            color: ColorSpec::default(),
        };
        let of = |turn| {
            let (out, size) = shot.turned(turn);
            let (y, uv) = planes(&out, size).unwrap();
            let u: Vec<u8> = uv.iter().map(|p| p[0]).collect();
            assert!(uv.iter().all(|p| p[1] == p[0] + 100), "a pair came apart");
            (size, y[..size.0 as usize].to_vec(), u)
        };
        assert_eq!(
            of(Turn::None),
            (
                (6, 4),
                vec![0, 1, 2, 3, 4, 5],
                vec![100, 101, 102, 103, 104, 105]
            )
        );
        assert_eq!(
            of(Turn::Quarter),
            (
                (4, 6),
                vec![18, 12, 6, 0],
                vec![103, 100, 104, 101, 105, 102]
            )
        );
        assert_eq!(
            of(Turn::Half),
            (
                (6, 4),
                vec![23, 22, 21, 20, 19, 18],
                vec![105, 104, 103, 102, 101, 100]
            )
        );
        assert_eq!(
            of(Turn::ThreeQuarters),
            (
                (4, 6),
                vec![5, 11, 17, 23],
                vec![102, 105, 101, 104, 100, 103]
            )
        );
    }

    /// Larger than the squares it is turned in, and no multiple of them.
    #[test]
    fn four_quarter_turns_are_none() {
        let shot = Shot::numbered(70, 134);
        let (first, mut size) = shot.turned(Turn::None);
        let mut data = first.clone();
        for _ in 0..4 {
            let (w, h) = (size.0 as usize, size.1 as usize);
            let (y, uv) = data.split_at(w * h);
            let planes = CameraPlanes {
                y,
                y_stride: w,
                u: uv,
                v: &uv[1..],
                c_stride: w,
                c_step: 2,
                width: size.0,
                height: size.1,
                color: ColorSpec::default(),
            };
            let mut out = Vec::new();
            size = from_camera(&planes, Turn::Quarter, &mut Vec::new(), &mut out).unwrap();
            let mut back = Vec::new();
            from_camera(&planes, Turn::ThreeQuarters, &mut Vec::new(), &mut back).unwrap();
            let mut half = Vec::new();
            from_camera(&planes, Turn::Half, &mut Vec::new(), &mut half).unwrap();
            assert_ne!(out, back);
            assert_ne!(half, data);
            data = out;
        }
        assert_eq!(size, (70, 134));
        assert_eq!(data, first);
    }

    /// The layouts phones really use: padded rows, U before V or V
    /// before U, and a last row that stops where the picture does.
    #[test]
    fn it_reads_every_layout_a_camera_uses() {
        let shot = Shot::numbered(20, 12);
        for color in [ColorSpec::default(), JFIF] {
            let shot = Shot {
                color,
                size: shot.size,
                y: shot.y.clone(),
                u: shot.u.clone(),
                v: shot.v.clone(),
            };
            let want = shot.turned(Turn::Quarter);
            let pad = |plane: &[u8], row: usize, stride: usize| -> Vec<u8> {
                let mut to: Vec<u8> = plane
                    .chunks(row)
                    .flat_map(|r| {
                        r.iter()
                            .copied()
                            .chain(std::iter::repeat_n(255, stride - row))
                    })
                    .collect();
                to.truncate(to.len() - (stride - row));
                to
            };
            let y = pad(&shot.y, 20, 32);
            let mixed = |a: &[u8], b: &[u8]| -> Vec<u8> {
                let pairs: Vec<u8> = a.iter().zip(b).flat_map(|(a, b)| [*a, *b]).collect();
                pad(&pairs, 20, 32)
            };
            let (uv, vu) = (mixed(&shot.u, &shot.v), mixed(&shot.v, &shot.u));
            let (u, v) = (pad(&shot.u, 10, 16), pad(&shot.v, 10, 16));
            for (what, u, v, c_stride, c_step) in [
                ("planar", &u[..], &v[..], 16, 1),
                ("U first", &uv[..uv.len() - 1], &uv[1..], 32, 2),
                ("V first", &vu[1..], &vu[..vu.len() - 1], 32, 2),
            ] {
                let from = CameraPlanes {
                    y: &y,
                    y_stride: 32,
                    u,
                    v,
                    c_stride,
                    c_step,
                    ..shot.planes()
                };
                let mut out = Vec::new();
                let size = from_camera(&from, Turn::Quarter, &mut Vec::new(), &mut out).unwrap();
                assert_eq!((out, size), want, "{what}");
            }
        }
    }

    #[test]
    fn planes_that_are_too_short_are_refused() {
        let shot = Shot::numbered(20, 12);
        let refused = |from: CameraPlanes| {
            from_camera(&from, Turn::None, &mut Vec::new(), &mut Vec::new()).is_err()
        };
        let whole = shot.planes();
        assert!(!refused(whole));
        assert!(refused(CameraPlanes {
            y: &shot.y[1..],
            ..whole
        }));
        assert!(refused(CameraPlanes {
            u: &shot.u[1..],
            ..whole
        }));
        assert!(refused(CameraPlanes {
            v: &shot.v[1..],
            ..whole
        }));
        assert!(refused(CameraPlanes {
            y_stride: 19,
            ..whole
        }));
        assert!(refused(CameraPlanes { c_step: 0, ..whole }));
        assert!(refused(CameraPlanes { height: 1, ..whole }));
    }

    /// Every encoder layout, with padding: what is written reads back.
    #[test]
    fn it_survives_the_encoders_layouts() {
        let (data, size) = Shot::numbered(20, 12).turned(Turn::None);
        let (y, uv) = planes(&data, size).unwrap();
        for layout in [
            Yuv420Layout::semi_planar(20, 12, 20, 12),
            Yuv420Layout::semi_planar(20, 12, 32, 16),
            Yuv420Layout::planar(20, 12, 20, 12),
            Yuv420Layout::planar(20, 12, 32, 16),
            // Whole macroblocks: the middle.
            Yuv420Layout::semi_planar(16, 8, 16, 8),
            Yuv420Layout::planar(16, 8, 32, 16),
        ] {
            let mut out = vec![0; layout.required_len()];
            write_into(&data, size, &layout, &mut out).unwrap();
            let (w, h) = (layout.width as usize, layout.height as usize);
            let (left, top) = if w == 16 { (2, 2) } else { (0, 0) };
            for row in 0..h {
                for x in 0..w {
                    let got = out[layout.y.offset + row * layout.y.row_stride + x];
                    assert_eq!(got, y[(row + top) * 20 + x + left], "{layout:?} {x} {row}");
                    for (plane, c) in [(layout.u, 0), (layout.v, 1)] {
                        let got = out[plane.offset
                            + row / 2 * plane.row_stride
                            + x / 2 * plane.pixel_stride];
                        let want = uv[(row / 2 + top / 2) * 10 + x / 2 + left / 2][c];
                        assert_eq!(got, want, "{layout:?} {x} {row} {c}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_picture_that_does_not_fit_the_encoder_is_refused() {
        let (data, size) = Shot::numbered(20, 12).turned(Turn::None);
        let layout = Yuv420Layout::semi_planar(20, 12, 20, 12);
        let mut out = vec![0; layout.required_len()];
        assert!(write_into(&data[1..], size, &layout, &mut out).is_err());
        assert!(write_into(&data, size, &layout, &mut out[1..]).is_err());
        let wider = Yuv420Layout::semi_planar(22, 12, 22, 12);
        assert!(write_into(&data, size, &wider, &mut [0; 999]).is_err());
        let odd = Yuv420Layout::semi_planar(19, 12, 20, 12);
        assert!(write_into(&data, size, &odd, &mut out).is_err());
    }

    fn grey(size: (u32, u32)) -> Vec<u8> {
        let mut data = vec![90; len(size.0, size.1)];
        data[(size.0 * size.1) as usize..].fill(128);
        data
    }

    #[test]
    fn a_picture_shrinks_by_its_short_side_and_never_grows() {
        let mut out = Vec::new();
        for (from, short, to) in [
            ((720, 1280), 480, Some((480, 852))),
            ((1280, 720), 480, Some((852, 480))),
            ((960, 720), 480, Some((640, 480))),
            ((480, 640), 480, None),
            ((480, 640), 720, None),
        ] {
            let size = shrink_into(&grey(from), from, short, &mut out).unwrap();
            assert_eq!(size, to, "{from:?} to {short}");
            if let Some(size) = size {
                assert_eq!(out, grey(size), "one grey stays that grey");
            }
        }
        assert!(shrink_into(&[0; 16], (8, 8), 4, &mut out).is_err());
    }

    /// Left to right, dark to light: still in order, and the ends keep
    /// their ends.
    #[test]
    fn a_shrunk_picture_is_blended_not_shuffled() {
        let mut src: Vec<u8> = (0..6u8 * 6).map(|i| i % 6 * 50).collect();
        src.extend((0..9u8).flat_map(|i| [i % 3 * 100, 7]));
        let mut out = Vec::new();
        assert_eq!(shrink_into(&src, (6, 6), 4, &mut out), Ok(Some((4, 4))));
        assert_eq!(out[..4], [13, 88, 163, 238]);
        assert_eq!(out[16..20], [25, 7, 175, 7]);
    }

    #[test]
    fn what_is_not_a_phones_picture_is_not_fitted() {
        let frame = Frame {
            data: vec![0; 64],
            width: 4,
            height: 4,
            timestamp_ms: 0,
            format: PixelFormat::Rgba,
        };
        assert!(Fit::default().fit(&frame, 480).is_err());
    }

    #[test]
    fn the_self_view_is_the_picture_and_its_mirror() {
        let (data, size) = Shot::numbered(20, 12).turned(Turn::None);
        let mut whole = vec![0; 20 * 12 * 4];
        let layout = Yuv420Layout::semi_planar(20, 12, 20, 12);
        crate::yuv::to_rgba_into(&data, &layout, ColorSpec::default(), &mut whole, None).unwrap();
        let whole = whole.as_chunks::<4>().0;
        for step in [1, 2, 3] {
            let (w, h) = (20 / step, 12 / step);
            for mirror in [false, true] {
                let mut out = vec![0; w * h * 4];
                to_rgba_into(&data, size, step, mirror, &mut out).unwrap();
                for (i, px) in out.as_chunks::<4>().0.iter().enumerate() {
                    let x = if mirror { w - 1 - i % w } else { i % w };
                    let want = whole[i / w * step * 20 + x * step];
                    assert_eq!(*px, want, "every {step}, mirror {mirror}, pixel {i}");
                }
            }
        }
        assert!(to_rgba_into(&data[1..], size, 1, false, &mut []).is_err());
    }
}
