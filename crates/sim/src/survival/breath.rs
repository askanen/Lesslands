pub const MAX_AIR: i16 = 300;
pub const DROWNING_AIR: i16 = -20;
pub const DROWNING_DAMAGE: f32 = 2.0;
pub const AIR_REFILL: i16 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Breath {
    air: i16,
    breathing: bool,
}

impl Default for Breath {
    fn default() -> Self {
        Self {
            air: MAX_AIR,
            breathing: true,
        }
    }
}

impl Breath {
    pub fn air(&self) -> i16 {
        self.air
    }

    pub fn shown_air(&self) -> i16 {
        self.air.max(0)
    }

    pub fn breathing(&self) -> bool {
        self.breathing
    }

    pub fn tick(&mut self, submerged: bool) -> Option<f32> {
        if submerged {
            self.breathing = false;
            self.air = self.air.saturating_sub(1).clamp(DROWNING_AIR, MAX_AIR);
            if self.air <= DROWNING_AIR {
                self.air = 0;
                return Some(DROWNING_DAMAGE);
            }
        } else if !self.breathing {
            self.air = self
                .air
                .saturating_add(AIR_REFILL)
                .clamp(DROWNING_AIR, MAX_AIR);
            self.breathing = self.air == MAX_AIR;
        }
        None
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_breath_lasts_fifteen_seconds() {
        let mut b = Breath::default();
        for _ in 0..300 {
            assert_eq!(b.tick(true), None);
        }
        assert_eq!((b.air(), b.shown_air(), b.breathing()), (0, 0, false));
    }

    #[test]
    fn an_empty_breath_hurts_two_points_every_second() {
        let mut b = Breath::default();
        let mut hits = Vec::new();
        for t in 0..400u32 {
            if let Some(damage) = b.tick(true) {
                hits.push((t, damage));
            }
        }
        assert_eq!(
            hits,
            vec![(319, 2.0), (339, 2.0), (359, 2.0), (379, 2.0), (399, 2.0)]
        );
        assert!(b.shown_air() >= 0);
    }

    #[test]
    fn surfacing_refills_five_per_tick_then_breathes() {
        let mut b = Breath::default();
        for _ in 0..100 {
            b.tick(true);
        }
        assert_eq!(b.air(), 200);
        b.tick(false);
        assert_eq!((b.air(), b.breathing()), (205, false));
        for _ in 0..18 {
            b.tick(false);
        }
        assert_eq!((b.air(), b.breathing()), (295, false));
        b.tick(false);
        assert_eq!((b.air(), b.breathing()), (MAX_AIR, true));
        b.tick(false);
        assert_eq!((b.air(), b.breathing()), (MAX_AIR, true));
    }

    #[test]
    fn reset_restores_a_full_breath() {
        let mut b = Breath::default();
        for _ in 0..330 {
            b.tick(true);
        }
        b.reset();
        assert_eq!(b, Breath::default());
    }
}
