---
name: rust-1-85
kind: stack
load_when: when editing Rust code, Cargo manifests, or anything that builds the binary
---
# Rust 1.85 Stack

- Rust 1.85 is the minimum supported toolchain; code must build and pass tests on it, not only on a newer stable.
- No runtime dependency beyond git and ps: do not add crates or tools that require anything else at runtime.
- Keep the binary a single Rust binary; build-time dev dependencies are allowed only if they do not change runtime requirements.
- Every shipped Rust source file keeps the repository's license header rules.
