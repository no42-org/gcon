# Contributing to gcon

Work starts from an issue.
Open a [bug report or an enhancement request](https://github.com/no42-org/gcon/issues/new/choose) first, then reference it from the pull request with `Closes #<issue>`.

## Run the checks

```sh
make check
```

`make check` runs the format check, clippy and all tests, also for each feature alone.
[Run the tests](README.md#run-the-tests) in the README lists the targets that need a real game server.

## Commits

- Use [Conventional Commits](https://www.conventionalcommits.org/): `<type>[scope]: <description>`.
- Keep one logical change per commit.
- Pull requests are squash-merged.

## Developer Certificate of Origin

All commits must be signed off (`git commit -s`), certifying the [DCO](https://developercertificate.org/).
The `Signed-off-by` trailer must name a human identity, the person responsible for the contribution.

## AI-assisted contributions

AI assistance is welcome.
Commits produced with an AI agent additionally carry an `Assisted-by: <Agent>:<model>` trailer, for example `Assisted-by: ClaudeCode:claude-fable-5`.
The human signer reviews all AI-generated code and remains responsible for its correctness and license compliance.

## Protocol facts

Every protocol value in the code has a row on its family page under [`docs/`](docs/), with a label that says where it comes from.
A change to a value changes its row in the same pull request.
Mark a value `unverified` when no source was read and no server was run.

## Source file headers

Every source file starts with the copyright line and `SPDX-License-Identifier: MIT`.
Copy the header from a neighbouring file.
