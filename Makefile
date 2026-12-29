.PHONY: help verify test rust-test fmt-check docs-check install-test plugin-check install uninstall clean

help: ## list the targets
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | sed 's/:.*## /\t/' | expand -t 16

# The gate: the Rust binary's own tests — the unit tests, the golden corpus replayed through the
# real binary, and the documentation held to the binary's command line. `--no-fail-fast`: a red
# part hides no other (with the documentation red, the corpus did not run at all).
# The run takes a place gate slot through this checkout's own binary, the same queue
# `harness verify` uses. A nested call (the slot already held) runs the tests directly.
# Only bootstrap when the checkout lacks a queue-capable binary. Inside the slot,
# cargo test --all-targets builds the current CLI before any test starts.
verify: ## everything a change must pass (what CI runs)
	@if ! target/debug/harness queue run --help >/dev/null 2>&1; then \
	    cd rust && cargo build --quiet; \
	fi
	target/debug/harness queue run --label "make verify" -- $(MAKE) rust-test

test: verify ## the same as verify

rust-test: ## the Rust binary: unit tests, the golden corpus, the documentation, the formatter
	sh scripts/rust-test.sh

# The `fmt` part on its own, for when that is the part you are fixing. A ratchet, not a sweep: red
# only for a file that is unformatted and not already in `scripts/fmt-debt.txt`.
fmt-check: ## the formatter alone: no file may be unformatted unless scripts/fmt-debt.txt says so
	sh scripts/fmt-check.sh

# `harness verify` runs this alone while only docs/ and the *.md files beside this one changed. A new
# test that reads one of them belongs here; CI runs everything either way.
docs-check: ## only the tests that read the documentation
	cd rust && cargo test --quiet -p harness --test docs --test distribution --test eco_01 --test changelog
	cd rust && cargo test --quiet -p harness --lib -- --exact \
	  commands::work::tests::test_sync_says_records_are_never_committed_and_names_export_and_import \
	  | grep "test result: ok. 1 passed"

install-test: ## the installer, run for real in a home of its own (FAST=1 skips the source builds)
	cd rust && cargo build --locked
	sh tests/installer.sh $(if $(FAST),--fast,)

plugin-check: ## validate the Claude Code plugin manifest, when the claude CLI is installed
	@if command -v claude >/dev/null 2>&1; then claude plugin validate .; else echo "claude CLI not found: skipped"; fi

install: ## build this checkout's binary and install it as `harness` (see install.sh --help)
	@./install.sh

uninstall: ## take harness back out of the agent tools and remove the command
	@./install.sh --uninstall

clean: ## remove build leftovers
	@rm -rf build dist target .install
