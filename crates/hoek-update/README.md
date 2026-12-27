# Hoek updater

A separate, user-invoked process, not a resident service. Running
`hoek-update.exe` checks for a signed update and asks before installing.
`hoek-update.exe check` reports availability without downloading the installer.
`hoek-update.exe install --yes` explicitly requests unattended download and
launch; the installer itself presents its normal prompts.

The launcher can call `hoek-update.exe trust-status` to check only local
configuration: stdout is exactly one token and a newline, with exit code
0 (`configured`), 2 (`not-configured`), or 3 (`invalid-config`).
It reads no credentials, makes no update request, downloads nothing, and
never starts setup. A configured status means the local feed and nonweak
Ed25519 public key parse correctly; it does **not** mean any remote release
has been checked or verified. The optional `--config PATH` specifies the
update trust configuration, not the window manager's settings. Windows
requires an ordinary file on a fixed local drive, not a UNC, mapped-drive,
device or reparse path. Invalid status or any unexpected exit code must
leave update availability unknown.

There is no trust-on-first-use. Until an independently trusted release signing
key is installed, updates fail closed. Put the following in
`%LOCALAPPDATA%\Hoek\update.conf` (ASCII or UTF-8, no BOM):

```ini
github_repo=Skiftare/hoek-wm
public_key_hex=<64 lowercase hex characters, raw 32-byte Ed25519 public key>
```

The first trusted installer should provision this file using the maintainer's
independently established public key, without overwriting an existing user's key.
Alternatively, `--config PATH` chooses an independently trusted config file.
For a private repository provision a fine-grained read-only token scoped to
that repository (Contents: read). Store it in Windows Credential Manager
as a Generic Credential, target `Hoek/github/Skiftare/hoek-wm`, or supply
the process environment variable `HOEK_GITHUB_TOKEN`. Never bundle the
token in an installer, script, URL, or config file. A public release feed
requires no token. Authentication is limited to the configured repository's
GitHub Releases API endpoints; redirects away strip authorization for the
rest of that request chain.

Each stable release must have assets named `hoek-update.manifest` and
`hoek-update.sig` and the installer referenced by the signed manifest.
The tag must match the signed version (e.g. v1.2.3); the updater crate's Cargo
package version is the installed version, so bump versions together.
The manifest is UTF-8 with exactly these five LF-terminated lines, no CR or BOM:

```ini
schema=1
version=1.2.3
asset_url=Hoek-Setup.exe
size=12345678
sha256=<64 lowercase hex characters, SHA-256 of exact installer bytes>
```

The sig asset consists of 128 lowercase hex characters representing an Ed25519
signature of the exact manifest bytes, optionally followed by one LF. Keep
the signing private key offline or in a restricted release secret store.
The digest and exactly signed size must match before launching.
Schema 1 supports only stable numeric major.minor.patch versions.
Older releases are refused, the same version is not reinstalled, and the
updater installs only after explicit user consent. The temporary directory
is unique per attempt; it is retained after successful launch so setup
can replace the updater. Failed staging is cleaned automatically. Temporary
directories left after successful installs can be deleted when no installer is running.

For a non-GitHub HTTPS feed, configure `manifest_url`, `signature_url`, and
`public_key_hex` instead of `github_repo`. In that mode `asset_url` is an
absolute HTTPS URL, not a filename. No GitHub token is used in this mode.
Redirects must remain HTTPS; bodies, response times, and redirects are bounded.

Tests: `cargo test -p hoek-update`. On Windows:
`cargo check -p hoek-update --target x86_64-pc-windows-msvc`.
Unit tests cover signature, manifest, hash, byte-count, authentication scope,
redirects and version logic. Real Windows Credential Manager, network/CDN
and installer integration need an end-to-end Windows smoke test.
