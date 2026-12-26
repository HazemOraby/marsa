//! Lays out window previews in centred rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const PREVIEW: f32 = 128.0;
pub const HEAD: f32 = 32.0;
pub const GAP: f32 = 10.0;
pub const MARGIN: f32 = 14.0;
/// Space between a card's edge and its preview.
pub const INSET: f32 = 8.0;

/// `aspects` are width / height of the windows. Returns the cards and the total size,
/// everything at 100% scaling.
pub fn layout(aspects: &[f32], max_width: f32) -> (Vec<Card>, (f32, f32)) {
    let room = max_width - 2.0 * MARGIN;
    let h = HEAD + PREVIEW + INSET;
    let mut rows: Vec<(usize, f32)> = vec![];
    let widths: Vec<f32> = aspects
        .iter()
        .map(|a| if a.is_finite() { (PREVIEW * a).clamp(110.0, 236.0) + 2.0 * INSET } else { 180.0 })
        .collect();
    for w in &widths {
        match rows.last_mut() {
            Some((n, used)) if *used + GAP + w <= room => {
                *n += 1;
                *used += GAP + w;
            }
            _ => rows.push((1, *w)),
        }
    }
    let widest = rows.iter().fold(0.0f32, |m, r| m.max(r.1));
    let mut cards = vec![];
    let mut widths = widths.into_iter();
    for (i, (n, used)) in rows.iter().enumerate() {
        let mut x = MARGIN + (widest - used) / 2.0;
        for w in widths.by_ref().take(*n) {
            cards.push(Card { x, y: MARGIN + i as f32 * (h + GAP), w, h });
            x += w + GAP;
        }
    }
    let total = rows.len() as f32 * (h + GAP) - GAP;
    (cards, (widest + 2.0 * MARGIN, total.max(0.0) + 2.0 * MARGIN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_and_stays_inside() {
        for n in [1, 3, 9, 30] {
            let aspects: Vec<f32> = (0..n).map(|i| [1.78, 0.5, 5.0, f32::NAN][i % 4]).collect();
            let (cards, (w, h)) = layout(&aspects, 1200.0);
            assert_eq!(cards.len(), n);
            assert!(w <= 1200.0);
            for (i, a) in cards.iter().enumerate() {
                assert!(a.x >= 0.0 && a.x + a.w <= w && a.y + a.h <= h);
                for b in &cards[i + 1..] {
                    assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y);
                }
            }
        }
        assert!(layout(&[], 1200.0).0.is_empty());
    }
}
