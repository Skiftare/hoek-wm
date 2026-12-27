# Signed update schema 2 (pure foundation checkpoint)

Source: `crates/hoek-update/src/manifest_v2.rs`, future 0.3.x. This is
not wired into the current updater. Schema 1 / EXE releases remain
unchanged. No release, signing key, network transport, installer
execution or migration is introduced here.

## Canonical signed bytes

Exactly ASCII non-whitespace field characters, ordered lines, LF only
(including one final LF), no duplicate/unknown fields, blank lines,
leading zero numeric fields or prerelease metadata. Manifest at most
8 KiB. Detached Ed25519 signature stored as exactly 128 lower-case hex
characters and one LF; verify the exact bytes with the independently
trusted public key using existing ed25519-dalek strict verification.
Reject weak keys, invalid signature/encoding, unsupported schema,
missing lines and malformed values. No fallback to unsigned or schema
1 on a schema-2 failure.

EXE (8 lines, placeholders are not valid signed values):

```text
schema=2
version=0.3.1
format=exe
architecture=x64
scope=user
asset_url=Hoek-Setup.exe
size=<exact whole package bytes>
sha256=<64 lowercase hex characters>
```

MSI (10 lines):

```text
schema=2
version=0.3.1
format=msi
architecture=x64
scope=user
asset_url=Hoek-Setup.msi
size=<exact whole package bytes>
sha256=<64 lowercase hex characters>
upgrade_code=<canonical lowercase unbraced GUID>
product_code=<canonical lowercase unbraced GUID>
```

Version is the same MSI-compatible stable numerical range for both
formats: major/minor 0..255, patch 0..65535. Architecture enum x64 or
arm64, with independently configured expected architecture; existing
supported platforms are not expanded merely by defining this type.
X64 filenames above; reserve separate
`Hoek-Setup-arm64.exe` / `Hoek-Setup-arm64.msi` for a future supported
arm64 package. An MSI has exactly one expected stable UpgradeCode and
a distinct nonzero ProductCode. EXE must not include MSI identity
fields. A future transition to MSI requires a separate explicit
expected-kind policy, not auto fallback.

## Trusted release source policy

GitHub mode: `asset_url` is exactly the format/architecture's canonical
filename (not an arbitrary URL). The configured trusted repository
is separate from manifest text. Require actual release tag
`v<version>`, neither draft nor prerelease, one unambiguous exact
asset name, nonzero asset ID, signed byte count, and exact
`https://api.github.com/repos/<configured-owner/repo>/releases/assets/<id>`.
The future network client must obtain metadata from the genuine
approved release API, reject duplicate matching assets, and verify
actual bytes against the signed manifest; API claims are not signatures.
If API reports a digest, require matching canonical `sha256:<hex>`.
The pure model does not authorize redirect destinations or token
forwarding. GitHub may redirect binary asset requests: validate
delivery redirect policy separately, preserve HTTPS, and never
forward authorization across origins.

Direct mode: trusted host and prefix supplied independently by owner
configuration, e.g. `releases.example.org`, `/hoek/stable`. The value
must be exact canonical
`https://releases.example.org/hoek/stable/v0.3.1/Hoek-Setup.msi`.
Reject different host, scheme/port, userinfo, query/fragment,
percent escape, path traversal, mismatching version, filename or
architecture. No generic arbitrary URL parsing. This pure comparison
does not resolve DNS or establish TLS/network destination trust;
transport must enforce network policy, timeout, size and redirect
controls separately.

## Verification and release policy

Only `VerifiedManifest::verify` can construct an accepted signed
manifest in production. It receives exact bytes, detached signature,
independently trusted VerifyingKey and expected Policy (release source,
architecture, EXE or MSI family). The result exposes immutable package
metadata and `payload_verifier()`: stream already obtained bytes through
SHA-256 with strict size checked before hashing; reject extra, truncated
or mismatched bytes. Cap package size 512 MiB. The hash describes the
entire final EXE/MSI file, not its extracted payload inventory. The
packaging pipeline also keeps separate deterministic reviewed
extracted-file hashes, provenance/SBOM and genuine Authenticode
verification if approved.

For MSI, `check_msi_metadata` compares the separately inspected actual
package ProductCode/UpgradeCode/version/architecture/per-user scope.
This module does not inspect or run an MSI; a future read-only Windows
package metadata adapter is required.

Compare with the **actual installed version**, not merely the
updater binary's build. `evaluate(installed, highest_verified_record)`
rejects a downgrade below either installed version or independently
retained verified high-water version. At the exact known high-water
version, SHA-256 of exact signed manifest text must match; another
format, payload, location or other field at the same version is a
collision. Installed version equal to accepted candidate is no upgrade.
Persist high-water records in independently verified durable local
state; do not read them from an untrusted release. Do not equate this
record with trusted storage integrity. Explicit prior-package repair
or rollback is a separate approved maintenance/recovery operation with
its own verified artifact and lifecycle proof, not disabling downgrade
checks or accepting an old network release.

Tests use private structural fixtures for parser/policy/hash data and
the published verification-only RFC 8032 public vector for strict
Ed25519 success/failure. No signer, secret signing key or newly signed
manifest fixture is provided. Before live rollout, independently test
a legitimate owner-approved signed MSI/EXE manifest end-to-end on
the actual updater implementation, plus trust provisioning, release
metadata, protected staging/TOCTOU, update maintenance interlock and
exact artifact Defender review. No execution of quarantined assets.
See [RFC 8032 section 7.1](https://www.rfc-editor.org/rfc/rfc8032#section-7.1)
and [GitHub release asset API](https://docs.github.com/en/rest/releases/assets).
