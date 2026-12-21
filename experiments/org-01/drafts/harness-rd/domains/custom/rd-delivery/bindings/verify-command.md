# Verification command (Danceiny/harness)

- Gate command: `make verify`, run from the repository root on the exact revision under review.
- Evidence to attach: exit code, full output, and the commit SHA.
- The gate is not replaced by a narrower command; a change to the `Makefile` is itself gated.
- Minimum toolchain: Rust 1.85.
