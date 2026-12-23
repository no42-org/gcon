# Security policy

## Report a vulnerability

Report it in private through [GitHub's vulnerability reporting](https://github.com/no42-org/gcon/security/advisories/new).
Do not open a public issue.

Include the gcon version or commit, the game and server build, and the steps or bytes that trigger the problem.

## Supported versions

gcon has no release yet.
Fixes land on `main`.

## Known limits of the protocols

These are properties of the game protocols, not vulnerabilities in gcon.
[Limits and caveats](README.md#limits-and-caveats) in the README describes them.

- The RCON password travels in clear text, except with `Game::QuakeWorldMvdsv`.
- Replies carry no proof of origin.
- A GoldSrc server writes the RCON password to its own log.
