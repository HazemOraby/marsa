//! Draws the shell's own mouse pointer: a dark, sharp arrowhead with a glowing edge.
use crate::glass::Image;
use crate::style::Rgb;

/// Corners of the arrow at size 32. The first one is the tip.
const ARROW: [(f32, f32); 4] = [(2.5, 2.5), (22.5, 12.0), (13.5, 15.0), (10.0, 24.0)];
/// Where the pointer points, at size 32.
const TIP: f32 = 2.5;

/// `link` is the variant over links and buttons: glowing inside, with a target ring.
/// Returns premultiplied BGRA pixels and the position of the tip.
pub fn draw(size: i32, link: bool, neon: Rgb) -> (Image, i32) {
    let neon = [neon.0, neon.1, neon.2].map(|c| c as f32 / 255.0);
    let fill = neon.map(|c| c * if link { 0.55 } else { 0.07 });
    let k = size as f32 / 32.0;
    let mut image = Image::new(size, size);
    for (i, p) in image.px.iter_mut().enumerate() {
        let (x, y) = (((i as i32 % size) as f32 + 0.5) / k, ((i as i32 / size) as f32 + 0.5) / k);
        let d = distance(x, y);
        // From back to front: glow, dark rim for light backgrounds, edge, filling.
        let mut c = [0.0f32; 4];
        let glow = (1.0 - d / 5.0).clamp(0.0, 1.0);
        over(&mut c, neon, glow * glow * 0.6);
        if link {
            let ring = (((x - 21.5).powi(2) + (y - 22.5).powi(2)).sqrt() - 4.4).abs();
            over(&mut c, [0.0; 3], cover(ring - 1.7, k) * 0.6);
            over(&mut c, neon, cover(ring - 0.8, k));
        }
        over(&mut c, [0.0; 3], cover(d - 1.4, k) * 0.55);
        over(&mut c, neon, cover(d - 0.6, k));
        let inside = cover(d + 0.9, k);
        over(&mut c, fill, inside);
        let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        *p = [byte(c[2]), byte(c[1]), byte(c[0]), byte(c[3])];
    }
    (image, (TIP * k).round() as i32)
}

/// 1 inside, 0 outside, smooth over one pixel.
fn cover(d: f32, k: f32) -> f32 {
    (0.5 - d * k).clamp(0.0, 1.0)
}

fn over(c: &mut [f32; 4], rgb: [f32; 3], a: f32) {
    (0..3).for_each(|i| c[i] = rgb[i] * a + c[i] * (1.0 - a));
    c[3] = a + c[3] * (1.0 - a);
}

/// Distance to the arrow's outline, negative inside.
fn distance(x: f32, y: f32) -> f32 {
    let n = ARROW.len();
    let (mut nearest, mut inside) = (f32::MAX, false);
    for i in 0..n {
        let ((ax, ay), (bx, by)) = (ARROW[i], ARROW[(i + 1) % n]);
        let (ex, ey, px, py) = (bx - ax, by - ay, x - ax, y - ay);
        let t = ((px * ex + py * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        nearest = nearest.min(((px - ex * t).powi(2) + (py - ey * t).powi(2)).sqrt());
        if (ay > y) != (by > y) && x < ex * (y - ay) / ey + ax {
            inside = !inside;
        }
    }
    if inside { -nearest } else { nearest }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tip_is_visible_and_far_corners_are_clear() {
        for size in [32, 48, 80, 128] {
            for link in [false, true] {
                let (image, tip) = draw(size, link, Rgb(255, 26, 54));
                let at = |x: i32, y: i32| image.px[(y * size + x) as usize];
                assert!(at(tip, tip)[3] > 200, "size {size}");
                assert_eq!(at(size - 1, 0), [0; 4]);
                assert_eq!(at(0, size - 1), [0; 4]);
                assert!(image.px.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])));
            }
        }
    }
}
