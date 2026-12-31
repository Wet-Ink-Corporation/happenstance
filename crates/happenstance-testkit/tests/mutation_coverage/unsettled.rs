//! CF-46's wrong fixture: it says its reads trail its appends, and never
//! brings them level.

use happenstance_testkit::{Capability, Fixture};

use crate::correct::{LogStore, dense};
use crate::harness::Subject;

/// A fixture that declines `READ_YOUR_OWN_WRITES` and **does not override**
/// `settle_frontier`, over a completely correct store.
///
/// The author is the one bringing up a store with a visibility frontier who
/// meets a red read-back rule, declines the capability with a true reason, and
/// stops there. The provided body answers `Settled::Nothing`, so every rule
/// that reads back its own append skips and the run is green over about a fifth
/// of the suite (#580).
///
/// The store itself shows every append at once. Nothing about it can fail a
/// rule, so the one failure below is about the fixture alone.
#[derive(Debug)]
pub(crate) struct UnsettledFixture(LogStore);

impl Fixture for UnsettledFixture {
    type Store = LogStore;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;
    const REOPEN: Capability = Capability::declined(
        "a Vec behind an Rc, with no durable medium to reopen over — this \
         instrument's axis is a frontier nobody settles",
    );
    // THE DEFECT: the declension, and no `settle_frontier` below.
    const READ_YOUR_OWN_WRITES: Capability =
        Capability::declined("this instrument says its reads trail its appends");
    const HELD_ABOVE_FRONTIER: Capability = Capability::declined(
        "this instrument's store has no frontier to hold a row above; only its \
         fixture claims one",
    );

    async fn connect(&self) -> Self::Store {
        self.0.clone()
    }
}

impl Subject for UnsettledFixture {
    const NAME: &'static str = "UnsettledFixture";

    fn open() -> Self {
        Self(LogStore::new(dense))
    }
}
