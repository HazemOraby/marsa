//! Dock geometry in physical pixels, relative to the dock window.
use crate::style::Style;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn offset(self, dx: i32, dy: i32) -> Self {
        Self { x: self.x + dx, y: self.y + dy, ..self }
    }
}

/// Extra gap around the line between pinned and other running apps, at 100% scaling.
const SEPARATOR: f32 = 14.0;
/// Room above the largest icon for its name.
const LABEL_SPACE: f32 = 44.0;
/// Bounce of an icon when its app is launched.
pub const LAUNCH_HOP: f32 = 28.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Contents {
    pub icons: usize,
    /// Icons before each separator line, if there is one.
    pub separators: [Option<usize>; 2],
    /// The self-tests use a wide bar so there is glass to measure next to the icon.
    pub min_bar_width: f32,
}

/// The dock at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub scale: f32,
    pub width: i32,
    pub height: i32,
    pub bar: Rect,
    pub corner_radius: f32,
    pub icon_base: f32,
    pub icon_max: i32,
    pub icon_bottom: f32,
    pub influence_radius: f32,
    contents: Contents,
    gap: f32,
    padding: f32,
    separator: f32,
    first_left: f32,
}

/// The dock at one moment of its animation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose {
    pub bar_left: f32,
    pub bar_right: f32,
    /// Horizontal centre and size of each icon.
    pub icons: Vec<(f32, f32)>,
    pub separator_x: [Option<f32>; 2],
}

impl Layout {
    pub fn new(s: &Style, dpi: u32, contents: Contents) -> Self {
        let k = dpi as f32 / 96.0;
        let px = |v: f32| (v * k).round() as i32;
        let n = contents.icons as f32;
        let separators = contents.separators.iter().flatten().count() as f32 * SEPARATOR;
        let content = n * s.icon_size + (n - 1.0).max(0.0) * s.spacing + separators;
        let bar_width = (content + 2.0 * s.padding).max(contents.min_bar_width);

        // Leave room for the spring to bounce past the largest size without being cut off.
        let growth = (s.magnification - 1.0) * (1.0 + s.spring.overshoot() + 0.03);
        // Icons within the radius grow by half the maximum on average; one more for rounding.
        let near = (s.influence_radius / (s.icon_size + s.spacing) + 1.0).min(n);
        let widest = content + near * growth * (s.icon_size + s.spacing) + 2.0 * s.padding;
        let side = px((widest - bar_width).max(0.0));

        let tallest = s.icon_size * (1.0 + growth) + s.padding;
        let above = (tallest - s.bar_height()).max(0.0).max(LAUNCH_HOP) + LABEL_SPACE;
        let (bar_w, bar_h, headroom) = (px(bar_width), px(s.bar_height()), px(above));
        Self {
            scale: k,
            width: bar_w + 2 * side,
            height: headroom + bar_h + px(s.margin_bottom),
            bar: Rect { x: side, y: headroom, w: bar_w, h: bar_h },
            // More than half the height would not be a rounded rectangle any more.
            corner_radius: s.corner_radius.min(s.bar_height() / 2.0) * k,
            icon_base: s.icon_size * k,
            icon_max: px(s.icon_size * s.magnification),
            icon_bottom: (headroom + bar_h) as f32 - s.padding * k,
            influence_radius: s.influence_radius * k,
            contents,
            gap: s.spacing * k,
            padding: s.padding * k,
            separator: SEPARATOR * k,
            first_left: side as f32 + (bar_w as f32 - content * k) / 2.0,
        }
    }

    pub fn bar_bottom(&self) -> i32 {
        self.bar.y + self.bar.h
    }

    /// Centre of an icon at rest.
    pub fn center(&self, i: usize) -> f32 {
        let before = self.contents.separators.iter().flatten().filter(|s| i >= **s).count();
        let extra = before as f32 * self.separator;
        self.first_left + self.icon_base * (i as f32 + 0.5) + self.gap * i as f32 + extra
    }

    /// Places the icons for these scales. Gaps grow with their icons, like on a Mac, and
    /// whatever is under `pointer` stays under it, so the row never slides away from the mouse.
    pub fn pose(&self, scales: &[f32], pointer: f32) -> Pose {
        let pitch = self.icon_base + self.gap;
        let rest = |i: usize| self.center(i) - pitch / 2.0;
        let mut icons = Vec::with_capacity(scales.len());
        let mut x = rest(0);
        let mut shift = None;
        let mut separator_x = [None; 2];
        for (i, scale) in scales.iter().enumerate() {
            for (line, place) in self.contents.separators.iter().zip(&mut separator_x) {
                if *line == Some(i) {
                    *place = Some(x + self.separator / 2.0);
                    x += self.separator;
                }
            }
            let into = pointer - rest(i);
            if shift.is_none() && into < pitch {
                shift = Some(if into < 0.0 { rest(i) - x } else { pointer - (x + into * scale) });
            }
            icons.push((x + pitch * scale / 2.0, self.icon_base * scale));
            x += pitch * scale;
        }
        let end = scales.len().checked_sub(1).map_or(x, |last| rest(last) + pitch);
        let shift = shift.unwrap_or(end - x);
        icons.iter_mut().for_each(|i| i.0 += shift);
        let edge = |i: Option<&(f32, f32)>, side: f32| i.map(|i| i.0 + side * (i.1 / 2.0 + self.padding));
        let (left, right) = (self.bar.x as f32, (self.bar.x + self.bar.w) as f32);
        Pose {
            bar_left: edge(icons.first(), -1.0).map_or(left, |x| x.min(left)),
            bar_right: edge(icons.last(), 1.0).map_or(right, |x| x.max(right)),
            icons,
            separator_x: separator_x.map(|x| x.map(|x| x + shift)),
        }
    }

    /// Screen area of one icon, lifted by `lift` pixels.
    pub fn icon_rect(&self, (center, size): (f32, f32), lift: f32) -> Rect {
        let (left, top) = ((center - size / 2.0).floor(), (self.icon_bottom - size - lift).floor());
        Rect { x: left as i32, y: top as i32, w: size.ceil() as i32 + 1, h: size.ceil() as i32 + 1 }
    }
}

impl Pose {
    /// The icon at this horizontal position. Gaps count for the nearest icon.
    pub fn icon_at(&self, x: f32) -> Option<usize> {
        if x < self.bar_left || x > self.bar_right {
            return None;
        }
        let distance = |&(c, size): &(f32, f32)| ((x - c).abs() - size / 2.0).max(0.0);
        let (i, icon) = self.icons.iter().enumerate().min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))?;
        (distance(icon) <= icon.1 / 2.0).then_some(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spring::SpringParams;
    use crate::style::Rgb;

    fn style() -> Style {
        Style {
            lens: false,
            tint: Rgb(0, 0, 0),
            tint_opacity: 0.5,
            blur: 0.0,
            saturation: 1.0,
            shine: 0.0,
            corner_radius: 22.0,
            border_color: Rgb(255, 255, 255),
            border_opacity: 0.2,
            border_thickness: 1.0,
            icon_size: 48.0,
            spacing: 8.0,
            padding: 8.0,
            margin_bottom: 12.0,
            magnification: 2.0,
            influence_radius: 140.0,
            tiles: false,
            spring: SpringParams::default(),
        }
    }

    fn row(icons: usize) -> Contents {
        Contents { icons, ..Default::default() }
    }

    #[test]
    fn nothing_ever_leaves_the_window() {
        for dpi in [96, 120, 144, 192, 240] {
            for (damping, icon_size, magnification, radius) in
                [(26.0, 48.0, 1.6, 140.0), (9.0, 48.0, 2.0, 140.0), (26.0, 24.0, 2.5, 400.0), (12.0, 96.0, 1.0, 40.0)]
            {
                let spring = SpringParams { damping, ..Default::default() };
                let s = Style { spring, icon_size, magnification, influence_radius: radius, ..style() };
                for n in [1, 2, 7, 20] {
                    let l = Layout::new(
                        &s,
                        dpi,
                        Contents { icons: n, separators: [(n > 3).then_some(3), (n > 5).then_some(5)], ..row(n) },
                    );
                    let peak = 1.0 + spring.overshoot();
                    for step in 0..=60 {
                        let p = l.bar.x as f32 + l.bar.w as f32 * step as f32 / 60.0;
                        let scale = |i| {
                            1.0 + (crate::magnify::scale_at(p - l.center(i), l.influence_radius, magnification) - 1.0)
                                * peak
                        };
                        let scales: Vec<f32> = (0..n).map(scale).collect();
                        let pose = l.pose(&scales, p);
                        assert!(
                            pose.bar_left >= -1.0 && pose.bar_right <= l.width as f32 + 1.0,
                            "{n} icons, {dpi} dpi, {s:?}"
                        );
                        for i in &pose.icons {
                            assert!(l.icon_rect(*i, 0.0).y >= 0);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn icon_under_the_pointer_stays_there_and_none_overlap() {
        let l = Layout::new(&style(), 96, Contents { icons: 8, separators: [Some(5), Some(7)], ..row(8) });
        for i in 0..8 {
            let p = l.center(i);
            let scales: Vec<f32> =
                (0..8).map(|j| crate::magnify::scale_at(p - l.center(j), l.influence_radius, 2.0)).collect();
            let pose = l.pose(&scales, p);
            assert!((pose.icons[i].0 - p).abs() < 0.01);
            assert_eq!(pose.icon_at(p), Some(i));
            for w in pose.icons.windows(2) {
                assert!(w[1].0 - w[1].1 / 2.0 > w[0].0 + w[0].1 / 2.0);
            }
        }
    }

    #[test]
    fn at_rest_the_pointer_does_not_matter() {
        let l = Layout::new(&style(), 96, row(5));
        let rest = l.pose(&[1.0; 5], 0.0);
        assert_eq!((rest.bar_left, rest.bar_right), (l.bar.x as f32, (l.bar.x + l.bar.w) as f32));
        for p in [100.0, 200.0, 1e6] {
            let other = l.pose(&[1.0; 5], p);
            assert!(rest.icons.iter().zip(&other.icons).all(|(a, b)| (a.0 - b.0).abs() < 0.01));
        }
        assert_eq!(l.pose(&[], 5.0).icons.len(), 0);
    }

    #[test]
    fn huge_corner_radius_becomes_a_pill() {
        let l = Layout::new(&Style { corner_radius: 500.0, ..style() }, 96, row(1));
        assert_eq!(l.corner_radius, l.bar.h as f32 / 2.0);
    }
}
