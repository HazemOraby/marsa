//! Damped spring. Settles exactly on its target so the render loop can stop.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
}

impl SpringParams {
    /// Below 1.0 the spring bounces past its target.
    pub fn damping_ratio(&self) -> f32 {
        self.damping / (2.0 * (self.stiffness * self.mass).sqrt())
    }

    /// How far it bounces past, as a fraction of the distance travelled.
    pub fn overshoot(&self) -> f32 {
        let z = self.damping_ratio();
        if z >= 1.0 { 0.0 } else { (-std::f32::consts::PI * z / (1.0 - z * z).sqrt()).exp() }
    }
}

impl Default for SpringParams {
    fn default() -> Self {
        Self { stiffness: 320.0, damping: 26.0, mass: 1.0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

const SUBSTEP: f32 = 1.0 / 480.0;
/// A stalled frame must not become one huge jump.
const MAX_DT: f32 = 0.05;
const REST_DISTANCE: f32 = 0.001;
const REST_VELOCITY: f32 = 0.01;

impl Spring {
    pub fn at_rest(value: f32) -> Self {
        Self { value, velocity: 0.0, target: value }
    }

    pub fn is_settled(&self) -> bool {
        self.value == self.target && self.velocity == 0.0
    }

    pub fn snap(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }

    pub fn step(&mut self, dt: f32, p: &SpringParams) {
        let mut left = dt.clamp(0.0, MAX_DT);
        while left > 0.0 {
            let h = left.min(SUBSTEP);
            let force = -p.stiffness * (self.value - self.target) - p.damping * self.velocity;
            self.velocity += force / p.mass * h;
            self.value += self.velocity * h;
            left -= h;
        }
        if (self.value - self.target).abs() < REST_DISTANCE && self.velocity.abs() < REST_VELOCITY {
            self.snap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle_time(hz: f32) -> f32 {
        let mut s = Spring::at_rest(1.0);
        s.target = 2.0;
        let mut t = 0.0;
        while !s.is_settled() {
            s.step(1.0 / hz, &SpringParams::default());
            t += 1.0 / hz;
            assert!(t < 3.0, "never settled at {hz} Hz");
        }
        t
    }

    #[test]
    fn settles_exactly_at_common_refresh_rates() {
        for hz in [30.0, 60.0, 120.0, 144.0, 240.0] {
            assert!(settle_time(hz) < 1.0);
        }
    }

    #[test]
    fn motion_does_not_depend_on_refresh_rate() {
        let run = |hz: u32| {
            let mut s = Spring::at_rest(0.0);
            s.target = 1.0;
            (0..hz / 10).for_each(|_| s.step(1.0 / hz as f32, &SpringParams::default()));
            s.value
        };
        assert!((run(60) - run(240)).abs() < 0.02);
    }

    #[test]
    fn predicted_overshoot_covers_the_real_one() {
        for damping in [8.0, 14.0, 26.0, 60.0] {
            let p = SpringParams { damping, ..Default::default() };
            let mut s = Spring::at_rest(0.0);
            s.target = 1.0;
            let mut peak = 0.0f32;
            for _ in 0..2000 {
                s.step(1.0 / 240.0, &p);
                peak = peak.max(s.value);
            }
            assert!(peak - 1.0 <= p.overshoot() + 0.02, "damping {damping}: {peak}");
        }
    }

    #[test]
    fn long_stall_stays_stable() {
        let mut s = Spring::at_rest(1.0);
        s.target = 2.0;
        s.step(10.0, &SpringParams::default());
        assert!(s.value.is_finite() && (0.5..3.0).contains(&s.value));
    }
}
