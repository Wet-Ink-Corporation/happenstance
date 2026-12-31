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
//! [`MOST_LANDED`]: over a long backlog the refusals stay few. Once
//! [`FIRST_LANDED`] pushes have landed that the cap before a raise would have
//! cut, the raise was right, and the next refusal starts again from the
//! shortest wait: it is about its own batch.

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
    /// The cap before the last raise, until that raise is proven. A refusal in
    /// the meantime means the raise was wrong; one with nothing here is a new
    /// batch that was too large, or a halving that was not enough.
    raised_from: Option<NonZeroUsize>,
    /// Pushes acknowledged since the last raise that the cap before it would
    /// have cut.
    larger: u32,
}

impl SplitCap {
    pub(super) const fn new() -> Self {
        Self {
            cap: None,
            landed: 0,
            needed: FIRST_LANDED,
            raised_from: None,
            larger: 0,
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
        if self.raised_from.take().is_some() {
            let doubled = self.needed.saturating_mul(2);
            self.needed = if doubled < MOST_LANDED {
                doubled
            } else {
                MOST_LANDED
            };
        }
    }

    /// The far side acknowledged a push of `events`: raise the cap once enough
    /// have landed under it, and lift it where it no longer binds under
    /// `ceiling`.
    pub(super) fn landed(&mut self, ceiling: NonZeroUsize, events: usize) {
        self.prove(events);
        let Some(cap) = self.cap else {
            return;
        };
        self.landed = self.landed.saturating_add(1);
        if self.landed < self.needed {
            return;
        }
        self.landed = 0;
        self.raised_from = Some(cap);
        self.larger = 0;
        let doubled = cap.saturating_add(cap.get());
        self.cap = (doubled < ceiling).then_some(doubled);
    }

    /// Counts a landed push towards the last raise, and forgets the refusals
    /// behind it once enough have landed that the cap before would have cut.
    /// A smaller push says nothing about the raise, so it is not counted.
    fn prove(&mut self, events: usize) {
        if self.raised_from.is_none_or(|before| events <= before.get()) {
            return;
        }
        self.larger = self.larger.saturating_add(1);
        if self.larger >= FIRST_LANDED {
            self.raised_from = None;
            self.needed = FIRST_LANDED;
        }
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
                cap.landed(ceiling, before.get());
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

    /// Rejects a wait that only ever grows: a refusal long after the raise is
    /// about another heavy batch, and waits no longer than the first did.
    #[test]
    fn a_raise_that_held_is_not_blamed_for_a_later_refusal() {
        let ceiling = count(128);
        let mut cap = SplitCap::new();
        cap.lower(count(64));
        landed_until_raised(&mut cap, ceiling);
        cap.lower(count(64));
        assert_eq!(landed_until_raised(&mut cap, ceiling), 2 * FIRST_LANDED);

        for _ in 0..FIRST_LANDED {
            cap.landed(ceiling, ceiling.get());
        }
        cap.lower(count(64));

        assert_eq!(landed_until_raised(&mut cap, ceiling), FIRST_LANDED);
    }

    /// Rejects counting every landed push as proof: ones that fitted under the
    /// old cap say nothing, and a wrong declared limit would be tried for ever
    /// at one fixed rate.
    #[test]
    fn small_pushes_do_not_prove_a_raise() {
        let ceiling = count(128);
        let mut cap = SplitCap::new();
        cap.lower(count(64));
        landed_until_raised(&mut cap, ceiling);

        for _ in 0..MOST_LANDED {
            cap.landed(ceiling, 64);
        }
        cap.lower(count(64));

        assert_eq!(landed_until_raised(&mut cap, ceiling), 2 * FIRST_LANDED);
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
