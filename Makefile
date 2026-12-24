# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT
#
# ci-standard root Makefile. Identical across repos except the ECOSYSTEMS and NAME lines.
# Public targets are declared here with a ## description and implemented in mk/<ecosystem>.mk.
# Every target is a double-colon rule so several ecosystems can stack recipes on one name.

# One or more of: go rust maven gradle python node container
ECOSYSTEMS := rust

.DEFAULT_GOAL := help
SHELL := /bin/sh
# The artifact name. Set it when it differs from the directory name.
NAME ?= gcon
ifeq ($(origin VERSION),undefined)
VERSION := $(or $(shell git describe --tags --match 'v*' --always --dirty 2>/dev/null | sed 's/^v//'),dev)
endif
COMMIT_RANGE ?= origin/main..HEAD
export NAME VERSION

.PHONY: help setup fmt fmt-check lint test build check commitlint audit sast release-build image image-push image-scan sbom clean checksums cache-info

help: ## List public targets
	@sed -nE 's/^([a-z-]+):+[^#]*## (.*)$$/\1|\2/p' $(firstword $(MAKEFILE_LIST)) | awk -F'|' '{printf "%-14s %s\n", $$1, $$2}'

setup:: ## Install pinned toolchain and dependencies
	@command -v mise >/dev/null 2>&1 || { echo "error: mise not found; install it first (https://mise.run)" >&2; exit 1; }
	@# A Forgejo runner exports GITHUB_TOKEN, valid for that instance only. mise and cargo-binstall would send it to
	@# api.github.com, get 401, and fall back to rate-limited anonymous calls or to building tools from source.
	@# MISE_GITHUB_TOKEN, when the repository defines it, still reaches mise.
	@if [ -n "$$GITHUB_TOKEN" ] && [ "$${GITHUB_SERVER_URL:-https://github.com}" != "https://github.com" ]; then env -u GITHUB_TOKEN mise install; else mise install; fi
fmt:: ## Format code in place
fmt-check:: ## Fail if fmt would change anything
lint:: ## Static analysis, workflow lint, secret scan
test:: ## Run tests, JUnit XML in build/reports/
build:: ## Build for the host platform into build/
check:: fmt-check lint test build ## PR gate: fmt-check lint test build
commitlint:: ## Validate commits in COMMIT_RANGE
audit:: ## Dependency vulnerability check
sast:: ## Static security analysis
release-build:: ## Cross-platform artifacts and checksums into dist/
	@rm -rf dist
image:: ## Build the container image
image-push:: ## Build PLATFORMS and push the image
image-scan:: ## Scan the container image
sbom:: ## CycloneDX SBOM of the tree into dist/
clean:: ## Remove build/ and dist/

include $(foreach e,$(ECOSYSTEMS),mk/$(e).mk) mk/common.mk

# gcon: the crate must build and pass with each protocol family alone.
# The standard takes the SBOM supplier from the owner in the git remote URL, a GitHub slug.
# Empty skips it, so the SBOM names the author from Cargo.toml only.
SBOM_SUPPLIER :=

FEATURES := quake goldsrc source battleye

lint::
	@for f in $(FEATURES); do echo "clippy: $$f alone"; $(CARGO) clippy --locked --no-default-features --features $$f --all-targets -- -D warnings || exit 1; done

# nextest runs no doctests, and the README is the crate documentation.
test::
	$(CARGO) test --locked --doc
	@for f in $(FEATURES); do echo "test: $$f alone"; $(CARGO) test --locked --no-default-features --features $$f || exit 1; done

.PHONY: msrv integration quake hlds srcds battleye

msrv: ## Check the crate on its declared rust-version
	rustup toolchain install 1.85 --profile minimal
	$(CARGO) +1.85 check --locked --all-targets

# The server rate limits one source address, so the tests run one at a time.
integration: ## Test against OpenArena in Docker
	docker compose up -d --build --wait && \
	$(CARGO) test --locked --test openarena -- --ignored --test-threads=1; \
	status=$$?; docker compose down; exit $$status

# The four targets below need a running server. The GCON_* variables in the README name it.
# A real server rate limits one source address, so the tests run one at a time.
quake: ## Test against your own Quake 3, Quake 2 or QuakeWorld server
	$(CARGO) test --locked --test quake -- --ignored --test-threads=1

hlds: ## Test against your own GoldSrc server
	$(CARGO) test --locked --test hlds -- --ignored --test-threads=1

srcds: ## Test against your own Source server
	$(CARGO) test --locked --test srcds -- --ignored --test-threads=1

battleye: ## Test against your own BattlEye server
	$(CARGO) test --locked --test battleye -- --ignored --test-threads=1
