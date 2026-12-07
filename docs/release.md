# Releasing

Releases are built by `.github/workflows/release.yml` when a tag is pushed.

## Steps

1. Set the version in `src-egui/Cargo.toml`, run `cargo build` so
   `Cargo.lock` follows, and add a `## [x.y.z]` section to `CHANGELOG.md`.
   Optionally put the highlights for users in `release-highlights.md`.
2. Commit, then tag and push:
   - a beta: `git tag v0.2.0-beta.1 && git push origin v0.2.0-beta.1`
   - the release: `git tag v0.2.0 && git push origin v0.2.0`
3. The workflow runs `cargo xtask verify`, builds the app and its helpers,
   signs the binaries, packs them into the installer
   (`cargo xtask installer`), writes `latest.json` and signs it, and
   publishes the GitHub release with the installer's SHA-256 in its notes.
   A tag with a `-` suffix is published as a pre-release.

## Code signing

The binaries are signed with a certificate made for each release, which
only lets the frame service tell that the app beside it comes from the same
build; Windows still shows "unknown publisher". The installer itself is not
signed: its files are packed onto the end of `vanta-setup.exe`, and a
signature made before that would no longer match. Signing it with a real
certificate means signing the packed file, and teaching `Payload::open` to
find the files in front of the signature.

## Updates

The app checks `releases/latest/download/latest.json` at start-up and every
six hours; users who choose "Release candidates too" in Settings also get the
newest pre-release. An update is offered only when:

- the installer URL is inside this repository's releases,
- `latest.json` carries a valid Ed25519 signature over the version, the URL
  and the installer's SHA-256 (`cargo xtask sign-update`), checked against
  `UPDATE_PUBLIC_KEY` in `src-egui/src/update_check.rs`, and
- the downloaded installer matches that SHA-256.

The user chooses **Update now** or **Later**.

## The signing key

The private key is the repository secret `TZT_RIG_UPDATE_KEY` and is never
committed. `cargo xtask update-key` (with `TZT_RIG_UPDATE_KEY` or
`TZT_RIG_UPDATE_KEY_FILE` set) prints the public key to put in
`update_check.rs`. Replacing the key means every installed copy has to be
updated by hand once, so keep it safe.

## Testing an update locally

Build the app with `TZT_RIG_UPDATE_URL` set to a `latest.json` you serve
yourself; that manifest may point anywhere, but it must still be signed.
