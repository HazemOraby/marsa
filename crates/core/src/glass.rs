//! Liquid glass: bends and tints a picture of what is behind it, like a thick lens with
//! rounded edges. Plain pixel maths, done once when a surface appears or the wallpaper
//! changes, never per frame.
use crate::layout::Rect;
use crate::style::Rgb;

/// BGRA pixels, top row first.
#[derive(Clone, Default)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<[u8; 4]>,
}

impl Image {
    pub fn new(w: i32, h: i32) -> Self {
        Self { w, h, px: vec![[0; 4]; (w.max(0) * h.max(0)) as usize] }
    }

    fn at(&self, x: i32, y: i32) -> [f32; 3] {
        let p = self.px[(y.clamp(0, self.h - 1) * self.w + x.clamp(0, self.w - 1)) as usize];
        [p[0] as f32, p[1] as f32, p[2] as f32]
    }

    fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let (a, b) = (self.at(x0, y0), self.at(x0 + 1, y0));
        let (c, d) = (self.at(x0, y0 + 1), self.at(x0 + 1, y0 + 1));
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }

    /// A picture `n` times smaller, each pixel the average of the ones it replaces.
    pub fn shrink(&self, n: i32) -> Self {
        if n <= 1 {
            return self.clone();
        }
        let mut out = Self::new((self.w / n).max(1), (self.h / n).max(1));
        for y in 0..out.h {
            for x in 0..out.w {
                let mut sum = [0u32; 3];
                let mut count = 0;
                for row in y * n..((y + 1) * n).min(self.h) {
                    let start = (row * self.w + x * n) as usize;
                    let end = (row * self.w + ((x + 1) * n).min(self.w)) as usize;
                    for p in &self.px[start..end] {
                        (0..3).for_each(|c| sum[c] += p[c] as u32);
                        count += 1;
                    }
                }
                let mean = |c: usize| (sum[c] / count.max(1)) as u8;
                out.px[(y * out.w + x) as usize] = [mean(0), mean(1), mean(2), 255];
            }
        }
        out
    }

    /// Average brightness, 0-1.
    pub fn brightness(&self) -> f32 {
        let sum: f64 = self.px.iter().map(|p| 0.0722 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.2126 * p[2] as f64).sum();
        (sum / self.px.len().max(1) as f64 / 255.0) as f32
    }

    /// Softens in place. Three box passes are very close to a real Gaussian blur.
    pub fn blur(&mut self, radius: f32) {
        let r = (radius * 0.6).round() as i32;
        if r < 1 || self.px.is_empty() {
            return;
        }
        let mut other = self.px.clone();
        for _ in 0..3 {
            box_pass(&self.px, &mut other, self.w as usize, self.h as usize, r as usize);
            // Written transposed, so the second pass handles the columns.
            box_pass(&other, &mut self.px, self.h as usize, self.w as usize, r as usize);
        }
    }
}

/// Averages along rows and writes the result transposed.
fn box_pass(from: &[[u8; 4]], to: &mut [[u8; 4]], w: usize, h: usize, r: usize) {
    let n = (2 * r + 1) as u32;
    for y in 0..h {
        let row = &from[y * w..(y + 1) * w];
        let mut sum = [0u32; 3];
        for i in 0..=2 * r {
            let p = row[i.saturating_sub(r).min(w - 1)];
            (0..3).for_each(|c| sum[c] += p[c] as u32);
        }
        for x in 0..w {
            to[x * h + y] =
                [((sum[0] + n / 2) / n) as u8, ((sum[1] + n / 2) / n) as u8, ((sum[2] + n / 2) / n) as u8, 255];
            let (add, sub) = (row[(x + r + 1).min(w - 1)], row[x.saturating_sub(r)]);
            (0..3).for_each(|c| sum[c] = sum[c] + add[c] as u32 - sub[c] as u32);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    pub tint: Rgb,
    pub tint_opacity: f32,
    pub saturation: f32,
    /// Width of the curved edge in pixels.
    pub bezel: f32,
    /// How far the edge bends the picture, as a multiple of `bezel`.
    pub refraction: f32,
    /// Brightness of the light on the rim, 0-1.
    pub shine: f32,
    /// Rim width in pixels.
    pub rim: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub rect: Rect,
    pub radius: f32,
}

/// Distance to the edge (negative inside) and the outward direction there.
fn edge(s: &Shape, x: f32, y: f32) -> (f32, f32, f32) {
    let (hw, hh) = (s.rect.w as f32 / 2.0, s.rect.h as f32 / 2.0);
    let (px, py) = (x - s.rect.x as f32 - hw, y - s.rect.y as f32 - hh);
    let r = s.radius.min(hw).min(hh);
    let (qx, qy) = (px.abs() - hw + r, py.abs() - hh + r);
    let (sx, sy) = (px.signum(), py.signum());
    if qx > 0.0 && qy > 0.0 {
        let len = (qx * qx + qy * qy).sqrt();
        (len - r, sx * qx / len, sy * qy / len)
    } else if qx > qy {
        (qx - r, sx, 0.0)
    } else {
        (qy - r, 0.0, sy)
    }
}

/// Draws glass shapes over `behind` into a transparent picture of `w` by `h` pixels.
/// `behind` may be larger; `origin` is where the picture's corner lies in it.
/// The result has premultiplied alpha.
pub fn render(behind: &Image, origin: (i32, i32), w: i32, h: i32, shapes: &[Shape], g: &Glass) -> Image {
    let mut out = Image::new(w, h);
    if behind.px.is_empty() {
        return out;
    }
    let tint = [g.tint.2 as f32, g.tint.1 as f32, g.tint.0 as f32];
    for s in shapes {
        let r = s.rect;
        for y in r.y.max(0)..(r.y + r.h).min(h) {
            for x in r.x.max(0)..(r.x + r.w).min(w) {
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let (d, nx, ny) = edge(s, cx, cy);
                let cover = (0.5 - d).clamp(0.0, 1.0);
                if cover == 0.0 {
                    continue;
                }
                let depth = -d;
                // The flat middle, which is most of a large panel, needs no lens maths.
                let flat = depth >= g.bezel && depth > g.rim + 1.0;
                // Strongest at the very edge, gone where the surface becomes flat.
                let t = (1.0 - depth / g.bezel.max(1.0)).clamp(0.0, 1.0);
                let bend = g.refraction * g.bezel * t * t * t;
                let at = (cx - nx * bend + origin.0 as f32 - 0.5, cy - ny * bend + origin.1 as f32 - 0.5);
                let mut c = if flat { behind.at(x + origin.0, y + origin.1) } else { behind.sample(at.0, at.1) };

                let grey = 0.0722 * c[0] + 0.7152 * c[1] + 0.2126 * c[2];
                // Light comes from the upper left and leaves through the lower right.
                let facing = -(nx * 0.45 + ny * 0.89);
                let light = if facing > 0.0 { facing * facing } else { 0.55 * facing * facing };
                let rim = (1.0 - (depth - 0.5).max(0.0) / g.rim.max(0.5)).clamp(0.0, 1.0);
                let glow = g.shine * (rim * (0.14 + 0.72 * light) + t * t * 0.13 * light);
                for i in 0..3 {
                    let v = (grey + (c[i] - grey) * g.saturation).clamp(0.0, 255.0);
                    let v = v + (tint[i] - v) * g.tint_opacity;
                    c[i] = (v + (255.0 - v) * glow.min(1.0)).clamp(0.0, 255.0) * cover;
                }
                let p = &mut out.px[(y * w + x) as usize];
                // Later shapes lie on top of earlier ones.
                let mix = |new: f32, old: u8| (new + old as f32 * (1.0 - cover)).round().min(255.0) as u8;
                *p = [mix(c[0], p[0]), mix(c[1], p[1]), mix(c[2], p[2]), mix(cover * 255.0, p[3])];
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Glass = Glass {
        tint: Rgb(0, 0, 0),
        tint_opacity: 0.0,
        saturation: 1.0,
        bezel: 20.0,
        refraction: 0.0,
        shine: 0.0,
        rim: 1.0,
    };

    fn stripes(w: i32, h: i32) -> Image {
        let mut i = Image::new(w, h);
        for (n, p) in i.px.iter_mut().enumerate() {
            let v = if (n as i32 % w) < w / 2 { 0 } else { 200 };
            *p = [v, v, v, 255];
        }
        i
    }

    fn whole(w: i32, h: i32, radius: f32) -> Shape {
        Shape { rect: Rect { x: 0, y: 0, w, h }, radius }
    }

    #[test]
    fn clear_glass_shows_exactly_what_is_behind() {
        let b = stripes(80, 40);
        let o = render(&b, (0, 0), 80, 40, &[whole(80, 40, 10.0)], &PLAIN);
        assert_eq!(o.px[20 * 80 + 10], [0, 0, 0, 255]);
        assert_eq!(o.px[20 * 80 + 70], [200, 200, 200, 255]);
        assert_eq!(o.px[0], [0; 4], "outside the rounded corner");
    }

    #[test]
    fn edges_bend_and_the_middle_does_not() {
        let mut b = Image::new(100, 60);
        (0..60).for_each(|y| (0..100).for_each(|x| b.px[y * 100 + x] = [y as u8 * 4, 0, 0, 255]));
        let g = Glass { refraction: 1.0, ..PLAIN };
        let o = render(&b, (0, 0), 100, 60, &[whole(100, 60, 8.0)], &g);
        assert_eq!(o.px[30 * 100 + 50][0], 120);
        assert!(o.px[100 + 50][0] > 40, "the rim shows rows from further in");
    }

    #[test]
    fn premultiplied_and_inside_bounds() {
        let g = Glass { shine: 1.0, refraction: 2.0, tint_opacity: 0.3, saturation: 2.0, ..PLAIN };
        let shapes = [Shape { rect: Rect { x: -10, y: -5, w: 60, h: 90 }, radius: 99.0 }, whole(3, 1, 9.0)];
        let o = render(&stripes(50, 50), (5, 5), 40, 40, &shapes, &g);
        assert!(o.px.iter().all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    }

    #[test]
    fn shrinking_averages() {
        let small = stripes(90, 9).shrink(3);
        assert_eq!((small.w, small.h), (30, 3));
        assert_eq!((small.px[0][0], small.px[29][0]), (0, 200));
        assert_eq!(stripes(2, 2).shrink(5).px.len(), 1);
    }

    #[test]
    fn blur_keeps_brightness_and_softens() {
        let mut b = stripes(200, 30);
        let before = b.brightness();
        b.blur(8.0);
        assert!((b.brightness() - before).abs() < 0.01);
        let edge = b.px[15 * 200 + 100][0];
        assert!((60..140).contains(&edge), "{edge}");
        Image::new(0, 0).blur(5.0);
        stripes(3, 2).blur(20.0);
    }
}
