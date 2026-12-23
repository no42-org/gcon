# gcon

RCON client library for retro game servers, in Rust.
The README is the crate documentation: `src/lib.rs` includes it, and its code blocks run as doctests.

## Commands

- `make check`: the gate. Format check, clippy and all tests, also for each feature alone.
- `make test`: the tests that need no server.
- One test: `cargo test <name>`. One feature alone: `cargo test --no-default-features --features quake`.
- `make integration`: tests against OpenArena in Docker.
- `make quake`, `make hlds`, `make srcds`, `make battleye`: tests against a server you start yourself. Never run them against a server you do not own.

## Architecture

- `src/client.rs` is the public client. It owns ordering, pacing, deadlines and the password latch.
- `src/game.rs` maps each `Game` to its default port, pacing and protocol.
- `src/protocol.rs` is the seam. The client knows only this module, and each family sits behind one `match` arm.
- `src/quake/`, `src/goldsrc/`, `src/source/` and `src/battleye/` hold one family each, behind a Cargo feature of the same name.
- `src/a2s.rs` is the status query that GoldSrc and Source share.
- `src/net.rs` is the one place that touches the network. `src/net/fake.rs` scripts a server for tests.

## Conventions

- Every protocol value has a row on its family page under `docs/`, with a label for its origin. Change the row with the value.
- A fact nobody checked is `unverified`. The client then accepts every variant or fails closed.
- A command is never sent twice. A rejected password is sent once.
- No password may appear in an error, a log line or `Debug` output.
- Tests never send a wrong password to a real server. It counts toward a ban.
- Code must build with each feature alone. Gate family code with `#[cfg(feature = "...")]`.
- Every source file starts with the copyright line and `SPDX-License-Identifier: MIT`.
- Commits follow Conventional Commits and are signed off. See `CONTRIBUTING.md`.

## Comments & Documentation
- Do NOT write comments that narrate *what* the code does (e.g., `// increment counter`, `# fetch user`). Let clear naming carry the intent.
- DO write brief comments explaining *why* non-obvious decisions exist (API quirks, race conditions, regulatory rules, performance trade-offs).
- Preserve all linter/compiler directives (`eslint-disable`, `type: ignore`, `@ts-expect-error`) and license headers.
- Update or delete adjacent comments whenever you modify the code they describe.
