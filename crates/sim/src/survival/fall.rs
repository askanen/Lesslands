use crate::movement::world::Medium;

pub const SAFE_FALL: f32 = 3.0;
pub const MIN_FALL_EXCESS: f32 = 0.5;
pub const FALL_TOLERANCE: f32 = 1e-3;
pub const MAX_FALL_DISTANCE: f32 = 4096.0;

pub fn fall_damage(distance: f32) -> f32 {
    if distance.is_nan() {
        return 0.0;
    }
    let excess = distance.min(MAX_FALL_DISTANCE) - SAFE_FALL;
    if excess < MIN_FALL_EXCESS {
        0.0
    } else {
        (excess - FALL_TOLERANCE).ceil().max(1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FallTracker {
    peak: Option<f32>,
}

impl FallTracker {
    pub fn distance(&self, feet_y: f32) -> f32 {
        self.peak
            .map_or(0.0, |peak| (peak - feet_y).clamp(0.0, MAX_FALL_DISTANCE))
    }

    pub fn reset(&mut self) {
        self.peak = None;
    }

    pub fn observe(
        &mut self,
        before_y: f32,
        after_y: f32,
        on_ground: bool,
        medium: Medium,
    ) -> Option<f32> {
        if medium != Medium::Air || !before_y.is_finite() || !after_y.is_finite() {
            self.peak = None;
            return None;
        }
        if on_ground {
            let peak = self.peak.unwrap_or(before_y);
            self.peak = None;
            let distance = (peak - after_y).clamp(0.0, MAX_FALL_DISTANCE);
            return (distance > 0.0).then_some(distance);
        }
        let start = self.peak.unwrap_or(before_y);
        self.peak = Some(start.max(after_y));
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_starts_past_three_and_a_half_blocks() {
        assert_eq!(fall_damage(0.0), 0.0);
        assert_eq!(fall_damage(3.0), 0.0);
        assert_eq!(fall_damage(3.49), 0.0);
        assert_eq!(fall_damage(3.5), 1.0);
        assert_eq!(fall_damage(4.0), 1.0);
        assert_eq!(fall_damage(4.2), 2.0);
        assert_eq!(fall_damage(10.0), 7.0);
        assert_eq!(fall_damage(10.0004), 7.0);
        assert_eq!(fall_damage(23.0), 20.0);
        assert_eq!(fall_damage(f32::NAN), 0.0);
        assert_eq!(fall_damage(-5.0), 0.0);
        assert_eq!(fall_damage(f32::INFINITY), MAX_FALL_DISTANCE - SAFE_FALL);
    }

    #[test]
    fn a_jump_measures_from_its_peak() {
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(0.0, 0.42, false, Medium::Air), None);
        assert_eq!(fall.observe(0.42, 1.25, false, Medium::Air), None);
        assert_eq!(fall.observe(1.25, 0.5, false, Medium::Air), None);
        assert_eq!(fall.distance(0.5), 0.75);
        assert_eq!(fall.observe(0.5, 0.0, true, Medium::Air), Some(1.25));
        assert_eq!(fall.observe(0.0, 0.0, true, Medium::Air), None);
    }

    #[test]
    fn water_and_ladders_reset_the_fall() {
        let mut fall = FallTracker::default();
        let _ = fall.observe(20.0, 19.0, false, Medium::Air);
        let _ = fall.observe(19.0, 5.0, false, Medium::Climbable);
        let _ = fall.observe(5.0, 4.0, false, Medium::Air);
        assert_eq!(fall.observe(4.0, 0.0, true, Medium::Air), Some(5.0));
        let _ = fall.observe(30.0, 29.0, false, Medium::Air);
        assert_eq!(fall.observe(29.0, 0.0, true, Medium::Water), None);
        assert_eq!(fall.distance(0.0), 0.0);
        let _ = fall.observe(30.0, 29.0, false, Medium::Air);
        assert_eq!(fall.observe(29.0, 0.0, true, Medium::Lava), None);
    }
}
