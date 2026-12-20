# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT

.PHONY: build test check integration

build:
	cargo build --all-targets

test:
	cargo test

check:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo test

# Filled in by Task 8.
integration:
	@echo "integration: not implemented yet"
