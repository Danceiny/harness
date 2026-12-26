//! Process-facing pieces of LoopX / OpenViking that Wave 5 wants out of the
//! engineer kernel. The harness crate still owns binding files, task links and
//! memory files; this crate owns version math, CLI argv/response protocol, and
//! HTTP transport.

pub mod compose;
pub mod k8s_lane;
pub mod loopx_cli;
pub mod loopx_protocol;
pub mod loopx_version;
pub mod ov_http;

pub use loopx_cli::{invoke as invoke_loopx, version_line as loopx_version_line, which_loopx};
pub use loopx_protocol::{
    normalize_priority, repository_identity_from_url, shell_quote, status_from_response,
    todo_add_args, todo_id_from_response, todo_read_args, validation_command, PRIORITIES,
};
pub use loopx_version::{parse_version_line, version_ok, SUPPORTED};
pub use ov_http::{curl_call, decode_response, http_call, split_http_url, CurlError};
