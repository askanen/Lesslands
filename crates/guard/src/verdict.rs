use std::time::Duration;

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    PacketRate,
    ChunkRequests,
    ActionsPerTick,
    LatencySpikes,
    NonFinite,
    OutOfRange,
    Speed,
    Flight,
    Teleport,
    TickReplayed,
    TickAhead,
    Corrections,
    Malformed,
    InflatedBytes,
    LifeState,
}

#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Verdict {
    #[default]
    Accept,
    Drop(Reason),
    Rollback(Reason),
    Kick(Reason),
    Block(Reason, Duration),
}

impl Verdict {
    pub const fn severity(self) -> u8 {
        match self {
            Self::Accept => 0,
            Self::Drop(_) => 1,
            Self::Rollback(_) => 2,
            Self::Kick(_) => 3,
            Self::Block(..) => 4,
        }
    }

    pub const fn reason(self) -> Option<Reason> {
        match self {
            Self::Accept => None,
            Self::Drop(r) | Self::Rollback(r) | Self::Kick(r) | Self::Block(r, _) => Some(r),
        }
    }

    pub const fn is_accept(self) -> bool {
        matches!(self, Self::Accept)
    }

    pub const fn worst(self, other: Self) -> Self {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worst_keeps_the_most_severe_and_the_first_on_ties() {
        let drop = Verdict::Drop(Reason::TickReplayed);
        let rollback = Verdict::Rollback(Reason::Speed);
        let kick = Verdict::Kick(Reason::NonFinite);
        let block = Verdict::Block(Reason::LatencySpikes, Duration::from_secs(1));
        assert_eq!(Verdict::Accept.worst(drop), drop);
        assert_eq!(rollback.worst(drop), rollback);
        assert_eq!(rollback.worst(kick), kick);
        assert_eq!(block.worst(kick), block);
        assert_eq!(
            drop.worst(Verdict::Drop(Reason::TickAhead)),
            Verdict::Drop(Reason::TickReplayed)
        );
        assert_eq!(kick.reason(), Some(Reason::NonFinite));
        assert_eq!(Verdict::Accept.reason(), None);
        assert!(Verdict::default().is_accept());
    }
}
