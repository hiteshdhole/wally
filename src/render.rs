//! Pure pixel code: scaling an image to an output and blending transitions.
//! Frames are packed BGRX (wl_shm Xrgb8888 on little-endian machines).
use crate::config::Transition;
use image::{imageops, imageops::FilterType, RgbaImage};

/// Scale `img` to cover `pw` x `ph` pixels (centered crop) and convert to BGRX.
pub fn render_cover(img: &RgbaImage, pw: u32, ph: u32) -> Vec<u8> {
    let (iw, ih) = img.dimensions();
    let scale = f64::max(pw as f64 / iw as f64, ph as f64 / ih as f64);
    let nw = ((iw as f64 * scale).ceil() as u32).max(pw);
    let nh = ((ih as f64 * scale).ceil() as u32).max(ph);
    let resized;
    let src: &RgbaImage = if (nw, nh) == (iw, ih) {
        img
    } else {
        resized = imageops::resize(img, nw, nh, FilterType::Triangle);
        &resized
    };
    let (ox, oy) = (((nw - pw) / 2) as usize, ((nh - ph) / 2) as usize);
    let (pw, ph, nw) = (pw as usize, ph as usize, nw as usize);
    let raw = src.as_raw();
    let mut out = vec![0u8; pw * ph * 4];
    for y in 0..ph {
        let s = &raw[((y + oy) * nw + ox) * 4..][..pw * 4];
        let d = &mut out[y * pw * 4..][..pw * 4];
        for (d, s) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }
    }
    out
}

pub fn ease(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Write the transition frame at progress `t` (0 = `from`, 1 = `to`) into `out`.
/// `from == None` means black. All buffers are `w * h * 4` bytes.
pub fn blend(out: &mut [u8], from: Option<&[u8]>, to: &[u8], w: usize, h: usize, kind: Transition, t: f32) {
    let row = w * 4;
    let t = t.clamp(0.0, 1.0);

    let put_from = |out: &mut [u8], y: usize, x0: usize, x1: usize| {
        if x0 >= x1 {
            return;
        }
        let (a, b) = (y * row + x0 * 4, y * row + x1 * 4);
        match from {
            Some(f) => out[a..b].copy_from_slice(&f[a..b]),
            None => out[a..b].fill(0),
        }
    };
    let put_to = |out: &mut [u8], y: usize, x0: usize, x1: usize| {
        if x0 >= x1 {
            return;
        }
        let (a, b) = (y * row + x0 * 4, y * row + x1 * 4);
        out[a..b].copy_from_slice(&to[a..b]);
    };

    match kind {
        Transition::None => out.copy_from_slice(to),
        Transition::Fade | Transition::Random => {
            let a = (t * 256.0) as u32;
            match from {
                Some(f) => {
                    for ((o, f), n) in out.iter_mut().zip(f).zip(to) {
                        *o = ((*f as u32 * (256 - a) + *n as u32 * a) >> 8) as u8;
                    }
                }
                None => {
                    for (o, n) in out.iter_mut().zip(to) {
                        *o = ((*n as u32 * a) >> 8) as u8;
                    }
                }
            }
        }
        Transition::Left => {
            let bx = ((t * w as f32) as usize).min(w);
            for y in 0..h {
                put_to(out, y, 0, bx);
                put_from(out, y, bx, w);
            }
        }
        Transition::Right => {
            let bx = w - ((t * w as f32) as usize).min(w);
            for y in 0..h {
                put_from(out, y, 0, bx);
                put_to(out, y, bx, w);
            }
        }
        Transition::Top => {
            let by = ((t * h as f32) as usize).min(h);
            for y in 0..h {
                if y < by {
                    put_to(out, y, 0, w);
                } else {
                    put_from(out, y, 0, w);
                }
            }
        }
        Transition::Bottom => {
            let by = h - ((t * h as f32) as usize).min(h);
            for y in 0..h {
                if y >= by {
                    put_to(out, y, 0, w);
                } else {
                    put_from(out, y, 0, w);
                }
            }
        }
        Transition::Grow | Transition::Outer => {
            let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
            let maxr = cx.hypot(cy);
            let grow = kind == Transition::Grow;
            let r = if grow { t * maxr } else { (1.0 - t) * maxr };
            for y in 0..h {
                let dy = y as f32 + 0.5 - cy;
                // [x0, x1) is the part of this row inside the circle
                let (x0, x1) = if dy.abs() < r {
                    let half = (r * r - dy * dy).sqrt();
                    (((cx - half).floor().max(0.0)) as usize, (((cx + half).ceil()) as usize).min(w))
                } else {
                    (0, 0)
                };
                if grow {
                    put_from(out, y, 0, x0);
                    put_to(out, y, x0, x1);
                    put_from(out, y, x1, w);
                    if x0 == x1 {
                        put_from(out, y, 0, w);
                    }
                } else {
                    put_to(out, y, 0, x0);
                    put_from(out, y, x0, x1);
                    put_to(out, y, x1, w);
                    if x0 == x1 {
                        put_to(out, y, 0, w);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 16;
    const H: usize = 9;

    fn solid(v: u8) -> Vec<u8> {
        vec![v; W * H * 4]
    }

    #[test]
    fn every_transition_starts_at_from_and_ends_at_to() {
        let from = solid(10);
        let to = solid(200);
        for kind in Transition::ALL {
            let mut out = solid(0);
            if kind == Transition::None {
                continue; // instant swap: never shows the old image
            }
            blend(&mut out, Some(&from), &to, W, H, kind, 0.0);
            assert_eq!(out, from, "{kind:?} at t=0");
            blend(&mut out, Some(&from), &to, W, H, kind, 1.0);
            assert_eq!(out, to, "{kind:?} at t=1");
        }
    }

    #[test]
    fn black_start_works() {
        let to = solid(200);
        for kind in Transition::ALL {
            if kind == Transition::None {
                continue;
            }
            let mut out = solid(77);
            blend(&mut out, None, &to, W, H, kind, 0.0);
            assert!(out.iter().all(|&b| b == 0), "{kind:?} should start black");
        }
    }

    #[test]
    fn midway_is_a_mix() {
        let from = solid(0);
        let to = solid(200);
        let mut out = solid(0);
        blend(&mut out, Some(&from), &to, W, H, Transition::Fade, 0.5);
        assert!(out.iter().all(|&b| b == 100));
        for kind in [Transition::Left, Transition::Grow, Transition::Top] {
            blend(&mut out, Some(&from), &to, W, H, kind, 0.5);
            assert!(out.contains(&0) && out.contains(&200), "{kind:?} should show both");
        }
    }

    #[test]
    fn cover_fills_exact_size_and_swaps_channels() {
        let mut img = RgbaImage::new(40, 10);
        for p in img.pixels_mut() {
            *p = image::Rgba([1, 2, 3, 255]);
        }
        let out = render_cover(&img, 20, 20);
        assert_eq!(out.len(), 20 * 20 * 4);
        assert_eq!(&out[0..4], &[3, 2, 1, 255]); // BGRX
    }

    #[test]
    fn easing_is_monotonic_and_bounded() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.3) < ease(0.6));
    }
}
