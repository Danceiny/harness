//! Mem0 experimental second memory backend (reserved).
//!
//! OpenViking remains the primary bridge. When `[memory] backend = "mem0"`,
//! harness refuses with a clear message until a contract test against Mem0's
//! API exists — files stay the source of truth either way. See
//! `docs/integrations-landscape.md`.

use crate::bail;
use crate::util::Result;

/// Whether the engineer asked for the Mem0 backend.
pub fn requested(backend: &str) -> bool {
    backend.eq_ignore_ascii_case("mem0")
}

/// Always an error until the experimental backend is implemented and verified.
pub fn remember(_text: &str, _kind: &str) -> Result<()> {
    bail!(
        "Mem0 backend is experimental and not implemented yet; use backend = \"auto\" / \
         \"openviking\" / \"files\", or keep memories as files"
    )
}

/// Always an error until the experimental backend is implemented and verified.
pub fn search(_query: &str, _limit: i64) -> Result<Vec<(String, String)>> {
    bail!(
        "Mem0 backend is experimental and not implemented yet; use backend = \"auto\" / \
         \"openviking\" / \"files\""
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mem0_backend_is_recognized_but_refuses_to_run() {
        assert!(requested("mem0"));
        assert!(requested("MEM0"));
        assert!(!requested("openviking"));
        let error = remember("x", "fact").unwrap_err();
        assert!(
            error.message.contains("not implemented"),
            "{}",
            error.message
        );
        let error = search("x", 3).unwrap_err();
        assert!(
            error.message.contains("not implemented"),
            "{}",
            error.message
        );
    }
}
