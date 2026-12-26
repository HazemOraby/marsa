//! Places for windows: halves, quarters and thirds of a screen, reached with arrow keys.
use crate::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Share {
    Half,
    TwoThirds,
    Third,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Left(Share),
    Middle,
    Right(Share),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Full,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    /// Wherever the user put it.
    Free,
    Maximized,
    Minimized,
    Part(Column, Row),
}

/// Where an arrow key sends a window. The same key again changes the width.
pub fn next(zone: Zone, side: Side) -> Zone {
    use Column::*;
    use Share::*;
    use Zone::*;
    let wider = |s| match s {
        Half => TwoThirds,
        TwoThirds => Third,
        Third => Half,
    };
    match (zone, side) {
        (Part(Left(Third), row), Side::Right) | (Part(Right(Third), row), Side::Left) => Part(Middle, row),
        (Part(Middle, row), Side::Left) => Part(Left(Third), row),
        (Part(Middle, row), Side::Right) => Part(Right(Third), row),
        (Part(Left(s), row), Side::Left) => Part(Left(wider(s)), row),
        (Part(Right(s), row), Side::Right) => Part(Right(wider(s)), row),
        (Part(_, row), Side::Left) => Part(Left(Half), row),
        (Part(_, row), Side::Right) => Part(Right(Half), row),
        (_, Side::Left) => Part(Left(Half), Row::Full),
        (_, Side::Right) => Part(Right(Half), Row::Full),
        (Part(c, Row::Full), Side::Up) => Part(c, Row::Top),
        (Part(c, Row::Bottom), Side::Up) | (Part(c, Row::Top), Side::Down) => Part(c, Row::Full),
        (_, Side::Up) => Maximized,
        (Part(c, Row::Full), Side::Down) => Part(c, Row::Bottom),
        (Part(_, Row::Bottom) | Maximized, Side::Down) => Free,
        (Free | Minimized, Side::Down) => Minimized,
    }
}

/// The area of a part of `work`, with `gap` around it and between neighbours.
pub fn place(column: Column, row: Row, work: Rect, gap: i32) -> Rect {
    use Share::*;
    let part = |s| match s {
        Half => 1.0 / 2.0,
        TwoThirds => 2.0 / 3.0,
        Third => 1.0 / 3.0,
    };
    let (x0, x1) = match column {
        Column::Left(s) => (0.0, part(s)),
        Column::Middle => (1.0 / 3.0, 2.0 / 3.0),
        Column::Right(s) => (1.0 - part(s), 1.0),
    };
    let (y0, y1) = match row {
        Row::Full => (0.0, 1.0),
        Row::Top => (0.0, 0.5),
        Row::Bottom => (0.5, 1.0),
    };
    let at = |from: i32, size: i32, k: f32| from + gap + ((size - gap) as f32 * k).round() as i32;
    let (left, top) = (at(work.x, work.w, x0), at(work.y, work.h, y0));
    let (right, bottom) = (at(work.x, work.w, x1) - gap, at(work.y, work.h, y1) - gap);
    Rect { x: left, y: top, w: right - left, h: bottom - top }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Column::*;
    use Share::*;
    use Side::{Down, Up};
    use Zone::*;

    const WORK: Rect = Rect { x: 10, y: 20, w: 1000, h: 800 };

    #[test]
    fn neighbours_share_one_gap_and_fill_the_screen() {
        for pair in [(Left(Half), Right(Half)), (Left(TwoThirds), Right(Third)), (Left(Third), Middle)] {
            let (a, b) = (place(pair.0, Row::Full, WORK, 8), place(pair.1, Row::Full, WORK, 8));
            assert_eq!((a.x, a.y, a.h), (18, 28, 784));
            assert_eq!(b.x - (a.x + a.w), 8);
        }
        let right = place(Right(Third), Row::Bottom, WORK, 8);
        assert_eq!((right.x + right.w, right.y + right.h), (1002, 812));
        assert_eq!(place(Left(Half), Row::Full, WORK, 0), Rect { w: 500, ..WORK });
    }

    #[test]
    fn keys_reach_every_place() {
        let go = |keys: &[Side]| keys.iter().fold(Free, |z, k| next(z, *k));
        let (l, r) = (Side::Left, Side::Right);
        assert_eq!(go(&[l]), Part(Left(Half), Row::Full));
        assert_eq!(go(&[l, l, l]), Part(Left(Third), Row::Full));
        assert_eq!(go(&[l, l, l, r]), Part(Middle, Row::Full));
        assert_eq!(go(&[l, l, l, r, r]), Part(Right(Third), Row::Full));
        assert_eq!(go(&[l, l, l, l]), go(&[l]));
        assert_eq!(go(&[r, Up]), Part(Right(Half), Row::Top));
        assert_eq!(go(&[r, Up, l]), Part(Left(Half), Row::Top));
        assert_eq!(go(&[r, Up, Up]), Maximized);
        assert_eq!(go(&[r, Up, Down]), go(&[r]));
        assert_eq!(go(&[Up, Down]), Free);
        assert_eq!(go(&[r, Down, Down]), Free);
        assert_eq!(go(&[Down]), Minimized);
    }
}
