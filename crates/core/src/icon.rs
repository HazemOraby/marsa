//! Evens out icons. Windows icons carry anything from no margin to a third of empty space,
//! so equal gaps between their pictures look unequal.

/// Icons are never enlarged by more than this, or small ones would turn blurry.
const MAX_ZOOM: f32 = 1.4;
/// Shadows this faint do not count as part of the picture.
const VISIBLE: u8 = 40;

/// Cuts the empty margin off and centres what is left in a square. Takes and returns
/// premultiplied BGRA pixels of a square picture, with its new side length.
pub fn trim(bgra: &[u8], side: usize) -> (Vec<u8>, usize) {
    let alpha = |x: usize, y: usize| bgra[(y * side + x) * 4 + 3];
    let (mut x0, mut y0, mut x1, mut y1) = (side, side, 0, 0);
    for y in 0..side {
        for x in 0..side {
            if alpha(x, y) > VISIBLE {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return (bgra.to_vec(), side);
    }
    let smallest = (side as f32 / MAX_ZOOM).ceil() as usize;
    let new = (x1 - x0).max(y1 - y0).max(smallest).min(side);
    // Where the new square starts in the old picture; may reach outside it.
    let left = (x0 + x1) as i32 / 2 - new as i32 / 2;
    let top = (y0 + y1) as i32 / 2 - new as i32 / 2;
    let mut out = vec![0; new * new * 4];
    for y in 0..new {
        for x in 0..new {
            let (fx, fy) = (left + x as i32, top + y as i32);
            if (0..side as i32).contains(&fx) && (0..side as i32).contains(&fy) {
                let from = (fy as usize * side + fx as usize) * 4;
                let to = (y * new + x) * 4;
                out[to..to + 4].copy_from_slice(&bgra[from..from + 4]);
            }
        }
    }
    (out, new)
}

/// Side of a finished tile, in pixels.
pub const TILE: usize = 256;
/// How much of a tile a loose icon takes up.
const INSIDE: f32 = 0.70;

/// Puts a picture on a rounded square, so that all icons get the same outline. Pictures that
/// are squares already fill the whole tile. Takes trimmed, premultiplied BGRA pixels.
pub fn tile(bgra: &[u8], side: usize) -> Vec<u8> {
    let filled = bgra.as_chunks::<4>().0.iter().filter(|p| p[3] > 200).count() as f32 / (side * side).max(1) as f32;
    // A circle covers 79% of its square, a rounded square more than 90%.
    let fills = filled > 0.88;
    let light = brightness(bgra);
    let mut out = vec![0; TILE * TILE * 4];
    let size = if fills { 1.0 } else { INSIDE };
    for y in 0..TILE {
        for x in 0..TILE {
            let (u, v) = ((x as f32 + 0.5) / TILE as f32, (y as f32 + 0.5) / TILE as f32);
            let (cover, depth) = squircle(u, v);
            if cover <= 0.0 {
                continue;
            }
            // Milky glass, lighter at the top. White pictures get a dark one to stand out.
            let (shade, opacity) = match light {
                l if l > 0.82 => (0.16 - 0.06 * v, 0.72),
                l if l < 0.25 => (1.0 - 0.08 * v, 0.90),
                _ => (1.0 - 0.08 * v, 0.86 - 0.10 * v),
            };
            // Light on the upper rim.
            let rim = if fills { 0.0 } else { (1.0 - depth / 0.018).clamp(0.0, 1.0) * (0.6 - 0.45 * v) };
            let opacity = opacity + (1.0 - opacity) * rim;
            let shade = shade + (1.0 - shade) * rim;
            let p = sample(bgra, side, (u - 0.5) / size + 0.5, (v - 0.5) / size + 0.5, 1.0 / (size * TILE as f32));
            let under = 1.0 - p[3] / 255.0;
            let to = &mut out[(y * TILE + x) * 4..][..4];
            for c in 0..3 {
                to[c] = ((p[c] + shade * opacity * 255.0 * under) * cover).round().min(255.0) as u8;
            }
            to[3] = ((p[3] + opacity * 255.0 * under) * cover).round().min(255.0) as u8;
        }
    }
    out
}

/// Whether this point (0-1) is inside the rounded square, and how far from its edge. The
/// corners start turning gradually instead of being plain quarter circles.
fn squircle(u: f32, v: f32) -> (f32, f32) {
    const N: f32 = 5.0;
    let (x, y) = ((u * 2.0 - 1.0).abs(), (v * 2.0 - 1.0).abs());
    let sum = x.powf(N) + y.powf(N);
    let slope = N * (x.powf(2.0 * N - 2.0) + y.powf(2.0 * N - 2.0)).sqrt();
    // Half of it, because the coordinates here run from -1 to 1.
    let depth = (1.0 - sum) / slope.max(1e-3) / 2.0;
    ((depth * TILE as f32 + 0.5).clamp(0.0, 1.0), depth)
}

/// Average brightness of the visible parts, 0-1.
fn brightness(bgra: &[u8]) -> f32 {
    let (mut sum, mut alpha) = (0.0, 0.0);
    for p in bgra.as_chunks::<4>().0 {
        sum += 0.11 * p[0] as f32 + 0.59 * p[1] as f32 + 0.30 * p[2] as f32;
        alpha += p[3] as f32;
    }
    if alpha > 0.0 { sum / alpha } else { 0.5 }
}

/// The picture at a point (0-1), averaged over an area `step` wide.
fn sample(bgra: &[u8], side: usize, u: f32, v: f32, step: f32) -> [f32; 4] {
    let s = side as f32;
    let n = ((step * s).ceil() as i32).clamp(1, 4);
    let mut sum = [0.0; 4];
    for j in 0..n {
        for i in 0..n {
            let at = |k: i32| ((k as f32 + 0.5) / n as f32 - 0.5) * step;
            let (x, y) = ((u + at(i)) * s - 0.5, (v + at(j)) * s - 0.5);
            let (fx, fy) = (x.floor(), y.floor());
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (px, py) = (fx as i32 + dx, fy as i32 + dy);
                if (0..side as i32).contains(&px) && (0..side as i32).contains(&py) {
                    let weight = (1.0 - (x - px as f32).abs()) * (1.0 - (y - py as f32).abs());
                    let p = &bgra[(py as usize * side + px as usize) * 4..][..4];
                    (0..4).for_each(|c| sum[c] += p[c] as f32 * weight);
                }
            }
        }
    }
    sum.map(|v| v / (n * n) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(side: usize, x: std::ops::Range<usize>, y: std::ops::Range<usize>) -> Vec<u8> {
        let mut p = vec![0; side * side * 4];
        for yy in y {
            for xx in x.clone() {
                p[(yy * side + xx) * 4 + 3] = 255;
            }
        }
        p
    }

    #[test]
    fn margins_go_and_the_picture_is_centred() {
        let (out, side) = trim(&block(100, 10..90, 5..85), 100);
        assert_eq!(side, 80);
        assert!(out.chunks(4).all(|p| p[3] == 255));
        // Wide and off-centre: full width, equal space above and below.
        let (out, side) = trim(&block(100, 0..100, 50..90), 100);
        let filled = |y: usize| out[(y * side + side / 2) * 4 + 3] == 255;
        assert_eq!((side, filled(29), filled(31), filled(68), filled(71)), (100, false, true, true, false));
    }

    #[test]
    fn tiles_share_one_outline() {
        let full = tile(&block(64, 0..64, 0..64), 64);
        let loose = tile(&block(64, 20..44, 0..64), 64);
        let alpha = |t: &[u8], x: usize, y: usize| t[(y * TILE + x) * 4 + 3];
        // Square pictures are cut to the tile, others sit on a see-through plate.
        for t in [&full, &loose] {
            assert_eq!(alpha(t, 0, 0), 0);
            assert!(alpha(t, 128, 1) > 100 && alpha(t, 1, 128) > 100);
            assert_eq!(alpha(t, 128, 128), 255);
        }
        assert_eq!(alpha(&full, 20, 128), 255);
        assert!(alpha(&loose, 20, 128) < 255);
        assert!(loose.chunks_exact(4).all(|p| p[..3].iter().all(|c| *c <= p[3])), "not premultiplied");
    }

    #[test]
    fn tiny_and_empty_icons_are_not_blown_up() {
        assert_eq!(trim(&block(100, 45..55, 45..55), 100).1, 72);
        assert_eq!(trim(&block(100, 0..0, 0..0), 100).1, 100);
    }
}
