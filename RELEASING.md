# Releasing

Versions follow [SemVer](https://semver.org/), derived from Conventional Commits.
A breaking change bumps the major version, `feat` the minor, anything else the patch.

gcon is a library crate.
A release ships no binaries and no container image.

## Cut a release

1. Ensure CI on `main` is green.
2. Open a PR bumping `version` in `Cargo.toml` and `Cargo.lock` to `X.Y.Z` (`chore(release): vX.Y.Z`) and merge it.
3. Tag the merged bump commit.
   Tag only when the preview run of that commit on `main` is green.

   ```sh
   git tag -a vX.Y.Z -m "vX.Y.Z" && git push origin vX.Y.Z
   ```

4. The `release` workflow runs the gates, builds the crate and an SBOM, and signs the checksums.
   It then creates a **draft** GitHub Release with these files attached:

   - `checksums.txt`
   - `checksums.txt.sigstore.json`
   - `gcon-<version>.cdx.json`
   - `gcon-<version>-sbom.html`

5. Add curated notes (TL;DR, breaking changes, features, fixes, security and performance, maintenance) and publish:

   ```sh
   gh release edit vX.Y.Z --notes-file notes.md --draft=false
   ```

Prerelease tags (`vX.Y.Z-rc1`) are marked as prereleases.

## Publish to crates.io

The pipeline does not publish the crate.
Publishing is a manual step from the tagged commit, after the GitHub Release is published:

```sh
git switch --detach vX.Y.Z
cargo publish --locked
```

A published version cannot be replaced, only yanked.

## Preview builds

Every push to `main` runs the `preview` workflow, which runs the gates and the release build.
The crate has no binaries, so the workflow pushes no image and refreshes no `preview` prerelease.

## Signing and provenance

`checksums.txt` is signed with cosign keyless signing, using the GitHub OIDC identity of the `release` workflow.
Build provenance is attested with `actions/attest-build-provenance`.

## Verify signatures

```sh
cosign verify-blob --bundle checksums.txt.sigstore.json \
  --certificate-identity-regexp 'https://github.com/no42-org/gcon/\.github/workflows/release\.yml@.*' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  checksums.txt

gh attestation verify <file> --repo no42-org/gcon
```
