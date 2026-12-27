# Read-only local IPC first slice (future 2.x; source/test gate)

This prototype is **not wired to the current WM, hub, panel or launcher**.
There is no public endpoint discovery, background listener, remote/network
access, external plugin control, native action dispatch, hook or privilege
elevation. The future UI must say unavailable until this exact transport
and actual geometry adapter pass interactive disposable Windows tests.

## Parts

* `hoek-core/protocol_model.rs`: role-derived capabilities, immutable
  redacted status snapshot and revision/context model.
* `hoek-core/wire_frame.rs`: bounded wire-v1 framing (length prefix,
  wire version/tag/reserved header), strict handshake records and
  bounded UTF-8 envelope, direction/order gate. No JSON or action parser.
* `hoek-core/overview_model.rs`: bounded opaque desktop/monitor/owned tile
  geometry and pure aspect-fit/paged overview; no content or screenshots.
* `hoek-core/read_only_ipc.rs`: closed canonical request parser, exact
  CAP_STATUS negotiation only, coherent status+optional geometry view,
  bounded deterministic response serialization. No execution.
* `hoek-wm/ipc_readonly.rs`: Windows one-shot local transport, test-only
  registration until real interactive validation. Existing windows-sys
  0.59; feature additions for System_Pipes, System_IO,
  Security_Authorization and System_StationsAndDesktops.

No request can send a path, arbitrary executable, native handle, PID,
key event, command string or data-source URL.

## Pure request/response contract

After verified peer identity and normal local session, binary wire Hello
requests exactly `protocol_model::CAP_STATUS` and compatible protocol
2.x minor. The dispatcher grants Reader CAP_STATUS only; no subscriptions
or control actions in this one-shot slice. One request frame:

```json
{"id":1,"operation":"status"}
```

or bounded page (first zero-based, count 1..16):

```json
{"id":2,"operation":"overview","first":0,"count":8}
```

These are exact canonical UTF-8 subsets, no alternate spacing, extra,
reordered or duplicate fields, negative/leading-zero/overflow IDs, or
other operations. The frame payload parser is not a general JSON parser.
The response is a bounded SnapshotEnvelope, or explicit small
ResponseEnvelope `unavailable`, `bad-range`, or `too-large`, never a
partial/truncated geometry snapshot. Revision is a numeric string so
it can be losslessly represented; opaque IDs are 32 lowercase hex
characters and request IDs are nonzero u64. Native client validates
bounded framing, direction, protocol negotiation, instance and request
correlation only: a full typed JSON response decoder is still required
before rendering external data.

Status view contains actual native desktop order/current ID, per-monitor
owned tile counts/focus, phase/availability/health flags, and whether
overview geometry is available. No raw HWND, PID, native GUID, process
image, title, URL, file path, settings/catalog/theme metadata or app
contents. Overview pages repeat exact instance/revision/total/current
ID/focus and monitor geometry, then ordered requested desktop IDs/index
and schematic owned tile rectangles. All geometry is physical pixels,
with signed x/y, width/height; there is no second DPI conversion.

The authoritative native manager must assign opaque IDs stable within
its session; desktop/monitor/window raw identities and journal ownership
cookie remain private. Tile rectangles must be genuinely owned and
verified actual geometry, never planned/offscreen guesses. If any
geometry/ownership/native backend is not known, publish explicit
overview unavailable. Only phase Active and verified native backend
can provide geometry. Status and geometry snapshot must share exact
instance/revision/order/current/focus, monitor identity set and active
managed tile count. No reconstruction from old HWND properties.

To render a complete overview, the future client verifies the full native
catalog and assembles all pages only with the same authenticated
instance/revision and consistent topology/focus/counts, within 256
desktops/16 monitors/128 tiles per desktop/2048 total. Discard mixed
revisions, duplicate IDs, incomplete/malformed pages or unknown frames;
do not synthesize missing desktops. If a valid requested page exceeds
64KiB, ask for a smaller page with explicit bounded retry and same
revision check. No constant polling. One-shot transport has no live
subscription; an event-driven successor must be separately reviewed.

## Windows transport boundary

Trusted host explicitly captures an independently approved peer process
PID (e.g. known launched reviewed child), holding its process handle,
creation time and token identity. The PID does not come from a message,
title, discovery file or module. This is intentionally not an arbitrary
same-user public SDK. Neither process may be elevated, AppContainer,
low/high integrity or session zero. Both must have same user SID, exact
logon SID, interactive session, medium integrity and elevation type,
with live creation-verified peer and current normal Win32 input
desktop. Same user with equal token can still inspect/tamper with
same-user processes; this is not cryptographic isolation or permission
to expose private data.

Name derived from fixed local prefix and actual session/opaque instance:
`\\.\pipe\Hoek.ReadOnly.v2.<session>.<instance>`. No user-provided socket,
server, UNC host, namespace or arbitrary endpoint. First-instance flag
and max 1, noninheritable, byte mode, overlapped I/O,
PIPE_REJECT_REMOTE_CLIENTS. Explicit protected DACL only one allow ACE
for exact logon SID, with individual read data/write data/read
attributes/READ_CONTROL/SYNCHRONIZE (0x00120083). No generic write,
create-instance, SYSTEM/admin/Everyone blanket grants or default/null
ACL. Query actual DACL from the handle, require protected single exact
ACE and SID/mask; any OS normalization/rights failure is a refusal,
not a reason to fall back to broader permissions. Peer PID/session
queried from the connected pipe handle, not handshake; verify held
process independent identity, current token and normal input desktop
before handshake, response and final acknowledgement. No impersonation.

Deadline across connect/read/write/handshake/request: at most 3 seconds
(configured bounded timeout). No unbounded WaitNamedPipe loops or
FlushFileBuffers wait. Overlapped buffer and event remain allocated
until completion proved; on timeout CancelIoEx and bounded grace wait
(250 ms). If OS cancellation cannot be proved retired, retain one small
pending context/event instead of freeing kernel-owned memory, permanently
disable further transport in this process, close the pipe and report
failure. This exceptional bounded retention must be reviewed; normal
tests must show no handle/memory leaks. Local OS identity/ACL calls
are synchronous metadata reads, not a hard real-time scheduler claim.

Client sends a fixed transport receipt after reading complete response
to let server close without unbounded flush. It is not a second request or
native command and never goes through the dispatcher. Server processes
exactly one read-only request; disconnect or malformed frames close.
No commands queued or replayed. A slow or squatted endpoint yields
explicit failure, never an insecure alternate channel.

Primary OS references:
[named-pipe security](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights),
[CreateNamedPipeW](https://learn.microsoft.com/en-us/windows/win32/api/namedpipeapi/nf-namedpipeapi-createnamedpipew),
[GetSecurityInfo](https://learn.microsoft.com/en-us/windows/win32/api/aclapi/nf-aclapi-getsecurityinfo),
[peer PID](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getnamedpipeclientprocessid),
[peer session](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getnamedpipeclientsessionid),
[CancelIoEx](https://learn.microsoft.com/en-us/windows/win32/api/ioapiset/nf-ioapiset-cancelioex),
[GetOverlappedResult](https://learn.microsoft.com/en-us/windows/win32/api/ioapiset/nf-ioapiset-getoverlappedresult).
Bindings checked against Microsoft windows-rs 0.59.0 source.

## Required test gate

Pure tests: exact request parser (malformed, unsupported, duplicate,
oversized and invalid range), negotiated CAP_STATUS only, coherent
snapshot validation, no private settings/titles/identities in response,
real desktop order >9, bounded too-large rather than partial page,
unavailable case. Existing pure frame/protocol/overview tests remain.

Windows compile/link test-only registration, not runtime activation.
Native helper tests validate fixed local name, individual ACE mask,
SID parse bounds and deadline. Interactive VM fixture (synthetic
geometry only) required before any activation of actual transport:

1. Exact reviewed same-session nonadmin peers with known PID+creation
   identity, verified protected ACL and successful one-shot status and
   overview roundtrips on supported Win10/Win11 builds. Check actual
   message sizes, response correlation and complete client receipt.
2. Refuse different live process even same user; stale/exited/recycled
   PID; wrong server; wrong user/logon/session; low/elevated token;
   secure/locked input desktop; remote connection denied. No credentials,
   policy changes, broad ACL, elevation or security-tool bypass to
   make a fixture succeed. Test pipe squatting and failure to create
   first instance with legitimate OS permissions.
3. Inspect real DACL to prove exact ACE mask/no extra, no default/null
   descriptor; malformed/mismatched peer handshake denied, no private
   content exposed. If Windows normalizes rights/descriptor differently,
   keep disabled pending exact review.
4. Partial frame, oversized length, invalid tag, noncanonical request,
   duplicate/unknown capability, slow reader/writer, connect timeout,
   client death, cancel race, stream EOF, missing receipt. Verify
   no indefinite wait, no memory/handle leaks in ordinary paths,
   no COM/UI blockage, no repeated unretired I/O after fail-closed.
5. Native adapter manager snapshot coherence under actual desktop
   switches, reorder, preview geometry changes and focus, old/native
   unsupported builds, mixed DPI/negative monitor origins, hotplug,
   recycled HWND/PID/claim identity. Rendering adapter discards mixed
   revision/page data. No native mutation or actual desktop switch comes
   from this read-only path.
6. Verify existing native taskbar/wallpaper/window rollback and normal
   Deactivate unaffected. Exact reviewed binary provenance/Defender
   check, no execution of quarantined assets. Keep source-only until
   independent validation complete.

No live native IPC tests or user-desktop access have occurred within
this first slice.

## Future 0.5.0 pure overview client assembly checkpoint

`crates/hoek-core/src/overview_client.rs` adds a narrow canonical
response parser and complete-snapshot assembler for the status/overview
JSON above. It is not a native connection or runtime renderer.
Only the trusted authenticated transport adapter may supply received
frames; pure validation does not authenticate a peer.

Start with ExpectedStatus (fresh caller-owned nonzero generation,
expected instance, actual status request ID, optional minimum known
revision for the same instance). OverviewAssembly::begin accepts only
an available active verified catalog. Reserve one page at a time using
strictly increasing nonzero request IDs and max 16 actual desktops.
The non-Clone token contains the local generation, instance, revision,
request ID and exact range, and cannot be supplied by wire. A stale
token from an older assembly is rejected without consuming a newer
pending request. A matched token with malformed/mixed response
poisons and clears the assembly. A genuine same-revision too-large
response permits a strictly smaller retry with a new request ID,
otherwise fail closed.

The decoder accepts only the existing exact field order/types,
bounded arrays, canonical lowercase nonzero opaque IDs and
numeric values, no extra/duplicated fields or trailing bytes. It
compares every page's exact instance/revision/range/master desktop
order/count/current/focus, monitor identity set and full physical
topology. It checks signed rectangle bounds and monitor membership,
duplicates across all pages, active managed tile counts and total
geometry budget. `finish(self)` returns only a full
`overview_model::Snapshot` which has passed its own validation; no
partial geometry leaves the assembler, and missing pages fail.

Tests exercise the actual pure server dispatcher serializer with
256 native desktop IDs (16 per page), worst permitted 2048 abstract
tiles with bounded retries, duplicate/missing/wrong-order pages,
mixed revisions/instance/topology, invalid signed bounds/focus,
stale local tokens and malformed canonical responses. This establishes
pure model/decoder behavior only. The launcher private VerifiedGeometry
seam must remain unavailable until exact authenticated transport,
native geometry source and real interactive VM checks succeed. No mock
or raw arbitrary frame can mint a production geometry authority.
