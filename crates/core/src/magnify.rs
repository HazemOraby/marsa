/// Icon scale for a pointer `distance` away: `max` underneath it, easing to 1.0 at `radius`.
pub fn scale_at(distance: f32, radius: f32, max: f32) -> f32 {
    let t = (distance.abs() / radius).min(1.0);
    1.0 + (max - 1.0) * 0.5 * (1.0 + (std::f32::consts::PI * t).cos())
}

#[cfg(test)]
mod tests {
    use super::scale_at;

    #[test]
    fn peaks_under_pointer_and_fades_to_one() {
        assert_eq!(scale_at(0.0, 140.0, 2.0), 2.0);
        assert!((scale_at(140.0, 140.0, 2.0) - 1.0).abs() < 1e-6);
        assert!((scale_at(900.0, 140.0, 2.0) - 1.0).abs() < 1e-6);
        assert_eq!(scale_at(-50.0, 140.0, 2.0), scale_at(50.0, 140.0, 2.0));
    }
}
