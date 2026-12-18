//! Bridge façade: LoopX and OpenViking stay first-class; this module is the
//! stable re-export surface so Wave 5 can move process/HTTP clients out of the
//! kernel without callers chasing paths.
//!
//! Ownership (see `docs/integrations-landscape.md`):
//! - LoopX owns goals/todos/leases; harness pushes DoD as validation.
//! - OpenViking owns durable context; files remain the memory source of truth.
//! - Neither plane may auto-adopt RSI candidates or replace stop/auth.

pub use crate::loopx::{
    self as loopx, Binding, LoopxLink, TodoStatus, SUPPORTED as LOOPX_SUPPORTED,
};
pub use crate::openviking::{self as openviking, CaptureOutcome, Hit, Settings as OpenVikingSettings};
