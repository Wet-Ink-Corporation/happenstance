//! A log exported to a file and restored from it (#557), over the in-memory
//! store: the round trip, the chain, and every way a file or a target is
//! refused.

#[cfg(test)]
mod golden;
#[cfg(test)]
mod interrupted;
#[cfg(test)]
mod refusals;
#[cfg(test)]
mod round_trip;
#[cfg(test)]
mod support;
