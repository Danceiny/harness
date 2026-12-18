PYTHON ?= python3

.PHONY: help verify test rust-test compile plugin-check install uninstall clean

help: ## list the targets
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | sed 's/:.*## /\t/' | expand -t 16

verify: compile test ## everything a change must pass (what CI runs)

compile: ## byte-compile the sources: catches syntax errors on this interpreter
	@$(PYTHON) -m compileall -q src tests

test: ## run the test suite (standard library only)
	@$(PYTHON) -m unittest discover -s tests -t . $(TESTFLAGS)

rust-test: ## the Rust binary: its unit tests, then the corpus — recorded here by the Python oracle — replayed against it
	@$(PYTHON) rust/tests/golden/record.py > rust-golden-record.log 2>&1 || { cat rust-golden-record.log; exit 1; }
	@grep -c '^recorded' rust-golden-record.log | sed 's/$$/ cases recorded against the Python oracle/'
	@grep '^FAILED' rust-golden-record.log || true
	@rm rust-golden-record.log
	cd rust && cargo test --all-targets

plugin-check: ## validate the Claude Code plugin manifest, when the claude CLI is installed
	@if command -v claude >/dev/null 2>&1; then claude plugin validate .; else echo "claude CLI not found: skipped"; fi

install: ## install from this checkout (see install.sh --help)
	@./install.sh

uninstall: ## take harness back out of the agent tools and remove the command
	@./install.sh --uninstall

clean: ## remove build and cache leftovers
	@rm -rf build dist src/*.egg-info .pytest_cache
	@find . -name __pycache__ -type d -prune -exec rm -rf {} +
