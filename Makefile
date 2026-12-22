# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT

.PHONY: build test check msrv integration quake hlds srcds battleye

build:
	cargo build --all-targets

test:
	cargo test

check:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo clippy --no-default-features --features quake --all-targets -- -D warnings
	cargo test --no-default-features --features quake
	cargo clippy --no-default-features --features goldsrc --all-targets -- -D warnings
	cargo test --no-default-features --features goldsrc
	cargo clippy --no-default-features --features source --all-targets -- -D warnings
	cargo test --no-default-features --features source
	cargo clippy --no-default-features --features battleye --all-targets -- -D warnings
	cargo test --no-default-features --features battleye
	cargo test

# The crate builds on its declared rust-version.
msrv:
	rustup toolchain install 1.85 --profile minimal
	cargo +1.85 check --all-targets

# The server rate limits one source address, so the tests run one at a time.
integration:
	docker compose up -d --build --wait && \
	cargo test --test openarena -- --ignored --test-threads=1; \
	status=$$?; docker compose down; exit $$status

# Needs a running Quake 3, Quake 2 or QuakeWorld server. GCON_QUAKE_ADDRESS and
# GCON_QUAKE_PASSWORD name it, GCON_QUAKE_GAME its Game variant, Quake3 by default.
# An ioquake3 server rate limits one source address, so the tests run one at a time.
quake:
	cargo test --test quake -- --ignored --test-threads=1

# Needs a running HLDS server. GCON_HLDS_ADDRESS and GCON_HLDS_PASSWORD name it.
# The server drops packets above a rate limit per address, so the tests run one at a time.
hlds:
	cargo test --test hlds -- --ignored --test-threads=1

# Needs a running Source server. GCON_SRCDS_ADDRESS, GCON_SRCDS_PASSWORD and GCON_SRCDS_GAME name it.
# The tests use separate clients, which do not pace each other, so they run one at a time.
srcds:
	cargo test --test srcds -- --ignored --test-threads=1

# Needs a running BattlEye server. GCON_BATTLEYE_ADDRESS, GCON_BATTLEYE_PASSWORD and GCON_BATTLEYE_GAME name it.
# Arma 3 and DayZ need the RConPort in the address.
battleye:
	cargo test --test battleye -- --ignored --test-threads=1
