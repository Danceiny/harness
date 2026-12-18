//! Process-facing pieces of LoopX / OpenViking that Wave 5 wants out of the
//! engineer kernel. The harness crate still owns orchestration (bind/push,
//! memory files); this crate owns version math and HTTP transport so a future
//! cut can move callers without rewriting auth/DoD.

pub mod loopx_version;
pub mod ov_http;

pub use loopx_version::{parse_version_line, version_ok, SUPPORTED};
pub use ov_http::{curl_call, http_call, split_http_url, CurlError};
