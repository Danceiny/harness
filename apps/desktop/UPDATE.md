# Shipping a Mac update

Users of Desktop v0.0.1 need to install a newer DMG once. The first update-capable
build must already contain the public key used to check subsequent releases.
The archive replaces the whole app, including its bundled CLI. It leaves separately
installed CLIs and the Orca plugin alone.

## Build and sign

Run `./package-macos.test.sh` on a Mac to check the packaging process with
temporary keys and small test executables in an isolated home. It mounts real
DMGs and checks that a mismatched key and a changed ZIP both fail verification.

Run `python3 update.test.py` from a logged-in macOS session for the Tauri
lifecycle check. It builds a disposable copy with a unique app ID, local
HTTP fixtures and a scripted window and menu driver. The replacement is a
signed test app that records launches. On Apple silicon with Rosetta and the
Intel Rust target, repeat with `ARCH=x86_64 python3 update.test.py`.

Use one RSA key pair (at least 2048 bits) across both architectures and all releases
in the channel. Keep the private key in a secret store. Configure the repository
variable `HARNESS_UPDATE_PUBLIC_KEY` with the PEM public key (`BEGIN PUBLIC KEY`)
and the Actions secret `HARNESS_UPDATE_PRIVATE_KEY` with the matching unencrypted
PEM private key. Preserve the line breaks. A build without the public key needs
a new DMG installation to join the update channel.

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
commit. Attach all four files for each of `arm64` and `x86_64` before making the
release public. Keep the CLI's separate release as the repository default.

| Filename per architecture | Purpose |
| --- | --- |
| `Harness-ARCH.dmg` | First installation or manual recovery |
| `Harness-ARCH.dmg.sha256` | Checksum of that disk image |
| `Harness-ARCH.app.zip` | Signed update payload containing `Harness.app` |
| `Harness-ARCH.app.zip.sig` | Binary RSA PKCS#1 v1.5 signature over the exact ZIP bytes with SHA-256 |

Changing the public key cuts off automatic updates for clients trusting the old
key. Plan a manual DMG migration before replacing it. The archive signature
authenticates app updates. Apple's Developer ID signing and notarization are
separate from this check.
