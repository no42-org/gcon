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
	cargo check --no-default-features --features quake
	cargo check --no-default-features --features goldsrc
	cargo test

# The server rate limits one source address, so the tests run one at a time.
integration:
	docker compose up -d --build --wait && \
	cargo test --test openarena -- --ignored --test-threads=1; \
	status=$$?; docker compose down; exit $$status
