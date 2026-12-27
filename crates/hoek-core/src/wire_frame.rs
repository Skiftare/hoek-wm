//! Pure bounded framing foundation for Hoek's future local protocol.
//!
//! No named pipe/network/OS transport, JSON parser, role authorization,
//! native action or executable payload. Text envelopes are only validated
//! UTF-8 bytes here; a separate typed parser and authenticated transport
//! must validate semantics, permissions and user consent before use.
//!
//! Wire v1: u32 LE body length (not including length prefix), then
//! [wire_version:u8, tag:u8, reserved:u16=0], then payload.
//! The wire version is not the negotiated Hoek protocol major/minor.
//! Fixed binary handshake and resync records use little endian integers.
//! No private user data is represented by this module.
#![forbid(unsafe_code)]

use std::collections::VecDeque;

pub const WIRE_VERSION: u8 = 1;
pub const LENGTH_BYTES: usize = 4;
pub const HEADER_BYTES: usize = 4;
pub const MAX_REQUEST_BYTES: usize = 8 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 8 * 1024;
pub const MAX_SNAPSHOT_BYTES: usize = 64 * 1024;
pub const MAX_BODY_BYTES: usize = HEADER_BYTES + MAX_SNAPSHOT_BYTES;
pub const MAX_FRAME_BYTES: usize = LENGTH_BYTES + MAX_BODY_BYTES;
/// Logical retained encoded bytes (partial input + all ready frames).
/// Allocation capacity can include bounded geometric slack; this is not an
/// RSS claim or a substitute for transport-wide/concurrent-client caps.
pub const MAX_PENDING_BYTES: usize = 2 * MAX_FRAME_BYTES;
pub const MAX_READY_FRAMES: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WireError {
    LengthTooSmall,
    FrameTooLarge,
    UnsupportedWireVersion,
    UnknownTag,
    ReservedBits,
    InvalidPayloadLength,
    InvalidPayload,
    InvalidUtf8,
    Allocation,
    Truncated,
    TrailingData,
    Closed,
    Poisoned,
    UnexpectedTag,
    HandshakeNotConfirmed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum FrameTag {
    Hello = 1,
    Welcome = 2,
    HandshakeRejected = 3,
    RequestEnvelope = 4,
    ResponseEnvelope = 5,
    SnapshotEnvelope = 6,
    ResyncRequired = 7,
}
impl FrameTag {
    fn from_byte(byte: u8) -> Result<Self, WireError> {
        match byte {
            1 => Ok(Self::Hello), 2 => Ok(Self::Welcome), 3 => Ok(Self::HandshakeRejected),
            4 => Ok(Self::RequestEnvelope), 5 => Ok(Self::ResponseEnvelope),
            6 => Ok(Self::SnapshotEnvelope), 7 => Ok(Self::ResyncRequired),
            _ => Err(WireError::UnknownTag),
        }
    }
    fn length_bounds(self) -> (usize, usize) {
        match self {
            Self::Hello => (8, 8),
            Self::Welcome => (22, 22),
            Self::HandshakeRejected => (2, 2),
            Self::RequestEnvelope => (1, MAX_REQUEST_BYTES),
            Self::ResponseEnvelope => (1, MAX_RESPONSE_BYTES),
            Self::SnapshotEnvelope => (1, MAX_SNAPSHOT_BYTES),
            Self::ResyncRequired => (24, 24),
        }
    }
    fn validate_len(self, length: usize) -> Result<(), WireError> {
        let (min, max) = self.length_bounds();
        if (min..=max).contains(&length) { Ok(()) } else { Err(WireError::InvalidPayloadLength) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HelloFields {
    pub protocol_major: u16,
    pub min_minor: u16,
    pub max_minor: u16,
    pub requested_capabilities: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WelcomeFields {
    pub protocol_major: u16,
    pub protocol_minor: u16,
    pub granted_capabilities: u16,
    pub instance: u128,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum RejectionCode {
    UnsupportedVersion = 1,
    InvalidHello = 2,
    Denied = 3,
    Busy = 4,
}
impl RejectionCode {
    fn decode(value: u16) -> Result<Self, WireError> {
        match value {
            1 => Ok(Self::UnsupportedVersion), 2 => Ok(Self::InvalidHello),
            3 => Ok(Self::Denied), 4 => Ok(Self::Busy),
            _ => Err(WireError::InvalidPayload),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResyncFields { pub instance: u128, pub revision: u64 }

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    Some(u16::from_le_bytes(bytes.get(offset..end)?.try_into().ok()?))
}
fn read_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    Some(u64::from_le_bytes(bytes.get(offset..end)?.try_into().ok()?))
}
fn read_u128(bytes: &[u8], offset: usize) -> Option<u128> {
    let end = offset.checked_add(16)?;
    Some(u128::from_le_bytes(bytes.get(offset..end)?.try_into().ok()?))
}
fn parse_hello(payload: &[u8]) -> Option<HelloFields> {
    Some(HelloFields {
        protocol_major: read_u16(payload, 0)?, min_minor: read_u16(payload, 2)?,
        max_minor: read_u16(payload, 4)?, requested_capabilities: read_u16(payload, 6)?,
    })
}
fn parse_welcome(payload: &[u8]) -> Option<WelcomeFields> {
    Some(WelcomeFields {
        protocol_major: read_u16(payload, 0)?, protocol_minor: read_u16(payload, 2)?,
        granted_capabilities: read_u16(payload, 4)?, instance: read_u128(payload, 6)?,
    })
}
fn parse_resync(payload: &[u8]) -> Option<ResyncFields> {
    Some(ResyncFields { instance: read_u128(payload, 0)?, revision: read_u64(payload, 16)? })
}

fn validate_payload(tag: FrameTag, payload: &[u8]) -> Result<(), WireError> {
    tag.validate_len(payload.len())?;
    match tag {
        FrameTag::Hello => {
            let h = parse_hello(payload).ok_or(WireError::InvalidPayload)?;
            // Unknown protocol major/capability values are handled by actual
            // protocol negotiation, not confused with this framing version.
            if h.protocol_major == 0 || h.min_minor > h.max_minor {
                return Err(WireError::InvalidPayload);
            }
        }
        FrameTag::Welcome => {
            let w = parse_welcome(payload).ok_or(WireError::InvalidPayload)?;
            if w.protocol_major == 0 || w.instance == 0 || w.granted_capabilities == 0 {
                return Err(WireError::InvalidPayload);
            }
        }
        FrameTag::HandshakeRejected => {
            RejectionCode::decode(read_u16(payload, 0).ok_or(WireError::InvalidPayload)?)?;
        }
        FrameTag::ResyncRequired => {
            let r = parse_resync(payload).ok_or(WireError::InvalidPayload)?;
            if r.instance == 0 || r.revision == 0 { return Err(WireError::InvalidPayload); }
        }
        FrameTag::RequestEnvelope | FrameTag::ResponseEnvelope | FrameTag::SnapshotEnvelope => {
            // Framing only, not a JSON or typed command acceptance test.
            std::str::from_utf8(payload).map_err(|_| WireError::InvalidUtf8)?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    tag: FrameTag,
    payload: Vec<u8>,
}
impl Frame {
    /// Validate before allocating/copying. The caller owns its input slice;
    /// this function does not allocate based on an unchecked length.
    pub fn new(tag: FrameTag, payload: &[u8]) -> Result<Self, WireError> {
        validate_payload(tag, payload)?;
        let mut owned = Vec::new();
        owned.try_reserve_exact(payload.len()).map_err(|_| WireError::Allocation)?;
        owned.extend_from_slice(payload);
        Ok(Self { tag, payload: owned })
    }
    fn from_owned(tag: FrameTag, payload: Vec<u8>) -> Result<Self, WireError> {
        validate_payload(tag, &payload)?;
        Ok(Self { tag, payload })
    }
    pub fn hello(fields: HelloFields) -> Result<Self, WireError> {
        let mut b = [0; 8];
        b[0..2].copy_from_slice(&fields.protocol_major.to_le_bytes());
        b[2..4].copy_from_slice(&fields.min_minor.to_le_bytes());
        b[4..6].copy_from_slice(&fields.max_minor.to_le_bytes());
        b[6..8].copy_from_slice(&fields.requested_capabilities.to_le_bytes());
        Self::new(FrameTag::Hello, &b)
    }
    pub fn welcome(fields: WelcomeFields) -> Result<Self, WireError> {
        let mut b = [0; 22];
        b[0..2].copy_from_slice(&fields.protocol_major.to_le_bytes());
        b[2..4].copy_from_slice(&fields.protocol_minor.to_le_bytes());
        b[4..6].copy_from_slice(&fields.granted_capabilities.to_le_bytes());
        b[6..22].copy_from_slice(&fields.instance.to_le_bytes());
        Self::new(FrameTag::Welcome, &b)
    }
    pub fn rejected(code: RejectionCode) -> Result<Self, WireError> {
        Self::new(FrameTag::HandshakeRejected, &(code as u16).to_le_bytes())
    }
    pub fn resync(fields: ResyncFields) -> Result<Self, WireError> {
        let mut b = [0; 24];
        b[0..16].copy_from_slice(&fields.instance.to_le_bytes());
        b[16..24].copy_from_slice(&fields.revision.to_le_bytes());
        Self::new(FrameTag::ResyncRequired, &b)
    }
    pub fn tag(&self) -> FrameTag { self.tag }
    pub fn payload(&self) -> &[u8] { &self.payload }
    pub fn hello_fields(&self) -> Option<HelloFields> {
        (self.tag == FrameTag::Hello).then(|| parse_hello(&self.payload)).flatten()
    }
    pub fn welcome_fields(&self) -> Option<WelcomeFields> {
        (self.tag == FrameTag::Welcome).then(|| parse_welcome(&self.payload)).flatten()
    }
    pub fn rejection_code(&self) -> Option<RejectionCode> {
        if self.tag == FrameTag::HandshakeRejected {
            RejectionCode::decode(read_u16(&self.payload, 0)?).ok()
        } else { None }
    }
    pub fn resync_fields(&self) -> Option<ResyncFields> {
        (self.tag == FrameTag::ResyncRequired).then(|| parse_resync(&self.payload)).flatten()
    }
    pub fn text(&self) -> Option<&str> {
        if matches!(self.tag, FrameTag::RequestEnvelope | FrameTag::ResponseEnvelope | FrameTag::SnapshotEnvelope) {
            std::str::from_utf8(&self.payload).ok()
        } else { None }
    }
    pub fn encoded_len(&self) -> usize { LENGTH_BYTES + HEADER_BYTES + self.payload.len() }
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        // Private validated fields cannot be mutated by callers.
        validate_payload(self.tag, &self.payload)?;
        let mut out = Vec::new();
        out.try_reserve_exact(self.encoded_len()).map_err(|_| WireError::Allocation)?;
        out.extend_from_slice(&((HEADER_BYTES + self.payload.len()) as u32).to_le_bytes());
        out.extend_from_slice(&[WIRE_VERSION, self.tag as u8, 0, 0]);
        out.extend_from_slice(&self.payload);
        Ok(out)
    }
}

fn body_length(bytes: [u8; LENGTH_BYTES]) -> Result<usize, WireError> {
    let length = u32::from_le_bytes(bytes) as usize;
    if length < HEADER_BYTES { Err(WireError::LengthTooSmall) }
    else if length > MAX_BODY_BYTES { Err(WireError::FrameTooLarge) }
    else { Ok(length) }
}
fn header_tag(bytes: [u8; HEADER_BYTES], payload_len: usize) -> Result<FrameTag, WireError> {
    if bytes[0] != WIRE_VERSION { return Err(WireError::UnsupportedWireVersion); }
    let tag = FrameTag::from_byte(bytes[1])?;
    if bytes[2] != 0 || bytes[3] != 0 { return Err(WireError::ReservedBits); }
    tag.validate_len(payload_len)?;
    Ok(tag)
}

/// Single exact frame API for fixtures or already bounded messages.
/// A second frame, or any extra suffix, is explicitly trailing data.
/// For incremental multi-frame input use StreamDecoder.
pub fn decode_exact(bytes: &[u8]) -> Result<Frame, WireError> {
    let prefix = bytes.get(..LENGTH_BYTES).ok_or(WireError::Truncated)?;
    let length = body_length(prefix.try_into().map_err(|_| WireError::Truncated)?)?;
    let total = LENGTH_BYTES + length;
    if bytes.len() < total { return Err(WireError::Truncated); }
    if bytes.len() > total { return Err(WireError::TrailingData); }
    let header = bytes.get(LENGTH_BYTES..LENGTH_BYTES + HEADER_BYTES).ok_or(WireError::Truncated)?;
    let tag = header_tag(header.try_into().map_err(|_| WireError::Truncated)?, length - HEADER_BYTES)?;
    Frame::new(tag, bytes.get(LENGTH_BYTES + HEADER_BYTES..).ok_or(WireError::Truncated)?)
}

#[derive(Default)]
struct Assembly {
    length: [u8; LENGTH_BYTES],
    length_read: usize,
    expected_payload: usize,
    header: [u8; HEADER_BYTES],
    header_read: usize,
    tag: Option<FrameTag>,
    payload: Vec<u8>,
}

/// A bounded queue plus one partial frame. All malformed-input errors
/// poison the stream and discard queued/current frames. The caller must
/// close that connection; there is no byte scanning to find another header.
/// Queue saturation is ordinary backpressure, not a malformed-input error.
///
/// push accepts a prefix of the caller's chunk, returning bytes consumed.
/// The caller retains its unconsumed suffix, drains frames, and retries
/// that suffix. A nonempty input with zero consumed means drain ready frames.
/// Even a huge input slice cannot cause unbounded copies or queue growth.
#[derive(Default)]
pub struct StreamDecoder {
    assembly: Assembly,
    ready: VecDeque<Frame>,
    pending: usize,
    closed: bool,
    failed: bool,
}
impl StreamDecoder {
    pub fn new() -> Self { Self::default() }
    pub fn pending_bytes(&self) -> usize { self.pending }
    pub fn ready_frames(&self) -> usize { self.ready.len() }
    pub fn is_failed(&self) -> bool { self.failed }
    pub fn pop(&mut self) -> Option<Frame> {
        let frame = self.ready.pop_front()?;
        // Every complete frame was charged while being assembled.
        self.pending -= frame.encoded_len();
        Some(frame)
    }
    fn poison(&mut self, error: WireError) -> WireError {
        self.failed = true;
        self.assembly = Assembly::default();
        self.ready.clear();
        self.pending = 0;
        error
    }
    pub fn push(&mut self, input: &[u8]) -> Result<usize, WireError> {
        if self.failed { return Err(WireError::Poisoned); }
        if self.closed { return Err(WireError::Closed); }
        match self.consume(input) {
            Ok(n) => Ok(n),
            Err(error) => Err(self.poison(error)),
        }
    }
    fn consume(&mut self, input: &[u8]) -> Result<usize, WireError> {
        let mut consumed = 0;
        while consumed < input.len() && self.ready.len() < MAX_READY_FRAMES && self.pending < MAX_PENDING_BYTES {
            let free = (MAX_PENDING_BYTES - self.pending).min(input.len() - consumed);
            let a = &mut self.assembly;
            if a.length_read < LENGTH_BYTES {
                let n = (LENGTH_BYTES - a.length_read).min(free);
                a.length[a.length_read..a.length_read + n].copy_from_slice(&input[consumed..consumed + n]);
                a.length_read += n; consumed += n; self.pending += n;
                if a.length_read == LENGTH_BYTES {
                    a.expected_payload = body_length(a.length)? - HEADER_BYTES;
                }
                continue;
            }
            if a.header_read < HEADER_BYTES {
                let n = (HEADER_BYTES - a.header_read).min(free);
                a.header[a.header_read..a.header_read + n].copy_from_slice(&input[consumed..consumed + n]);
                a.header_read += n; consumed += n; self.pending += n;
                if a.header_read == HEADER_BYTES {
                    // Reject unknown tags/versions/too-large tag-specific body
                    // before allocating even one payload byte.
                    a.tag = Some(header_tag(a.header, a.expected_payload)?);
                }
                continue;
            }
            let remaining = a.expected_payload - a.payload.len();
            // All current tags require nonempty payload, checked at header.
            let n = remaining.min(free);
            let needed = a.payload.len() + n;
            if needed > a.payload.capacity() {
                // Geometric growth avoids O(n^2) reallocation for one-byte
                // chunks and never requests more than this frame's capped
                // payload. Completed frames retain only bounded payloads.
                let desired = a.payload.capacity().max(64).saturating_mul(2)
                    .min(a.expected_payload).max(needed);
                a.payload.try_reserve_exact(desired - a.payload.len()).map_err(|_| WireError::Allocation)?;
            }
            a.payload.extend_from_slice(&input[consumed..consumed + n]);
            consumed += n; self.pending += n;
            if a.payload.len() == a.expected_payload {
                let tag = a.tag.ok_or(WireError::InvalidPayload)?;
                let frame = Frame::from_owned(tag, std::mem::take(&mut a.payload))?;
                self.ready.try_reserve(1).map_err(|_| WireError::Allocation)?;
                self.ready.push_back(frame);
                self.assembly = Assembly::default();
            }
        }
        Ok(consumed)
    }
    /// Mark transport EOF. A partially received frame is a hard error even
    /// if earlier valid frames were queued. Complete queued frames may still
    /// be drained after clean finish; no additional input accepted.
    pub fn finish(&mut self) -> Result<(), WireError> {
        if self.failed { return Err(WireError::Poisoned); }
        if self.closed { return Ok(()); }
        if self.assembly.length_read != 0 {
            return Err(self.poison(WireError::Truncated));
        }
        self.closed = true;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IncomingSide { Server, Client }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandshakeState { AwaitFirst, NeedsDecision, Established, Rejected, Failed }

/// Pure direction/order check. Receiving a well-framed hello or welcome
/// does not authenticate a peer or establish protocol compatibility.
/// Explicit confirm must follow actual external authentication/negotiation.
/// No automatic permission grant, and no retry/re-handshake on same stream.
pub struct IncomingGate { side: IncomingSide, state: HandshakeState }
impl IncomingGate {
    pub fn new(side: IncomingSide) -> Self { Self { side, state: HandshakeState::AwaitFirst } }
    pub fn state(&self) -> HandshakeState { self.state }
    pub fn accept(&mut self, frame: &Frame) -> Result<(), WireError> {
        match self.state {
            HandshakeState::Failed | HandshakeState::Rejected => Err(WireError::Closed),
            HandshakeState::NeedsDecision => {
                self.state = HandshakeState::Failed;
                Err(WireError::HandshakeNotConfirmed)
            }
            HandshakeState::AwaitFirst => match (self.side, frame.tag()) {
                (IncomingSide::Server, FrameTag::Hello) | (IncomingSide::Client, FrameTag::Welcome) => {
                    self.state = HandshakeState::NeedsDecision;
                    Ok(())
                }
                (IncomingSide::Client, FrameTag::HandshakeRejected) => {
                    self.state = HandshakeState::Rejected;
                    Ok(())
                }
                _ => { self.state = HandshakeState::Failed; Err(WireError::UnexpectedTag) }
            },
            HandshakeState::Established => {
                let allowed = matches!((self.side, frame.tag()),
                    (IncomingSide::Server, FrameTag::RequestEnvelope) |
                    (IncomingSide::Client, FrameTag::ResponseEnvelope | FrameTag::SnapshotEnvelope | FrameTag::ResyncRequired));
                if allowed { Ok(()) } else { self.state = HandshakeState::Failed; Err(WireError::UnexpectedTag) }
            }
        }
    }
    pub fn confirm_handshake(&mut self) -> Result<(), WireError> {
        if self.state != HandshakeState::NeedsDecision { return Err(WireError::UnexpectedTag); }
        self.state = HandshakeState::Established;
        Ok(())
    }
    pub fn reject_handshake(&mut self) -> Result<(), WireError> {
        if self.state != HandshakeState::NeedsDecision { return Err(WireError::UnexpectedTag); }
        self.state = HandshakeState::Rejected;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hello() -> Frame {
        Frame::hello(HelloFields { protocol_major: 2, min_minor: 0, max_minor: 1, requested_capabilities: 7 }).unwrap()
    }
    fn welcome() -> Frame {
        Frame::welcome(WelcomeFields { protocol_major: 2, protocol_minor: 0, granted_capabilities: 3, instance: 0x1234 }).unwrap()
    }
    fn text(tag: FrameTag, payload: &str) -> Frame { Frame::new(tag, payload.as_bytes()).unwrap() }
    fn fixtures() -> Vec<Frame> {
        vec![
            hello(), welcome(), Frame::rejected(RejectionCode::Denied).unwrap(),
            text(FrameTag::RequestEnvelope, "{}"), text(FrameTag::ResponseEnvelope, "{\"ok\":true}"),
            text(FrameTag::SnapshotEnvelope, "{\"state\":\"synthetic\"}"),
            Frame::resync(ResyncFields { instance: 99, revision: 42 }).unwrap(),
        ]
    }
    fn encode(frames: &[Frame]) -> Vec<u8> {
        frames.iter().flat_map(|f| f.encode().unwrap()).collect()
    }
    fn header(length: u32, version: u8, tag: u8, reserved: [u8; 2]) -> Vec<u8> {
        let mut out = length.to_le_bytes().to_vec();
        out.extend_from_slice(&[version, tag, reserved[0], reserved[1]]);
        out
    }

    #[test]
    fn exact_roundtrip_and_fixed_records() {
        for f in fixtures() {
            let bytes = f.encode().unwrap();
            assert_eq!(f.encoded_len(), bytes.len());
            assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize, bytes.len() - 4);
            assert_eq!(decode_exact(&bytes), Ok(f));
        }
        assert_eq!(hello().hello_fields().unwrap().max_minor, 1);
        assert!(hello().text().is_none());
        assert_eq!(welcome().welcome_fields().unwrap().instance, 0x1234);
        assert_eq!(Frame::rejected(RejectionCode::Busy).unwrap().rejection_code(), Some(RejectionCode::Busy));
        let resync = ResyncFields { instance: 7, revision: u64::MAX };
        assert_eq!(Frame::resync(resync).unwrap().resync_fields(), Some(resync));
        assert_eq!(text(FrameTag::SnapshotEnvelope, "пример").text(), Some("пример"));
    }

    #[test]
    fn every_split_of_every_frame() {
        for f in fixtures() {
            let bytes = f.encode().unwrap();
            for split in 0..=bytes.len() {
                let mut d = StreamDecoder::new();
                assert_eq!(d.push(&bytes[..split]), Ok(split));
                if split < bytes.len() { assert_eq!(d.ready_frames(), 0); }
                assert_eq!(d.push(&bytes[split..]), Ok(bytes.len() - split));
                assert_eq!(d.pending_bytes(), bytes.len());
                assert_eq!(d.finish(), Ok(()));
                assert_eq!(d.pop(), Some(f.clone()));
                assert_eq!(d.pending_bytes(), 0);
                assert!(d.pop().is_none());
                assert_eq!(d.push(&[]), Err(WireError::Closed));
            }
        }
    }

    #[test]
    fn deterministic_one_byte_chunks_and_multi_frame_order() {
        let expected = fixtures();
        let body = encode(&expected);
        let mut d = StreamDecoder::new();
        for b in body.iter().copied() {
            assert_eq!(d.push(&[b]), Ok(1));
            assert!(d.pending_bytes() <= MAX_PENDING_BYTES);
        }
        assert_eq!(d.finish(), Ok(()));
        assert_eq!((0..expected.len()).map(|_| d.pop().unwrap()).collect::<Vec<_>>(), expected);
        assert_eq!(d.pending_bytes(), 0);
        assert_eq!(d.ready_frames(), 0);
    }

    #[test]
    fn trailing_and_truncated_exact_frames() {
        let b = hello().encode().unwrap();
        for n in 0..b.len() { assert_eq!(decode_exact(&b[..n]), Err(WireError::Truncated)); }
        let mut trailing = b.clone(); trailing.push(0);
        assert_eq!(decode_exact(&trailing), Err(WireError::TrailingData));
        trailing = b.clone(); trailing.extend_from_slice(&welcome().encode().unwrap());
        assert_eq!(decode_exact(&trailing), Err(WireError::TrailingData));
        let mut d = StreamDecoder::new();
        assert_eq!(d.push(&trailing), Ok(trailing.len()));
        assert_eq!(d.finish(), Ok(())); // streaming allows concatenation
        assert_eq!(d.pop(), Some(hello()));
        assert_eq!(d.pop(), Some(welcome()));
    }

    #[test]
    fn invalid_lengths_versions_tags_and_reserved_bits_fail_early() {
        let cases = [
            (0u32.to_le_bytes().to_vec(), WireError::LengthTooSmall),
            (3u32.to_le_bytes().to_vec(), WireError::LengthTooSmall),
            (u32::MAX.to_le_bytes().to_vec(), WireError::FrameTooLarge),
            (((MAX_BODY_BYTES + 1) as u32).to_le_bytes().to_vec(), WireError::FrameTooLarge),
            (header(12, 2, 1, [0, 0]), WireError::UnsupportedWireVersion),
            (header(12, WIRE_VERSION, 255, [0, 0]), WireError::UnknownTag),
            (header(12, WIRE_VERSION, 1, [0, 1]), WireError::ReservedBits),
            (header(HEADER_BYTES as u32, WIRE_VERSION, 4, [0, 0]), WireError::InvalidPayloadLength),
            (header((HEADER_BYTES + MAX_REQUEST_BYTES + 1) as u32, WIRE_VERSION, 4, [0, 0]), WireError::InvalidPayloadLength),
            (header(13, WIRE_VERSION, 1, [0, 0]), WireError::InvalidPayloadLength),
        ];
        for (bytes, expected) in cases {
            let mut d = StreamDecoder::new();
            assert_eq!(d.push(&bytes), Err(expected));
            assert!(d.is_failed());
            assert_eq!(d.pending_bytes(), 0);
            assert_eq!(d.ready_frames(), 0);
            assert_eq!(d.assembly.payload.capacity(), 0);
            assert_eq!(d.push(&hello().encode().unwrap()), Err(WireError::Poisoned));
        }
    }

    #[test]
    fn payload_validation_is_structural_not_authorization() {
        let mut h = hello().hello_fields().unwrap();
        h.protocol_major = 99; // actual negotiation rejects unsupported major
        assert!(Frame::hello(h).is_ok());
        h.protocol_major = 0;
        assert_eq!(Frame::hello(h), Err(WireError::InvalidPayload));
        h.protocol_major = 2; h.min_minor = 9;
        assert_eq!(Frame::hello(h), Err(WireError::InvalidPayload));
        let mut w = welcome().welcome_fields().unwrap();
        w.instance = 0; assert_eq!(Frame::welcome(w), Err(WireError::InvalidPayload));
        w.instance = 1; w.granted_capabilities = 0;
        assert_eq!(Frame::welcome(w), Err(WireError::InvalidPayload));
        assert_eq!(Frame::new(FrameTag::HandshakeRejected, &[99, 0]), Err(WireError::InvalidPayload));
        assert_eq!(Frame::resync(ResyncFields { instance: 0, revision: 1 }), Err(WireError::InvalidPayload));
        assert_eq!(Frame::resync(ResyncFields { instance: 1, revision: 0 }), Err(WireError::InvalidPayload));
        assert_eq!(Frame::new(FrameTag::RequestEnvelope, &[]), Err(WireError::InvalidPayloadLength));
        assert_eq!(Frame::new(FrameTag::RequestEnvelope, &[0xff]), Err(WireError::InvalidUtf8));
        assert_eq!(Frame::new(FrameTag::RequestEnvelope, &vec![b'a'; MAX_REQUEST_BYTES + 1]), Err(WireError::InvalidPayloadLength));
        // UTF-8 framing isn't JSON validation. The future typed parser
        // rejects invalid JSON, unknown fields, commands, etc.
        assert!(Frame::new(FrameTag::RequestEnvelope, b"not-json").is_ok());
    }

    #[test]
    fn malformed_suffix_poisons_and_discards_queued_frames() {
        let mut b = hello().encode().unwrap();
        b.extend_from_slice(&header(5, WIRE_VERSION, 4, [0, 0]));
        b.push(0xff);
        let mut d = StreamDecoder::new();
        assert_eq!(d.push(&b), Err(WireError::InvalidUtf8));
        assert_eq!(d.pending_bytes(), 0);
        assert!(d.pop().is_none());
        assert_eq!(d.finish(), Err(WireError::Poisoned));
    }

    #[test]
    fn partial_eof_is_error_even_with_ready_frame() {
        let b = hello().encode().unwrap();
        for n in 1..b.len() {
            let mut d = StreamDecoder::new();
            assert_eq!(d.push(&b), Ok(b.len()));
            assert_eq!(d.push(&b[..n]), Ok(n));
            assert_eq!(d.finish(), Err(WireError::Truncated));
            assert!(d.is_failed());
            assert!(d.pop().is_none());
            assert_eq!(d.pending_bytes(), 0);
        }
        let mut d = StreamDecoder::new();
        assert_eq!(d.finish(), Ok(()));
        assert_eq!(d.finish(), Ok(()));
    }

    #[test]
    fn queue_frame_and_byte_backpressure_no_unconsumed_copy() {
        let f = text(FrameTag::RequestEnvelope, "x");
        let body = encode(&vec![f.clone(); MAX_READY_FRAMES * 3 + 1]);
        let mut d = StreamDecoder::new();
        let consumed = d.push(&body).unwrap();
        assert_eq!(consumed, f.encoded_len() * MAX_READY_FRAMES);
        assert_eq!(d.ready_frames(), MAX_READY_FRAMES);
        assert_eq!(d.push(&body[consumed..]), Ok(0));
        let mut at = consumed;
        let mut got = 0;
        loop {
            while let Some(frame) = d.pop() { assert_eq!(frame, f); got += 1; }
            if at == body.len() { break; }
            let n = d.push(&body[at..]).unwrap();
            assert!(n > 0);
            at += n;
        }
        assert_eq!(got, MAX_READY_FRAMES * 3 + 1);
        assert_eq!(d.finish(), Ok(()));
        assert_eq!(d.pending_bytes(), 0);

        let big = Frame::new(FrameTag::SnapshotEnvelope, &vec![b'x'; MAX_SNAPSHOT_BYTES]).unwrap();
        let body = encode(&[big.clone(), big.clone(), big.clone()]);
        let mut d = StreamDecoder::new();
        let consumed = d.push(&body).unwrap();
        assert_eq!(consumed, MAX_PENDING_BYTES);
        assert_eq!(d.pending_bytes(), MAX_PENDING_BYTES);
        assert_eq!(d.ready_frames(), 2);
        assert_eq!(d.push(&body[consumed..]), Ok(0));
        assert_eq!(d.pop(), Some(big.clone()));
        assert_eq!(d.push(&body[consumed..]), Ok(big.encoded_len()));
        assert_eq!(d.pending_bytes(), MAX_PENDING_BYTES);
        assert_eq!(d.finish(), Ok(()));
        assert_eq!(d.pop(), Some(big.clone()));
        assert_eq!(d.pop(), Some(big));
        assert_eq!(d.pending_bytes(), 0);
    }

    #[test]
    fn deterministic_random_chunks_of_valid_large_stream() {
        let expected: Vec<_> = (0..256).map(|i| {
            let sz = 1 + (i * 131 % MAX_REQUEST_BYTES);
            Frame::new(FrameTag::RequestEnvelope, &vec![b'q'; sz]).unwrap()
        }).collect();
        let body = encode(&expected);
        let mut d = StreamDecoder::new();
        let mut rng = 19u32;
        let mut at = 0;
        let mut observed = vec![];
        while at < body.len() {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let end = body.len().min(at + 1 + (rng as usize % 9000));
            let n = d.push(&body[at..end]).unwrap();
            at += n;
            assert!(d.pending_bytes() <= MAX_PENDING_BYTES && d.ready_frames() <= MAX_READY_FRAMES);
            if n == 0 || rng & 7 == 0 {
                while let Some(f) = d.pop() { observed.push(f); }
            }
        }
        assert_eq!(d.finish(), Ok(()));
        while let Some(f) = d.pop() { observed.push(f); }
        assert_eq!(observed, expected);
        assert_eq!(d.pending_bytes(), 0);
    }

    #[test]
    fn deterministic_adversarial_chunks_never_exceed_caps() {
        let mut rng = 53u32;
        let mut random = || { rng = rng.wrapping_mul(1664525).wrapping_add(1013904223); (rng >> 24) as u8 };
        for trial in 0..1024 {
            let mut bytes = if trial % 3 == 0 { hello().encode().unwrap() } else { vec![] };
            let n = 1 + trial % 513;
            bytes.extend((0..n).map(|_| random()));
            let mut d = StreamDecoder::new();
            let mut offset = 0;
            while offset < bytes.len() {
                let end = bytes.len().min(offset + 1 + (random() as usize % 31));
                match d.push(&bytes[offset..end]) {
                    Ok(consumed) => {
                        offset += consumed;
                        if consumed == 0 { while d.pop().is_some() {} }
                    }
                    Err(_) => {
                        assert!(d.is_failed());
                        assert_eq!(d.pending_bytes(), 0);
                        assert_eq!(d.ready_frames(), 0);
                        break;
                    }
                }
                assert!(d.pending_bytes() <= MAX_PENDING_BYTES);
                assert!(d.ready_frames() <= MAX_READY_FRAMES);
            }
            if !d.is_failed() { let _ = d.finish(); }
        }
    }

    #[test]
    fn handshake_order_direction_and_explicit_confirmation() {
        let request = text(FrameTag::RequestEnvelope, "{}");
        let response = text(FrameTag::ResponseEnvelope, "{}");
        let snapshot = text(FrameTag::SnapshotEnvelope, "{}");
        let mut server = IncomingGate::new(IncomingSide::Server);
        assert_eq!(server.confirm_handshake(), Err(WireError::UnexpectedTag));
        assert_eq!(server.accept(&hello()), Ok(()));
        assert_eq!(server.state(), HandshakeState::NeedsDecision);
        assert_eq!(server.accept(&request), Err(WireError::HandshakeNotConfirmed));
        assert_eq!(server.state(), HandshakeState::Failed);
        assert_eq!(server.accept(&hello()), Err(WireError::Closed));

        server = IncomingGate::new(IncomingSide::Server);
        assert_eq!(server.accept(&hello()), Ok(()));
        assert_eq!(server.confirm_handshake(), Ok(()));
        assert_eq!(server.accept(&request), Ok(()));
        assert_eq!(server.accept(&response), Err(WireError::UnexpectedTag));

        let mut client = IncomingGate::new(IncomingSide::Client);
        assert_eq!(client.accept(&welcome()), Ok(()));
        assert_eq!(client.confirm_handshake(), Ok(()));
        assert_eq!(client.accept(&response), Ok(()));
        assert_eq!(client.accept(&snapshot), Ok(()));
        assert_eq!(client.accept(&request), Err(WireError::UnexpectedTag));

        client = IncomingGate::new(IncomingSide::Client);
        assert_eq!(client.accept(&Frame::rejected(RejectionCode::Denied).unwrap()), Ok(()));
        assert_eq!(client.state(), HandshakeState::Rejected);
        assert_eq!(client.accept(&welcome()), Err(WireError::Closed));

        server = IncomingGate::new(IncomingSide::Server);
        assert_eq!(server.accept(&hello()), Ok(()));
        assert_eq!(server.reject_handshake(), Ok(()));
        assert_eq!(server.accept(&request), Err(WireError::Closed));

        client = IncomingGate::new(IncomingSide::Client);
        assert_eq!(client.accept(&hello()), Err(WireError::UnexpectedTag));
    }
}
