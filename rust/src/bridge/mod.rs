//! External bridges: LoopX (long-run control) and OpenViking (context memory).
//!
//! Wave 5 may move these crates out of the kernel binary; callers should prefer
//! `harness::bridge::{loopx,openviking}` (also re-exported at the crate root for
//! compatibility). Semantics stay: fail-open, files as memory truth, LoopX owns
//! leases, DoD validates completion.

pub mod loopx;
pub mod openviking;
