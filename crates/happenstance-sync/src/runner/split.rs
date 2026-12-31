//! How many events a push may offer after the far side refused one as too
//! large, and how that number comes back (#591).
//!
//! A [`Split`](crate::FailureClass::Split) says one batch was too large, which
//! may be about that batch and not about the declared limits: a few heavily
//! tagged events fill a transport's request cap that a hundred ordinary ones do
//! not. A cap kept for the edge's life would leave it sending small batches
//! long after the heavy ones are gone.
//!
//! So the cap doubles after a run of pushes that landed under it. A far side
//! whose declared limit really is too high refuses the larger batch again, and
//! each such refusal doubles how many pushes the next try waits for, up to
//! [`MOST_LANDED`]: over a long backlog the refusals stay few.

use core::num::NonZeroUsize;

/// How many pushes must land under a cap before it is first raised.
pub(super) const FIRST_LANDED: u32 = 16;

/// The most pushes a raise ever waits for.
const MOST_LANDED: u32 = 1_024;

/// The cap a refused push left on the next ones, if any.
#[derive(Debug)]
pub(super) struct SplitCap {
    cap: Option<NonZeroUsize>,
    /// Pushes acknowledged since the cap last changed.
    landed: u32,
    /// How many it takes to raise the cap.
    needed: u32,
    /// Whether this cap was ever raised, so that a refusal means the raise was
    /// wrong rather than that the first halving was not enough.
    raised: bool,
}

impl SplitCap {
    pub(super) const fn new() -> Self {
        Self {
            cap: None,
            landed: 0,
            needed: FIRST_LANDED,
            raised: false,
        }
    }

    /// The most events a push may offer: `ceiling`, or the cap where lower.
    pub(super) fn under(&self, ceiling: NonZeroUsize) -> NonZeroUsize {
        self.cap.map_or(ceiling, |cap| cap.min(ceiling))
    }

    /// The far side refused a push as too large: offer at most `cap` next.
    pub(super) const fn lower(&mut self, cap: NonZeroUsize) {
        self.cap = Some(cap);
        self.landed = 0;
        if self.raised {
            self.raised = false;
            let doubled = self.needed.saturating_mul(2);
            self.needed = if doubled < MOST_LANDED {
                doubled
            } else {
                MOST_LANDED
            };
        }
    }

    /// The far side acknowledged a push: raise the cap once enough have
    /// landed under it, and lift it where it no longer binds under `ceiling`.
    pub(super) fn landed(&mut self, ceiling: NonZeroUsize) {
        let Some(cap) = self.cap else {
            return;
        };
        self.landed = self.landed.saturating_add(1);
        if self.landed < self.needed {
            return;
        }
        self.landed = 0;
        self.raised = true;
        let doubled = cap.saturating_add(cap.get());
        self.cap = (doubled < ceiling).then_some(doubled);
    }
}

#[cfg(test)]
mod tests {
    use core::num::NonZeroUsize;

    use super::{FIRST_LANDED, MOST_LANDED, SplitCap};

    fn count(value: usize) -> NonZeroUsize {
        NonZeroUsize::new(value).expect("a test count is above zero")
    }

    /// Lands pushes until the cap changes, and answers how many it took.
    fn landed_until_raised(cap: &mut SplitCap, ceiling: NonZeroUsize) -> u32 {
        let before = cap.under(ceiling);
        (1..=MOST_LANDED)
            .find(|_| {
                cap.landed(ceiling);
                cap.under(ceiling) != before
            })
            .expect("the cap is raised within the most pushes a raise waits for")
    }

    #[test]
    fn a_cap_doubles_back_to_the_ceiling() {
        let ceiling = count(128);
        let mut cap = SplitCap::new();
        cap.lower(count(32));

        assert_eq!(cap.under(ceiling), count(32));
        assert_eq!(landed_until_raised(&mut cap, ceiling), FIRST_LANDED);
        assert_eq!(cap.under(ceiling), count(64));
        assert_eq!(landed_until_raised(&mut cap, ceiling), FIRST_LANDED);
        assert_eq!(cap.under(ceiling), ceiling);
        assert!(cap.cap.is_none(), "lifted, not left beside the ceiling");
    }

    /// Rejects a cap that tries again at one fixed rate against a far side
    /// whose declared limit is simply wrong.
    #[test]
    fn each_refused_raise_waits_longer_up_to_a_limit() {
        let ceiling = count(128);
        let mut cap = SplitCap::new();
        cap.lower(count(64));

        let waits: [u32; 8] = core::array::from_fn(|_| {
            let waited = landed_until_raised(&mut cap, ceiling);
            cap.lower(count(64));
            waited
        });

        assert_eq!(waits, [16, 32, 64, 128, 256, 512, 1_024, 1_024]);
    }

    /// Halving on the way down is one refusal after another, and none of them
    /// is a raise that failed.
    #[test]
    fn halving_twice_in_a_row_does_not_lengthen_the_wait() {
        let ceiling = count(128);
        let mut cap = SplitCap::new();
        cap.lower(count(64));
        cap.lower(count(32));

        assert_eq!(landed_until_raised(&mut cap, ceiling), FIRST_LANDED);
    }
}
