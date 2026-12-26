//! Spreads windows over the screen so that none hides another.
use crate::layout::Rect;

/// Every window keeps its shape and all shrink by the same factor. Windows stay roughly
/// where they were: rows from top to bottom, and inside a row from left to right.
/// `label` is the room under each window for its title.
pub fn spread(windows: &[Rect], area: Rect, gap: i32, label: i32) -> Vec<Rect> {
    let n = windows.len();
    if n == 0 || area.w <= 0 || area.h <= 0 {
        return vec![];
    }
    let middle = |i: &usize| (2 * windows[*i].x + windows[*i].w, 2 * windows[*i].y + windows[*i].h);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|i| middle(i).1);

    let mut best: Option<(f32, Vec<Vec<usize>>)> = None;
    for rows in 1..=n {
        let mut plan: Vec<Vec<usize>> = (0..rows).map(|r| order[r * n / rows..(r + 1) * n / rows].to_vec()).collect();
        plan.iter_mut().for_each(|row| row.sort_by_key(|i| middle(i).0));
        let scale = scale_of(&plan, windows, area, gap, label);
        if best.as_ref().is_none_or(|b| scale > b.0) {
            best = Some((scale, plan));
        }
    }
    let (scale, plan) = best.expect("there is at least one row");

    let size = |i: usize| {
        let w = windows[i];
        (((w.w as f32 * scale) as i32).max(1), ((w.h as f32 * scale) as i32).max(1))
    };
    let height = |row: &Vec<usize>| row.iter().map(|i| size(*i).1).max().unwrap_or(0);
    let total: i32 = plan.iter().map(|r| height(r) + label).sum::<i32>() + gap * (plan.len() as i32 - 1);
    let mut y = area.y + (area.h - total) / 2;
    let mut out = vec![Rect::default(); n];
    for row in &plan {
        let wide: i32 = row.iter().map(|i| size(*i).0).sum::<i32>() + gap * (row.len() as i32 - 1);
        let mut x = area.x + (area.w - wide) / 2;
        for &i in row {
            let (w, h) = size(i);
            out[i] = Rect { x, y: y + (height(row) - h) / 2, w, h };
            x += w + gap;
        }
        y += height(row) + label + gap;
    }
    out
}

/// The largest scale at which this plan fits. Windows never grow.
fn scale_of(plan: &[Vec<usize>], windows: &[Rect], area: Rect, gap: i32, label: i32) -> f32 {
    let mut scale = 0.92f32;
    let mut tall = 0;
    for row in plan {
        let wide: i32 = row.iter().map(|i| windows[*i].w.max(1)).sum();
        tall += row.iter().map(|i| windows[*i].h.max(1)).max().unwrap_or(1);
        scale = scale.min((area.w - gap * (row.len() as i32 - 1)).max(1) as f32 / wide as f32);
    }
    let room = area.h - label * plan.len() as i32 - gap * (plan.len() as i32 - 1);
    scale.min(room.max(1) as f32 / tall as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 100, y: 50, w: 1800, h: 900 };

    #[test]
    fn windows_fit_keep_their_shape_and_never_overlap() {
        for n in [1usize, 2, 3, 7, 16, 30] {
            let windows: Vec<Rect> = (0..n as i32)
                .map(|i| Rect { x: i * 37 % 900, y: i * 91 % 500, w: 400 + i * 173 % 1500, h: 300 + i * 119 % 800 })
                .collect();
            let out = spread(&windows, AREA, 20, 30);
            assert_eq!(out.len(), n);
            for (i, a) in out.iter().enumerate() {
                assert!(a.x >= AREA.x && a.x + a.w <= AREA.x + AREA.w, "{n}: {a:?}");
                assert!(a.y >= AREA.y && a.y + a.h + 30 <= AREA.y + AREA.h, "{n}: {a:?}");
                let shape = |r: &Rect| r.w as f32 / r.h as f32;
                assert!((shape(a) / shape(&windows[i]) - 1.0).abs() < 0.08);
                for b in &out[i + 1..] {
                    assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y);
                }
            }
        }
        assert!(spread(&[], AREA, 20, 30).is_empty());
    }

    #[test]
    fn neighbours_stay_neighbours() {
        let half = |x| Rect { x, y: 0, w: 900, h: 900 };
        let out = spread(&[half(900), half(0)], AREA, 20, 30);
        assert!(out[1].x < out[0].x);
    }
}
