PYTHON ?= python3

.PHONY: help verify test docs rust-test compile plugin-check install uninstall clean

help: ## list the targets
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | sed 's/:.*## /\t/' | expand -t 16

# The gate is the product's: the Rust binary, then the documents checked against its command line.
verify: rust-test docs ## everything a change must pass (what CI runs)

# The Python tree the binary was ported from is historical; its own suite is kept apart from the gate.
LEGACY := $(patsubst tests/%.py,tests.%, $(filter-out tests/__init__.py tests/support.py tests/test_docs.py,$(wildcard tests/test_*.py)))

compile: ## byte-compile the historical Python sources: catches syntax errors on this interpreter
	@$(PYTHON) -m compileall -q src tests

test: ## the historical Python tree's own suite (standard library only; not the gate)
	@$(PYTHON) -m unittest $(LEGACY) $(TESTFLAGS)

docs: ## the documents: every `harness …` they name is on the Rust command line, and every link resolves
	@$(PYTHON) -m unittest tests.test_docs

rust-test: ## the Rust binary: its unit tests, then the golden corpus replayed against it
	cd rust && cargo test --workspace --all-targets

plugin-check: ## validate the Claude Code plugin manifest, when the claude CLI is installed
	@if command -v claude >/dev/null 2>&1; then claude plugin validate .; else echo "claude CLI not found: skipped"; fi

install: ## install from this checkout (see install.sh --help)
	@./install.sh

uninstall: ## take harness back out of the agent tools and remove the command
	@./install.sh --uninstall

clean: ## remove build and cache leftovers
	@rm -rf build dist src/*.egg-info .pytest_cache
	@find . -name __pycache__ -type d -prune -exec rm -rf {} +
