//! External bridges: LoopX (long-run control) and OpenViking (context memory).
//!
//! Process/HTTP pieces live in `harness-bridge`; this module keeps engineer-state
//! orchestration. Callers should prefer `harness::bridge::{loopx,openviking}`
//! (also re-exported at the crate root). Semantics: fail-open, files as memory
//! truth, LoopX owns leases, DoD validates completion.

pub mod loopx;
pub mod openviking;
