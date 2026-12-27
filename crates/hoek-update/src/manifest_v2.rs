//! Pure schema-2 signed release manifest foundation (future Hoek 0.3.x).
//!
//! No transport, filesystem, credentials, signing, installer execution,
//! updater activation or MSI package inspection. Uses the existing updater
//! dependencies ed25519-dalek (verification only) and sha2. The caller must
//! obtain the public key, artifact kind/architecture, repo/host and installed
//! version from independently trusted owner-approved configuration/state.
//! Private parsed fields cannot be promoted to VerifiedManifest without a
//! strict detached signature check. Version-1 parser is intentionally separate.
//!
//! Canonical ASCII, exact LF-terminated field order. EXE has eight lines;
//! MSI has two additional lower-case, unbraced canonical GUID fields.
//! Signature file is exactly 128 lower-case hex characters plus LF.
#![forbid(unsafe_code)]

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use std::fmt;

pub const MAX_MANIFEST_BYTES: usize = 8 * 1024;
pub const MAX_SIGNATURE_BYTES: usize = 129;
pub const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_ASSET_URL_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManifestError {
    ManifestTooLarge, InvalidManifestEncoding, InvalidSignatureEncoding,
    WeakKey, InvalidSignature, UnsupportedSchema, MalformedFields,
    InvalidVersion, UnsupportedFormat, UnsupportedArchitecture, UnsupportedScope,
    KindMismatch, ArchitectureMismatch, InvalidSize, InvalidDigest,
    InvalidGuid, MsiFamilyMismatch, InvalidSourcePolicy, UnapprovedAsset,
    Rollback, VersionCollision, MetadataMismatch, PayloadSize, PayloadHash,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Version { major: u8, minor: u8, patch: u16 }
impl Version {
    pub const fn new(major: u8, minor: u8, patch: u16) -> Self { Self { major, minor, patch } }
    /// Common MSI-compatible stable numeric range for both artifact kinds.
    /// No pre-release/build metadata, fourth component or leading zero.
    pub fn parse(s: &str) -> Result<Self, ManifestError> {
        if s.len() > 13 { return Err(ManifestError::InvalidVersion); }
        let mut p = s.split('.');
        let major = decimal(p.next().ok_or(ManifestError::InvalidVersion)?, 255)
            .ok_or(ManifestError::InvalidVersion)? as u8;
        let minor = decimal(p.next().ok_or(ManifestError::InvalidVersion)?, 255)
            .ok_or(ManifestError::InvalidVersion)? as u8;
        let patch = decimal(p.next().ok_or(ManifestError::InvalidVersion)?, 65_535)
            .ok_or(ManifestError::InvalidVersion)? as u16;
        if p.next().is_some() { return Err(ManifestError::InvalidVersion); }
        Ok(Self { major, minor, patch })
    }
}
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

fn decimal(s: &str, max: u64) -> Option<u64> {
    if s.is_empty() || s.len() > 20 || (s.len() > 1 && s.starts_with('0')) { return None; }
    let mut value = 0u64;
    for b in s.bytes() {
        if !b.is_ascii_digit() { return None; }
        value = value.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
        if value > max { return None; }
    }
    Some(value)
}
fn nibble(b: u8) -> Option<u8> {
    match b { b'0'..=b'9' => Some(b - b'0'), b'a'..=b'f' => Some(b - b'a' + 10), _ => None }
}
fn lower_hex<const N: usize>(s: &[u8]) -> Option<[u8; N]> {
    if s.len() != N.checked_mul(2)? { return None; }
    let mut out = [0; N];
    for (i, pair) in s.chunks_exact(2).enumerate() {
        out[i] = nibble(pair[0])? * 16 + nibble(pair[1])?;
    }
    Some(out)
}

/// Canonical MSI family/product GUID, independent of OS GUID struct byte
/// ordering. Future MSI metadata reader must normalize to the same spelling
/// before comparing. No all-zero placeholder or braces in the signed text.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct MsiGuid([u8; 16]);
impl MsiGuid {
    pub fn parse(s: &str) -> Result<Self, ManifestError> {
        let b = s.as_bytes();
        if b.len() != 36 { return Err(ManifestError::InvalidGuid); }
        let mut hex = [0u8; 32];
        let mut at = 0usize;
        for (i, &c) in b.iter().enumerate() {
            if matches!(i, 8 | 13 | 18 | 23) {
                if c != b'-' { return Err(ManifestError::InvalidGuid); }
            } else {
                if nibble(c).is_none() || at >= hex.len() { return Err(ManifestError::InvalidGuid); }
                hex[at] = c; at += 1;
            }
        }
        let value = lower_hex::<16>(&hex).ok_or(ManifestError::InvalidGuid)?;
        if value == [0; 16] { return Err(ManifestError::InvalidGuid); }
        Ok(Self(value))
    }
    pub fn bytes(self) -> [u8; 16] { self.0 }
}
impl fmt::Display for MsiGuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) { write!(f, "-")?; }
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Architecture { X64, Arm64 }
impl Architecture {
    fn parse(s: &str) -> Result<Self, ManifestError> {
        match s { "x64" => Ok(Self::X64), "arm64" => Ok(Self::Arm64),
            _ => Err(ManifestError::UnsupportedArchitecture) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtifactFormat { Exe, Msi }
impl ArtifactFormat {
    fn parse(s: &str) -> Result<Self, ManifestError> {
        match s { "exe" => Ok(Self::Exe), "msi" => Ok(Self::Msi),
            _ => Err(ManifestError::UnsupportedFormat) }
    }
    pub fn filename(self, architecture: Architecture) -> &'static str {
        match (self, architecture) {
            (Self::Exe, Architecture::X64) => "Hoek-Setup.exe",
            (Self::Msi, Architecture::X64) => "Hoek-Setup.msi",
            (Self::Exe, Architecture::Arm64) => "Hoek-Setup-arm64.exe",
            (Self::Msi, Architecture::Arm64) => "Hoek-Setup-arm64.msi",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MsiIdentity { pub upgrade_code: MsiGuid, pub product_code: MsiGuid }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtifactKind { Exe, Msi(MsiIdentity) }
impl ArtifactKind {
    pub fn format(self) -> ArtifactFormat {
        match self { Self::Exe => ArtifactFormat::Exe, Self::Msi(_) => ArtifactFormat::Msi }
    }
}

/// Independently configured kind. Signed EXE cannot be used as automatic
/// fallback for MSI, nor vice versa. A user-approved migration is a new,
/// separate policy; this pure model does not authorize or perform migration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExpectedKind { Exe, Msi { upgrade_code: MsiGuid } }

#[derive(Clone, Debug, Eq, PartialEq)]
enum Source {
    GitHub { repository: String },
    Direct { host: String, prefix: String },
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseSource { source: Source }

fn safe_segment(segment: &str) -> bool {
    !segment.is_empty() && segment != "." && segment != ".." && segment.len() <= 64 &&
        segment.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
fn approved_host(host: &str) -> bool {
    if host.len() > 253 || !host.contains('.') { return false; }
    let mut has_letter = false;
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 ||
            !label.as_bytes()[0].is_ascii_alphanumeric() ||
            !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric() ||
            !label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return false;
        }
        has_letter |= label.bytes().any(|b| b.is_ascii_lowercase());
    }
    // Require a nonnumeric final DNS label, avoiding ambiguous numeric
    // and hexadecimal/octal IPv4 spellings interpreted by URL parsers.
    // This does not resolve DNS or prove network destination trust.
    has_letter && host.rsplit('.').next().is_some_and(|last|
        last.as_bytes().first().is_some_and(u8::is_ascii_lowercase))
}
impl ReleaseSource {
    pub fn github(repository: &str) -> Result<Self, ManifestError> {
        if repository.len() > 129 { return Err(ManifestError::InvalidSourcePolicy); }
        let (owner, repo) = repository.split_once('/').ok_or(ManifestError::InvalidSourcePolicy)?;
        if !safe_segment(owner) || !safe_segment(repo) { return Err(ManifestError::InvalidSourcePolicy); }
        Ok(Self { source: Source::GitHub { repository: repository.to_owned() } })
    }
    /// A single exact independently approved HTTPS origin and path prefix,
    /// ending before /vVERSION/FILENAME. Canonical lowercase DNS host, no
    /// ports, percent escapes, query, fragments or path traversal. A direct
    /// URL must exactly match the version and filename derived from manifest.
    pub fn direct(host: &str, prefix: &str) -> Result<Self, ManifestError> {
        if !approved_host(host) || prefix.len() > 256 || !prefix.starts_with('/') ||
            !prefix[1..].split('/').all(safe_segment) ||
            "https://".len() + host.len() + prefix.len() + "/v255.255.65535/Hoek-Setup-arm64.msi".len() > MAX_ASSET_URL_BYTES {
            return Err(ManifestError::InvalidSourcePolicy);
        }
        Ok(Self { source: Source::Direct { host: host.to_owned(), prefix: prefix.to_owned() } })
    }
    fn locate(&self, value: &str, version: Version, format: ArtifactFormat, architecture: Architecture)
        -> Result<ArtifactLocator, ManifestError>
    {
        if value.is_empty() || value.len() > MAX_ASSET_URL_BYTES { return Err(ManifestError::UnapprovedAsset); }
        let filename = format.filename(architecture);
        match &self.source {
            Source::GitHub { repository } if value == filename => {
                Ok(ArtifactLocator::GitHubAsset { repository: repository.clone(), name: filename })
            }
            Source::Direct { host, prefix } => {
                let expected = format!("https://{host}{prefix}/v{version}/{filename}");
                if value != expected { return Err(ManifestError::UnapprovedAsset); }
                Ok(ArtifactLocator::DirectHttps(expected))
            }
            _ => Err(ManifestError::UnapprovedAsset),
        }
    }
    /// Exact approved GitHub REST API asset URL from separately validated
    /// release metadata. No redirected URL or credential decision here.
    /// Transport must validate actual repository/tag/name/size/asset ID and
    /// strip auth on approved cross-origin delivery; this never approves
    /// arbitrary CDN endpoints or makes a request.
    pub fn github_asset_api_url(&self, asset_id: u64) -> Option<String> {
        match &self.source {
            Source::GitHub { repository } if asset_id != 0 => Some(format!(
                "https://api.github.com/repos/{repository}/releases/assets/{asset_id}")),
            _ => None,
        }
    }
    pub fn approves_github_asset_api_url(&self, asset_id: u64, url: &str) -> bool {
        self.github_asset_api_url(asset_id).is_some_and(|expected| url == expected)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ArtifactLocator {
    /// Resolver must use the exact configured repository's approved release
    /// metadata; asset name cannot point at a different repo/host.
    GitHubAsset { repository: String, name: &'static str },
    DirectHttps(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Policy {
    pub source: ReleaseSource,
    pub architecture: Architecture,
    pub expected_kind: ExpectedKind,
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct ParsedManifest {
    version: Version,
    kind: ArtifactKind,
    architecture: Architecture,
    locator: ArtifactLocator,
    size: u64,
    sha256: [u8; 32],
}

/// Result only available after signature verification AND canonical parsing
/// against trusted policy. Network/installer caller cannot construct an
/// unsigned verified manifest from public fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedManifest {
    parsed: ParsedManifest,
    fingerprint: [u8; 32],
}
impl VerifiedManifest {
    pub fn verify(bytes: &[u8], detached_signature: &[u8], key: &VerifyingKey, policy: &Policy)
        -> Result<Self, ManifestError>
    {
        verify_signature(bytes, detached_signature, key)?;
        let parsed = parse(bytes, policy)?;
        Ok(Self { parsed, fingerprint: Sha256::digest(bytes).into() })
    }
    pub fn version(&self) -> Version { self.parsed.version }
    pub fn kind(&self) -> ArtifactKind { self.parsed.kind }
    pub fn architecture(&self) -> Architecture { self.parsed.architecture }
    pub fn locator(&self) -> &ArtifactLocator { &self.parsed.locator }
    pub fn size(&self) -> u64 { self.parsed.size }
    pub fn sha256(&self) -> [u8; 32] { self.parsed.sha256 }
    pub fn record(&self) -> ReleaseRecord {
        ReleaseRecord { version: self.version(), manifest_sha256: self.fingerprint }
    }
    /// Compare separately observed MSI metadata from a future read-only
    /// package API. EXE never passes this check, and this is not execution.
    pub fn check_msi_metadata(&self, actual: MsiMetadata) -> Result<(), ManifestError> {
        match self.kind() {
            ArtifactKind::Msi(expected) if actual.identity == expected &&
                actual.version == self.version() && actual.architecture == self.architecture() &&
                actual.per_user => Ok(()),
            _ => Err(ManifestError::MetadataMismatch),
        }
    }
    /// Bind one observed GitHub release asset to this signed manifest.
    /// Caller must fetch metadata through the approved repository's API and
    /// reject duplicate matching assets before providing evidence; no API
    /// claims authenticate themselves. This exact initial API URL does not
    /// authorize redirects or credential forwarding.
    pub fn check_github_asset(&self, actual: GitHubAssetMetadata<'_>) -> Result<String, ManifestError> {
        let ArtifactLocator::GitHubAsset { repository, name } = self.locator() else {
            return Err(ManifestError::MetadataMismatch);
        };
        if actual.draft || actual.prerelease || actual.tag != format!("v{}", self.version()) ||
            actual.id == 0 || actual.name != *name || actual.size != self.size() {
            return Err(ManifestError::MetadataMismatch);
        }
        let source = ReleaseSource::github(repository)?;
        if !source.approves_github_asset_api_url(actual.id, actual.api_url) {
            return Err(ManifestError::UnapprovedAsset);
        }
        // The metadata hash is optional (older releases may not expose it).
        // If supplied, treat mismatch/malformed as failure; the signed
        // manifest SHA256 and actual streamed payload remain authoritative.
        if let Some(hex) = actual.reported_digest {
            if hex.strip_prefix("sha256:").and_then(|s| lower_hex::<32>(s.as_bytes())) != Some(self.sha256()) {
                return Err(ManifestError::MetadataMismatch);
            }
        }
        source.github_asset_api_url(actual.id).ok_or(ManifestError::UnapprovedAsset)
    }
    pub fn payload_verifier(&self) -> PayloadVerifier {
        PayloadVerifier::new(self.size(), self.sha256())
    }
    /// Compare the actual installed version (not stale updater binary) and
    /// independently retained high-water signed release record. Equal
    /// installed version means no install. Same highest-known version with
    /// different exact signed manifest bytes is a forbidden substitution.
    pub fn evaluate(&self, installed: Version, highest: Option<ReleaseRecord>)
        -> Result<UpdateDecision, ManifestError>
    {
        if self.version() < installed || highest.is_some_and(|h| self.version() < h.version) {
            return Err(ManifestError::Rollback);
        }
        if highest.is_some_and(|h| self.version() == h.version && self.fingerprint != h.manifest_sha256) {
            return Err(ManifestError::VersionCollision);
        }
        if self.version() == installed { Ok(UpdateDecision::AlreadyCurrent) }
        else { Ok(UpdateDecision::OfferNewer) }
    }
}

fn verify_signature(bytes: &[u8], signature: &[u8], key: &VerifyingKey) -> Result<(), ManifestError> {
    if bytes.len() > MAX_MANIFEST_BYTES { return Err(ManifestError::ManifestTooLarge); }
    if key.is_weak() { return Err(ManifestError::WeakKey); }
    if signature.len() != MAX_SIGNATURE_BYTES || signature.last() != Some(&b'\n') {
        return Err(ManifestError::InvalidSignatureEncoding);
    }
    let raw = lower_hex::<64>(&signature[..128]).ok_or(ManifestError::InvalidSignatureEncoding)?;
    key.verify_strict(bytes, &Signature::from_bytes(&raw)).map_err(|_| ManifestError::InvalidSignature)
}

fn field<'a>(lines: &mut impl Iterator<Item = &'a str>, name: &str) -> Result<&'a str, ManifestError> {
    let line = lines.next().ok_or(ManifestError::MalformedFields)?;
    let (key, value) = line.split_once('=').ok_or(ManifestError::MalformedFields)?;
    if key != name || value.is_empty() { return Err(ManifestError::MalformedFields); }
    Ok(value)
}
fn parse(bytes: &[u8], policy: &Policy) -> Result<ParsedManifest, ManifestError> {
    if bytes.len() > MAX_MANIFEST_BYTES { return Err(ManifestError::ManifestTooLarge); }
    if !bytes.is_ascii() || bytes.iter().any(|&b| b != b'\n' && !(0x21..=0x7e).contains(&b)) {
        return Err(ManifestError::InvalidManifestEncoding);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ManifestError::InvalidManifestEncoding)?;
    let text = text.strip_suffix('\n').ok_or(ManifestError::MalformedFields)?;
    let mut lines = text.split('\n');
    if field(&mut lines, "schema")? != "2" { return Err(ManifestError::UnsupportedSchema); }
    let version = Version::parse(field(&mut lines, "version")?)?;
    let format = ArtifactFormat::parse(field(&mut lines, "format")?)?;
    let architecture = Architecture::parse(field(&mut lines, "architecture")?)?;
    if field(&mut lines, "scope")? != "user" { return Err(ManifestError::UnsupportedScope); }
    let asset = field(&mut lines, "asset_url")?;
    let size = decimal(field(&mut lines, "size")?, MAX_INSTALLER_BYTES)
        .filter(|&n| n > 0).ok_or(ManifestError::InvalidSize)?;
    let sha256 = lower_hex::<32>(field(&mut lines, "sha256")?.as_bytes()).ok_or(ManifestError::InvalidDigest)?;
    let kind = match format {
        ArtifactFormat::Exe => ArtifactKind::Exe,
        ArtifactFormat::Msi => {
            let upgrade_code = MsiGuid::parse(field(&mut lines, "upgrade_code")?)?;
            let product_code = MsiGuid::parse(field(&mut lines, "product_code")?)?;
            if product_code == upgrade_code { return Err(ManifestError::InvalidGuid); }
            ArtifactKind::Msi(MsiIdentity { upgrade_code, product_code })
        }
    };
    if lines.next().is_some() { return Err(ManifestError::MalformedFields); }
    if architecture != policy.architecture { return Err(ManifestError::ArchitectureMismatch); }
    match (policy.expected_kind, kind) {
        (ExpectedKind::Exe, ArtifactKind::Exe) => {}
        (ExpectedKind::Msi { upgrade_code }, ArtifactKind::Msi(actual)) => {
            if upgrade_code != actual.upgrade_code { return Err(ManifestError::MsiFamilyMismatch); }
        }
        _ => return Err(ManifestError::KindMismatch),
    }
    let locator = policy.source.locate(asset, version, format, architecture)?;
    Ok(ParsedManifest { version, kind, architecture, locator, size, sha256 })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GitHubAssetMetadata<'a> {
    pub draft: bool,
    pub prerelease: bool,
    pub tag: &'a str,
    pub name: &'a str,
    pub id: u64,
    pub size: u64,
    pub api_url: &'a str,
    pub reported_digest: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MsiMetadata {
    pub version: Version,
    pub architecture: Architecture,
    pub identity: MsiIdentity,
    /// Must be determined from actual MSI package scope/metadata by caller.
    pub per_user: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateDecision { AlreadyCurrent, OfferNewer }

/// Durable high-water record payload. Storage and provenance are separate;
/// do not accept this from a release or untrusted peer. A future caller
/// persists verified records, validates its own local state, and uses the
/// actual installed package version, not updater executable build number.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReleaseRecord { pub version: Version, pub manifest_sha256: [u8; 32] }

/// Bounded streaming hash of already obtained payload bytes. No file/network
/// reads or storage. Refuse overrun before hashing, truncated bytes at finish,
/// and mismatching digest. A failed verifier cannot be reused.
pub struct PayloadVerifier {
    expected_size: u64,
    expected_sha256: [u8; 32],
    received: u64,
    hash: Sha256,
    failed: bool,
}
impl PayloadVerifier {
    fn new(expected_size: u64, expected_sha256: [u8; 32]) -> Self {
        Self { expected_size, expected_sha256, received: 0, hash: Sha256::new(), failed: false }
    }
    pub fn received(&self) -> u64 { self.received }
    pub fn update(&mut self, chunk: &[u8]) -> Result<(), ManifestError> {
        if self.failed { return Err(ManifestError::PayloadSize); }
        let next = u64::try_from(chunk.len()).ok().and_then(|n| self.received.checked_add(n));
        let Some(next) = next.filter(|&n| n <= self.expected_size && n <= MAX_INSTALLER_BYTES) else {
            self.failed = true; return Err(ManifestError::PayloadSize);
        };
        self.hash.update(chunk);
        self.received = next;
        Ok(())
    }
    pub fn finish(self) -> Result<(), ManifestError> {
        if self.failed || self.received != self.expected_size { return Err(ManifestError::PayloadSize); }
        let observed: [u8; 32] = self.hash.finalize().into();
        if observed != self.expected_sha256 { Err(ManifestError::PayloadHash) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FAMILY: &str = "11112222-3333-4444-5555-66778899aabb";
    const PRODUCT: &str = "00112233-4455-6677-8899-aabbccddeeff";
    const SHA_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    // Public verification-only vector, RFC 8032 section 7.1 TEST 1.
    // No signing keys, signer, or newly generated signature fixture.
    // https://www.rfc-editor.org/rfc/rfc8032#section-7.1
    const PUBLIC_KEY: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
    const SIGNATURE_EMPTY: &str = concat!(
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155",
        "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b", "\n");
    fn public_key() -> VerifyingKey {
        VerifyingKey::from_bytes(&lower_hex::<32>(PUBLIC_KEY.as_bytes()).unwrap()).unwrap()
    }
    fn version(s: &str) -> Version { Version::parse(s).unwrap() }
    fn guid(s: &str) -> MsiGuid { MsiGuid::parse(s).unwrap() }
    fn github() -> ReleaseSource { ReleaseSource::github("Skiftare/hoek-wm").unwrap() }
    fn exe_policy() -> Policy {
        Policy { source: github(), architecture: Architecture::X64, expected_kind: ExpectedKind::Exe }
    }
    fn msi_policy() -> Policy {
        Policy { expected_kind: ExpectedKind::Msi { upgrade_code: guid(FAMILY) }, ..exe_policy() }
    }
    fn common(format: &str, arch: &str, asset: &str, ver: &str) -> String {
        format!("schema=2\nversion={ver}\nformat={format}\narchitecture={arch}\nscope=user\nasset_url={asset}\nsize=3\nsha256={SHA_ABC}\n")
    }
    fn exe(ver: &str) -> String { common("exe", "x64", "Hoek-Setup.exe", ver) }
    fn msi(ver: &str) -> String {
        format!("{}upgrade_code={FAMILY}\nproduct_code={PRODUCT}\n",
            common("msi", "x64", "Hoek-Setup.msi", ver))
    }
    /// Pure parser/decision fixtures. These are deliberately not signed or
    /// accepted by the public verify entry point. Production construction of
    /// VerifiedManifest remains exclusively strict signature verification.
    fn structural_fixture(text: &str, policy: &Policy) -> VerifiedManifest {
        VerifiedManifest { parsed: parse(text.as_bytes(), policy).unwrap(),
            fingerprint: Sha256::digest(text.as_bytes()).into() }
    }

    #[test]
    fn canonical_version_msi_limits_and_numeric_order() {
        assert_eq!(version("255.255.65535").to_string(), "255.255.65535");
        assert!(version("0.3.10") > version("0.3.9"));
        for bad in ["", "1", "1.2", "1.2.3.4", "v1.2.3", "1.2.3-rc", "1.2.3+build",
            "01.2.3", "1.02.3", "1.2.03", "256.0.0", "1.256.0", "1.2.65536", "1.2. 3", "1.2.-1"] {
            assert_eq!(Version::parse(bad), Err(ManifestError::InvalidVersion));
        }
    }

    #[test]
    fn canonical_msi_guids_and_metadata() {
        let manifest = structural_fixture(&msi("0.3.1"), &msi_policy());
        let identity = MsiIdentity { upgrade_code: guid(FAMILY), product_code: guid(PRODUCT) };
        assert_eq!(identity.product_code.to_string(), PRODUCT);
        assert_eq!(manifest.kind(), ArtifactKind::Msi(identity));
        let mut actual = MsiMetadata { version: version("0.3.1"), architecture: Architecture::X64,
            identity, per_user: true };
        assert_eq!(manifest.check_msi_metadata(actual), Ok(()));
        actual.per_user = false;
        assert_eq!(manifest.check_msi_metadata(actual), Err(ManifestError::MetadataMismatch));
        actual.per_user = true; actual.identity.product_code = guid("c0112233-4455-6677-8899-aabbccddeeff");
        assert_eq!(manifest.check_msi_metadata(actual), Err(ManifestError::MetadataMismatch));
        actual.identity = identity; actual.version = version("0.3.0");
        assert_eq!(manifest.check_msi_metadata(actual), Err(ManifestError::MetadataMismatch));
        for bad in ["00000000-0000-0000-0000-000000000000", "{00112233-4455-6677-8899-aabbccddeeff}",
            "00112233-4455-6677-8899-AABBCCDDEEFF", "00112233445566778899aabbccddeeff",
            "00112233-4455-6677-8899-aabbccddeefg"] {
            assert_eq!(MsiGuid::parse(bad), Err(ManifestError::InvalidGuid));
        }
        assert_eq!(parse(msi("0.3.1").replace(PRODUCT, FAMILY).as_bytes(), &msi_policy()), Err(ManifestError::InvalidGuid));
    }

    #[test]
    fn exe_msi_kind_family_arch_scope_no_fallback() {
        assert!(parse(exe("0.3.1").as_bytes(), &exe_policy()).is_ok());
        assert!(parse(msi("0.3.1").as_bytes(), &msi_policy()).is_ok());
        assert_eq!(parse(exe("0.3.1").as_bytes(), &msi_policy()), Err(ManifestError::KindMismatch));
        assert_eq!(parse(msi("0.3.1").as_bytes(), &exe_policy()), Err(ManifestError::KindMismatch));
        let wrong_family = Policy { expected_kind: ExpectedKind::Msi { upgrade_code: guid(PRODUCT) }, ..msi_policy() };
        assert_eq!(parse(msi("0.3.1").as_bytes(), &wrong_family), Err(ManifestError::MsiFamilyMismatch));
        assert_eq!(parse(exe("0.3.1").replace("scope=user", "scope=machine").as_bytes(), &exe_policy()),
            Err(ManifestError::UnsupportedScope));
        assert_eq!(parse(exe("0.3.1").replace("format=exe", "format=zip").as_bytes(), &exe_policy()),
            Err(ManifestError::UnsupportedFormat));
        assert_eq!(parse(exe("0.3.1").replace("architecture=x64", "architecture=x86").as_bytes(), &exe_policy()),
            Err(ManifestError::UnsupportedArchitecture));
        let arm = common("exe", "arm64", "Hoek-Setup-arm64.exe", "0.3.1");
        assert_eq!(parse(arm.as_bytes(), &exe_policy()), Err(ManifestError::ArchitectureMismatch));
        let arm_policy = Policy { architecture: Architecture::Arm64, ..exe_policy() };
        assert!(parse(arm.as_bytes(), &arm_policy).is_ok());
        assert_eq!(parse(arm.replace("Hoek-Setup-arm64.exe", "Hoek-Setup.exe").as_bytes(), &arm_policy),
            Err(ManifestError::UnapprovedAsset));
    }

    #[test]
    fn signature_before_manifest_no_unsigned_fallback() {
        let key = public_key();
        assert_eq!(verify_signature(b"", SIGNATURE_EMPTY.as_bytes(), &key), Ok(())); // RFC public vector
        assert_eq!(verify_signature(b"x", SIGNATURE_EMPTY.as_bytes(), &key), Err(ManifestError::InvalidSignature));
        // A valid signature over an empty byte sequence isn't a manifest.
        assert_eq!(VerifiedManifest::verify(b"", SIGNATURE_EMPTY.as_bytes(), &key, &exe_policy()),
            Err(ManifestError::MalformedFields));
        let data = exe("0.3.1");
        assert_eq!(VerifiedManifest::verify(data.as_bytes(), SIGNATURE_EMPTY.as_bytes(), &key, &exe_policy()),
            Err(ManifestError::InvalidSignature));
        assert_eq!(VerifiedManifest::verify(data.as_bytes(), b"", &key, &exe_policy()),
            Err(ManifestError::InvalidSignatureEncoding));
        let uppercase = SIGNATURE_EMPTY.to_ascii_uppercase();
        assert_eq!(verify_signature(b"", uppercase.as_bytes(), &key), Err(ManifestError::InvalidSignatureEncoding));
        assert_eq!(verify_signature(b"", SIGNATURE_EMPTY.trim_end().as_bytes(), &key), Err(ManifestError::InvalidSignatureEncoding));
        let weak = VerifyingKey::from_bytes(&[0; 32]).unwrap();
        assert_eq!(verify_signature(b"", SIGNATURE_EMPTY.as_bytes(), &weak), Err(ManifestError::WeakKey));
    }

    #[test]
    fn exact_schema_fields_no_unknown_duplicate_trailing_or_noncanonical_encoding() {
        let s = exe("0.3.1");
        assert_eq!(parse(s.replace("schema=2", "schema=1").as_bytes(), &exe_policy()), Err(ManifestError::UnsupportedSchema));
        assert_eq!(parse(s.replace("schema=2", "schema=03").as_bytes(), &exe_policy()), Err(ManifestError::UnsupportedSchema));
        assert_eq!(parse(s.trim_end().as_bytes(), &exe_policy()), Err(ManifestError::MalformedFields));
        assert_eq!(parse((s.clone() + "\n").as_bytes(), &exe_policy()), Err(ManifestError::MalformedFields));
        assert_eq!(parse((s.clone() + "sha256=abc\n").as_bytes(), &exe_policy()), Err(ManifestError::MalformedFields));
        assert_eq!(parse((s.clone() + "upgrade_code=abc\nproduct_code=abc\n").as_bytes(), &exe_policy()), Err(ManifestError::MalformedFields));
        assert_eq!(parse(s.replace("version=0.3.1", "size=3").as_bytes(), &exe_policy()), Err(ManifestError::MalformedFields));
        assert_eq!(parse(s.replace("\n", "\r\n").as_bytes(), &exe_policy()), Err(ManifestError::InvalidManifestEncoding));
        assert_eq!(parse(s.replace("size=3", "size= 3").as_bytes(), &exe_policy()), Err(ManifestError::InvalidManifestEncoding));
        assert_eq!(parse(s.replace("size=3", "size=三").as_bytes(), &exe_policy()), Err(ManifestError::InvalidManifestEncoding));
        assert_eq!(parse(msi("0.3.1").replace(&format!("product_code={PRODUCT}\n"), "").as_bytes(), &msi_policy()),
            Err(ManifestError::MalformedFields));
        assert_eq!(parse(&vec![b'a'; MAX_MANIFEST_BYTES + 1], &exe_policy()), Err(ManifestError::ManifestTooLarge));
        assert_eq!(verify_signature(&vec![b'a'; MAX_MANIFEST_BYTES + 1], b"", &public_key()), Err(ManifestError::ManifestTooLarge));
    }

    #[test]
    fn exact_size_and_sha_bounds() {
        let s = exe("0.3.1");
        for bad in ["0", "03", "-1", "+1", "536870913", "9999999999999999999999999"] {
            assert_eq!(parse(s.replace("size=3", &format!("size={bad}")).as_bytes(), &exe_policy()), Err(ManifestError::InvalidSize));
        }
        assert_eq!(parse(s.replace("size=3", &format!("size={MAX_INSTALLER_BYTES}")).as_bytes(), &exe_policy()).unwrap().size,
            MAX_INSTALLER_BYTES);
        for bad in ["abcd".to_owned(), SHA_ABC.to_ascii_uppercase(), "g".repeat(64), "0".repeat(65)] {
            assert_eq!(parse(s.replace(SHA_ABC, &bad).as_bytes(), &exe_policy()), Err(ManifestError::InvalidDigest));
        }
    }

    #[test]
    fn github_asset_name_and_exact_api_origin() {
        let policy = exe_policy();
        let parsed = parse(exe("0.3.1").as_bytes(), &policy).unwrap();
        assert_eq!(parsed.locator, ArtifactLocator::GitHubAsset { repository: "Skiftare/hoek-wm".to_owned(), name: "Hoek-Setup.exe" });
        for bad in ["Hoek-Setup.msi", "hoek-setup.exe", "../Hoek-Setup.exe", "Hoek-Setup.exe?x",
            "https://github.com/Skiftare/hoek-wm/releases/download/v0.3.1/Hoek-Setup.exe"] {
            assert_eq!(parse(exe("0.3.1").replace("Hoek-Setup.exe", bad).as_bytes(), &policy), Err(ManifestError::UnapprovedAsset));
        }
        let url = "https://api.github.com/repos/Skiftare/hoek-wm/releases/assets/123";
        assert!(policy.source.approves_github_asset_api_url(123, url));
        assert!(!policy.source.approves_github_asset_api_url(124, url));
        assert!(!policy.source.approves_github_asset_api_url(0, url));
        assert!(!policy.source.approves_github_asset_api_url(123, &url.replace("api.github.com", "api.github.com.evil.example")));
        assert!(!policy.source.approves_github_asset_api_url(123, &url.replace("https", "http")));
        assert!(!policy.source.approves_github_asset_api_url(123, &format!("{url}?token=value")));
        for repo in ["", "owner", "owner/.", "owner/../../repo", "owner/repo?x", "owner/repo/extra"] {
            assert_eq!(ReleaseSource::github(repo), Err(ManifestError::InvalidSourcePolicy));
        }
    }

    #[test]
    fn github_metadata_binds_version_kind_size_and_exact_url() {
        let m = structural_fixture(&exe("0.3.1"), &exe_policy());
        let url = "https://api.github.com/repos/Skiftare/hoek-wm/releases/assets/123";
        let digest = format!("sha256:{SHA_ABC}");
        let mut a = GitHubAssetMetadata { draft: false, prerelease: false, tag: "v0.3.1",
            name: "Hoek-Setup.exe", size: 3, id: 123, api_url: url, reported_digest: Some(&digest) };
        assert_eq!(m.check_github_asset(a), Ok(url.to_owned()));
        a.reported_digest = None;
        assert_eq!(m.check_github_asset(a), Ok(url.to_owned()));
        a.tag = "v0.3.2"; assert_eq!(m.check_github_asset(a), Err(ManifestError::MetadataMismatch));
        a.tag = "v0.3.1"; a.draft = true;
        assert_eq!(m.check_github_asset(a), Err(ManifestError::MetadataMismatch));
        a.draft = false; a.prerelease = true;
        assert_eq!(m.check_github_asset(a), Err(ManifestError::MetadataMismatch));
        a.prerelease = false; a.size = 4;
        assert_eq!(m.check_github_asset(a), Err(ManifestError::MetadataMismatch));
        a.size = 3; a.name = "Hoek-Setup.msi";
        assert_eq!(m.check_github_asset(a), Err(ManifestError::MetadataMismatch));
        a.name = "Hoek-Setup.exe"; a.api_url = "https://api.github.com/repos/other/repo/releases/assets/123";
        assert_eq!(m.check_github_asset(a), Err(ManifestError::UnapprovedAsset));
        a.api_url = url; a.reported_digest = Some("sha256:bad");
        assert_eq!(m.check_github_asset(a), Err(ManifestError::MetadataMismatch));
    }

    #[test]
    fn direct_exact_host_scheme_version_asset_path_and_no_credentials() {
        let source = ReleaseSource::direct("releases.example.org", "/hoek/stable").unwrap();
        let policy = Policy { source, ..msi_policy() };
        let url = "https://releases.example.org/hoek/stable/v0.3.1/Hoek-Setup.msi";
        let s = msi("0.3.1").replace("asset_url=Hoek-Setup.msi", &format!("asset_url={url}"));
        assert_eq!(parse(s.as_bytes(), &policy).unwrap().locator, ArtifactLocator::DirectHttps(url.to_owned()));
        for bad in [
            url.replace("https:", "http:"),
            url.replace("releases.example.org", "releases.example.org.evil"),
            url.replace("releases.example.org", "evil@releases.example.org"),
            url.replace("releases.example.org", "releases.example.org:443"),
            url.replace("releases.example.org", "Releases.example.org"),
            url.replace("/v0.3.1/", "/v0.3.2/"),
            url.replace("/stable/", "/stable/../stable/"),
            url.replace("Hoek-Setup.msi", "Hoek-Setup.exe"),
            url.replace("Hoek-Setup.msi", "%48oek-Setup.msi"),
            format!("{url}?x=y"), format!("{url}#fragment"), "Hoek-Setup.msi".to_owned(),
        ] {
            assert_eq!(parse(s.replace(url, &bad).as_bytes(), &policy), Err(ManifestError::UnapprovedAsset), "{bad}");
        }
        assert!(policy.source.github_asset_api_url(123).is_none());
        for host in ["localhost", "127.0.0.1", "host.example:443", "https://host.example", "user@host.example",
            "host.example.", "host..example", "HOST.example", "host-.example", "[::1]", "host.example/path", "0x7f.0.0.1", "foo.123"] {
            assert_eq!(ReleaseSource::direct(host, "/hoek/stable"), Err(ManifestError::InvalidSourcePolicy));
        }
        for prefix in ["", "hoek", "/", "/hoek/", "/hoek//stable", "/hoek/../stable", "/hoek/%2e", "/hoek?x"] {
            assert_eq!(ReleaseSource::direct("releases.example.org", prefix), Err(ManifestError::InvalidSourcePolicy));
        }
    }

    #[test]
    fn no_rollback_or_same_version_substitution() {
        let a = structural_fixture(&exe("0.3.1"), &exe_policy());
        let b = structural_fixture(&exe("0.3.2"), &exe_policy());
        assert_eq!(a.evaluate(version("0.3.0"), None), Ok(UpdateDecision::OfferNewer));
        assert_eq!(a.evaluate(version("0.3.1"), None), Ok(UpdateDecision::AlreadyCurrent));
        assert_eq!(a.evaluate(version("0.3.2"), None), Err(ManifestError::Rollback));
        assert_eq!(a.evaluate(version("0.3.0"), Some(b.record())), Err(ManifestError::Rollback));
        assert_eq!(b.evaluate(version("0.3.1"), Some(b.record())), Ok(UpdateDecision::OfferNewer));
        assert_eq!(b.evaluate(version("0.3.2"), Some(b.record())), Ok(UpdateDecision::AlreadyCurrent));
        let changed = structural_fixture(&exe("0.3.2").replace("size=3", "size=4"), &exe_policy());
        assert_eq!(changed.evaluate(version("0.3.1"), Some(b.record())), Err(ManifestError::VersionCollision));
        let different_kind = structural_fixture(&msi("0.3.2"), &msi_policy());
        assert_eq!(different_kind.evaluate(version("0.3.1"), Some(b.record())), Err(ManifestError::VersionCollision));
    }

    #[test]
    fn bounded_streaming_payload_hash_and_size() {
        let m = structural_fixture(&msi("0.3.1"), &msi_policy());
        let mut v = m.payload_verifier();
        assert_eq!(v.update(b"a"), Ok(())); assert_eq!(v.received(), 1);
        assert_eq!(v.update(b""), Ok(()));
        assert_eq!(v.update(b"bc"), Ok(())); assert_eq!(v.received(), 3);
        assert_eq!(v.finish(), Ok(()));
        let mut v = m.payload_verifier(); v.update(b"ab").unwrap();
        assert_eq!(v.finish(), Err(ManifestError::PayloadSize));
        let mut v = m.payload_verifier(); v.update(b"abd").unwrap();
        assert_eq!(v.finish(), Err(ManifestError::PayloadHash));
        let mut v = m.payload_verifier(); v.update(b"abc").unwrap();
        assert_eq!(v.update(b"d"), Err(ManifestError::PayloadSize));
        assert_eq!(v.received(), 3);
        assert_eq!(v.update(b""), Err(ManifestError::PayloadSize));
        assert_eq!(v.finish(), Err(ManifestError::PayloadSize));
    }
}
