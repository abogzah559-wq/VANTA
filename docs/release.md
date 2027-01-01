# Releasing

Releases are built by `.github/workflows/release.yml` when a tag is pushed.

## Steps

1. Set the version in `apps/vanta/Cargo.toml` and
   `apps/vanta-setup/Cargo.toml` (the installer is not made while they
   differ), run `cargo build` so `Cargo.lock` follows, and add a
   `## [x.y.z]` section to `CHANGELOG.md`.
   Put the highlights for users in `release-highlights.md`, in English, and
   the same ones in Arabic in `locales/highlights-ar.md`. The release's page
   shows the English ones first (`cargo xtask release-notes x.y.z` prints
   its text); the app's "What's new" sheet shows them in its own language
   (`--app` prints what `latest.json` carries).
2. Commit, then tag and push:
   - a beta: `git tag v0.2.0-beta.1 && git push origin v0.2.0-beta.1`
   - the release: `git tag v0.2.0 && git push origin v0.2.0`
3. The workflow runs `cargo xtask verify`, builds the app and its helpers,
   signs the binaries, packs them into the installer
   (`cargo xtask package`), writes `latest.json` and signs it, and
   publishes the GitHub release with the installer's SHA-256 in its notes.
   A tag with a `-` suffix is published as a pre-release.

## Code signing

The binaries are signed with a certificate made for each release, which
only lets the frame service tell that the app beside it comes from the same
build; Windows still shows "unknown publisher". The installer itself is not
signed. With a real certificate it would be, after `cargo xtask package`:
the files on the end of `vanta-setup.exe` are found with a signature behind
them too (`crates/vanta-core/src/pack.rs`).

## Updates

The app looks at `releases/latest/download/latest.json` once a day, never
while a game is in front, unless "Check for updates every day" is off; users
who choose "Release candidates too" also get the newest pre-release. An
update is offered only when:

- the installer URL is inside this repository's releases,
- `latest.json` carries a valid Ed25519 signature over the version, the URL
  and the installer's SHA-256 (`cargo xtask sign-update`), checked against
  `UPDATE_PUBLIC_KEY` in `apps/vanta/src/update_check.rs`, and
- the downloaded installer matches that SHA-256.

It is downloaded in the background once for each version and told of in one
toast; the user installs it with **Install now** in General, under Updates.

## The signing key

The private key is the repository secret `TZT_RIG_UPDATE_KEY` and is never
committed. `cargo xtask update-key` (with `TZT_RIG_UPDATE_KEY` or
`TZT_RIG_UPDATE_KEY_FILE` set) prints the public key to put in
`update_check.rs`. Replacing the key means every installed copy has to be
updated by hand once, so keep it safe.

## Testing an update locally

Build the app with `TZT_RIG_UPDATE_URL` set to a `latest.json` you serve
yourself; that manifest may point anywhere, but it must still be signed.
