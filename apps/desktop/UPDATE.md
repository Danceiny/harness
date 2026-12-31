# Shipping a Mac update

Users of Desktop v0.0.1 need to install a newer DMG once.
By default, Desktop downloads the DMG for its architecture and the matching
`.dmg.sha256` from the same GitHub release. This check detects a damaged download.
It relies on GitHub and the release publisher for authenticity because anyone
who can replace both files can also change the checksum.

Builds with a pinned public key require a signed ZIP. Missing or invalid
signatures stop the update, even when the release has a valid DMG.
Both paths replace the whole app, including its bundled CLI. They leave separately
installed CLIs and the Orca plugin alone.

## Check the package and update flow

Run `./package-macos.test.sh` on a Mac to check the packaging process with
temporary keys and small test executables in an isolated home. It mounts real
DMGs and checks that a mismatched key and a changed ZIP both fail verification.

Run `python3 update.test.py` from a logged-in macOS session to exercise the DMG
and checksum. Repeat with `SIGNED=1 python3 update.test.py` for the signed ZIP.
Each run builds a disposable copy with a unique app ID, local release fixtures
and a scripted window and menu driver. The replacement records launches.
On Apple silicon with Rosetta and the Intel Rust target, prefix either command
with `ARCH=x86_64` to exercise the Intel path.

## Build

Run `./package-macos.sh` in this directory with neither update key set for the
default DMG and checksum. The **Mac disk images** workflow produces both
architectures. Its artifacts require a separate release step.

## Optional signed ZIP channel

Use one RSA key pair (at least 2048 bits) across both architectures and all releases
in the channel. Keep the private key in a secret store. Configure the repository
variable `HARNESS_UPDATE_PUBLIC_KEY` with the PEM public key (`BEGIN PUBLIC KEY`)
and the Actions secret `HARNESS_UPDATE_PRIVATE_KEY` with the matching unencrypted
PEM private key. Preserve the line breaks. A DMG containing a keyed build
switches clients to signature enforcement on their next launch.

Run **Mac disk images** on `main` with **Build signed update archives** selected.
The ordinary build creates a DMG and its SHA-256 checksum. Only the signing step
receives the private key. It checks the public key in the packaged executable,
repackages the app from the mounted DMG, tests extraction and verifies the detached
signature. The workflow uploads artifacts for review. It never publishes them.

For a local release, run these commands from this directory on the same commit
with the same `CARGO_BUILD_TARGET`. Supply the public key for both commands.
Inject the private key from the secret store only for the second command.

```sh
./package-macos.sh
./package-macos.sh --sign-update
```

## Publish

Check that the Desktop version in `tauri.conf.json` is higher than the installed
version. Use the matching stable GitHub release tag `desktop-vX.Y.Z` on the build
commit. Attach the DMG and checksum for each of `arm64` and `x86_64` before
making the release public. Include both ZIPs and their signatures for all
releases serving keyed clients. Keep the CLI's separate release as the repository default.

| Filename per architecture | Purpose |
| --- | --- |
| `Harness-ARCH.dmg` | Default update payload, first installation and manual recovery |
| `Harness-ARCH.dmg.sha256` | Checksum of that disk image |
| `Harness-ARCH.app.zip` | Signed update payload containing `Harness.app` |
| `Harness-ARCH.app.zip.sig` | Binary RSA PKCS#1 v1.5 signature over the exact ZIP bytes with SHA-256 |

Changing the public key cuts off automatic updates for clients trusting the old
key. Plan a manual DMG migration before replacing it. The archive signature
authenticates app updates. Apple's Developer ID signing and notarization are
separate from this check.
