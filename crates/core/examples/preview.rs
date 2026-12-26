use marsa_core::{glass::*, layout::Rect, style::Rgb};
use std::io::Write;
fn main() {
    let (w, h) = (1000, 700);
    let raw = std::fs::read("/tmp/wall.raw").unwrap();
    let mut b = Image::new(w, h);
    for (i, p) in b.px.iter_mut().enumerate() {
        *p = [raw[i * 3 + 2], raw[i * 3 + 1], raw[i * 3], 255]
    }
    let t = std::time::Instant::now();
    let mut soft = b.clone();
    soft.blur(3.0);
    let r = |x, y, w, h, radius| Shape { rect: Rect { x, y, w, h }, radius };
    let shapes = [
        r(60, 40, 300, 130, 65.),
        r(60, 190, 300, 130, 65.),
        r(380, 40, 300, 280, 55.),
        r(60, 340, 140, 140, 70.),
        r(220, 340, 140, 140, 70.),
        r(380, 340, 140, 140, 70.),
        r(540, 340, 140, 140, 70.),
        r(60, 500, 620, 130, 55.),
    ];
    let g = Glass {
        tint: Rgb(10, 20, 32),
        tint_opacity: 0.16,
        saturation: 1.35,
        bezel: 46.,
        refraction: 1.0,
        shine: 0.75,
        rim: 3.5,
    };
    let o = render(&soft, (0, 0), w, h, &shapes, &g);
    eprintln!("{:?}", t.elapsed());
    let mut out = vec![];
    for (p, q) in o.px.iter().zip(&b.px) {
        for c in [2, 1, 0] {
            out.push((p[c] as u32 + q[c] as u32 * (255 - p[3] as u32) / 255) as u8)
        }
    }
    std::fs::File::create("/tmp/out.raw").unwrap().write_all(&out).unwrap();
}
