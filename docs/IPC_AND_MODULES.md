# Hoek IPC and declarative modules (2.x / 3.x proposal)

**Status:** architecture design only. No current-release source or runtime
behavior changes. Keep the existing Hoek recovery, real Windows virtual
desktop backend, shell/taskbar ownership and opt-in keyboard behavior. This
proposal is not a mechanism for bypassing security tools, private desktop
capture, remote control, injection or monitoring user applications.

## 1. Starting point and design boundary

The current native controller uses a window class, scalar HWND properties
such as `Hoek.ActiveWorkspace`, `Hoek.WorkspaceCount`,
`Hoek.FocusedWindow` / `Hoek.FocusedPid`, `Hoek.ManagedCount`,
`Hoek.DesktopBackend`, hotkey-profile and taskbar-mode properties, plus
`Hoek.WorkspaceChanged.v1` / `Hoek.StatusChanged.v1` wake broadcasts. Panel
readiness and bottom position are also represented by properties. Exact
fields may evolve in 0.1.x; this design is based on actual controller code,
not an assertion that all these properties are already a stable public API.

A group of independent properties can be observed mid-update; messages can
be spoofed; scalar handles are not an extensible typed protocol. Version
status and command flow independently from Windows window lifetime signaling.

Keep a **single authoritative WM manager** (UI thread owns native windows,
journal, actual native desktop catalog, layout and focus). No second
manager in panel/launcher. The event-driven pipeline:

```text
existing WinEvents / physical work-area changes / logical hotkeys
                          |
                          v
                  Native Manager (STA)
                ownership + real desktops
                          |
                 immutable safe snapshot
                          v
                    IPC I/O worker
                   /      |       \
                panel   launcher  hub/CLI

             Explicit validated Hoek command
                          ^
                    bounded queue
```

All native mutations remain on the manager thread, through the same
verified methods hotkeys use. Pipe I/O and parser work never block the
GUI message loop or the low-level input hook. The worker must not be a
separate privileged service. IPC is bound to the current user's normal
interactive session; no network listener, remote named-pipe transport,
localhost HTTP, WebSocket, system service, cross-session broker, or
elevation. The WM does not accept a generic command name/path/argument
to invoke an arbitrary program, raw Win32 call, or arbitrary window handle.

Continue actual native virtual desktops. IPC reports their real ordered
identities/count, never synthesizes hidden/minimized "workspaces" in a
failure case. A bounded existing OS desktop-state fallback may remain
necessary on supported Windows builds when the OS itself omits an event;
IPC subscribers do not poll native APIs or the manager.

## 2. Local transport and identity

Use the documented Win32 named-pipe APIs within a small Windows-specific
transport crate. Ordinary full-trust desktop process endpoints, e.g.
`\\.\pipe\Hoek.Controller.v2.<session>.<instance>`; instance suffix can
be an ephemeral random identifier. The suffix distinguishes restarts, not
an authentication credential. Advertise it via minimal local discovery
metadata under the user's Hoek profile (per logon session, atomically
written, bounded, no tokens or titles). An old or forged discovery file
does not authorize an endpoint. No TCP, DNS, HTTP or other-machine paths.

### OS-backed checks

* Explicit pipe security descriptor, never the default/null ACL. Scope to
  the current interactive **logon SID**, validate user SID, session ID and
  expected token integrity/elevation for both endpoints. No Everyone /
  Anonymous / broad Authenticated Users access. Same user in another
  Windows/RDP session is not the same logon. Keep handles noninheritable
  except a future specifically approved, reviewed child channel.
  Create each endpoint in reject-remote-clients mode; reject remote
  endpoint syntax on the client as well.
* Account for pipe access-mask subtlety: generic write contains the
  append/create-instance bit. Clients should request the individual rights
  needed to read/write framed messages and synchronize; don't give
  arbitrary clients permission to create new server instances. A fixed
  instance pool on the same logon token necessarily shares server
  creation rights with that identity, so its ACL is not a boundary
  between same-token processes. Validate the effective ACL and first
  instance behavior on both Win10 and Win11; either use a small bounded
  pool with explicit same-user threat model, or a rendezvous/unique
  first-instance endpoint handoff design if exact instance separation is
  required. Use first-instance creation for a new endpoint; fail if it
  unexpectedly exists. Do not take over a pre-existing endpoint.
* Clients check the **actual server PID** using OS pipe handle information,
  hold a queryable process handle, verify process identity/creation time,
  same approved Hoek installation image path and expected token session
  before reading status or sending commands. Do not trust a PID, version,
  role or path supplied by a peer. If available, verify approved release
  provenance for binaries. Do not assume a pathname or unsigned metadata
  proves code integrity.
* The server validates the client PID/session from the pipe handle,
  not a JSON claim. For built-in command clients, check live process
  identity, same-user token and exact known Hoek install path; stale
  identities, PID reuse, unavailable rights or ambiguous executable
  provenance fail closed. For an authenticated peer token check, if
  needed, use identification-only security QoS and a tightly scoped
  impersonation/read-token guard immediately after an initial bounded
  handshake read. Never perform application operations impersonating a
  client, never request delegation, and never continue the authenticated
  path if impersonation or return to self fails. No token material in
  IPC messages/logs.
* Explicit endpoint policy distinguishes built-in control clients and
  read-only status clients; unauthenticated/unknown applications cannot
  claim a control role through their handshake. Initially, only owned
  reviewed Hoek executables connect at all. A later owner-enabled
  read-only external SDK endpoint exposes a smaller redacted status
  view; never provides arbitrary window information or control.
* Clarify the actual boundary: a process having the exact same user,
  logon token, integrity and equal ability to modify/inspect another
  full-trust desktop process is not isolated merely by a DACL, path
  comparison, PID or nonce. Threat model includes remote, other-user,
  other-session, lower-integrity, stale/malformed clients and accidental
  wrong actions; do not claim cryptographic sandboxing against a malicious
  equal-privilege process. Normal OS security mechanisms stay intact.

Primary references: [named pipe security and access rights](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights),
[CreateNamedPipeW](https://learn.microsoft.com/en-us/windows/win32/api/namedpipeapi/nf-namedpipeapi-createnamedpipew),
[client PID](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getnamedpipeclientprocessid),
[server PID](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getnamedpipeserverprocessid),
[client session ID](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getnamedpipeclientsessionid),
[token information](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ne-winnt-token_information_class),
[pipe client impersonation](https://learn.microsoft.com/en-us/windows/win32/ipc/impersonating-a-named-pipe-client),
[mandatory integrity control](https://learn.microsoft.com/en-us/windows/win32/secauthz/mandatory-integrity-control).

### Bounded worker

Prefer a small event-driven worker using overlapped connect/read/write
and cancellation, rather than a thread per subscription or repeated
ReadFile/WaitNamedPipe timeout polling. Handle the already-connected
ConnectNamedPipe result; correctly await cancelled operations before
freeing OVERLAPPED storage or buffers. Stop signal interrupts I/O,
clients get EOF, worker joins before native teardown. Avoid a blocking
FlushFileBuffers wait for an unresponsive reader. Limit handles,
instances and queue memory.

Initial proposed (not benchmarked) caps:

| Resource | Limit |
|---|---:|
| Concurrent clients | 8 total, reserve capacity for trusted hub/CLI |
| Incoming frame body | 8 KiB |
| Output frame body/snapshot | 64 KiB |
| Outstanding accepted commands | 32 global, at most 2 per client |
| Command rate | 8/s per client, small burst |
| Pending status per subscription | Latest snapshot only (replace/coalesce) |
| Initial handshake/incomplete frame | Bounded deadline e.g. 2 s |
| Stalled write/reader | Close after bounded deadline |
| Monitor records / native desktop count | 16 / 256, strict validated bounds |

These are initial engineering limits. A device outside a limit gets
an explicit unsupported/truncated status with the actual known count
where safe; never fabricate membership or silently truncate desktop
order and then route commands by an incorrect index. Reserve capacity
for an independently authenticated control endpoint if necessary, so a
stalled read-only subscriber cannot block Deactivate. No high-priority
threads, permanent keepalive churn, busy wait or unbounded task spawn.

Reference: [overlapped pipe server](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-server-using-overlapped-i-o),
[overlapped I/O](https://learn.microsoft.com/en-us/windows/win32/sync/synchronization-and-overlapped-input-and-output).

## 3. Wire protocol and data types

Start with little-endian u32 length prefix + one bounded UTF-8 JSON object
in byte-mode pipe. Validate frame length before allocation, then fully
parse with an explicit typed schema; fail on duplicates, malformed UTF-8,
unexpected numeric sizes, excessive nested data, unknown message types,
unsupported protocol and invalid enums. No generic deserialize of
untrusted executable/path/Win32 arguments. Preserve request/response
correlation, use canonical opaque IDs encoded as restricted strings
rather than pointer-sized integers. Validate bounded arrays/strings
even after decoding. Fuzz parser separately from Win32.

The following objects are explanatory examples, not an implemented
protocol or command input. Names and version must be frozen before
a public SDK.

```json
{"type":"hello","protocol":{"major":2,"minor":0},"role":"built_in_panel"}
{"type":"welcome","protocol":{"major":2,"minor":0},"instance":"opaque-id","capabilities":["status","subscribe","select_desktop"],"build":"2.0.0"}
{"type":"request","id":1,"operation":"subscribe","topics":["layout","desktop","health"]}
```

Negotiate protocol major exactly, minor to the lower supported
feature set, and explicit capability list intersected with verified
role authorization. Unknown major fails; new optional fields only where
minor negotiation defined them. An unsupported feature is not silently
simulated/fallback. Include application version/build in diagnostic
metadata separately from protocol version. Client-supplied feature
claims merely request a negotiation; server determines authorization.

Status event contains an immutable snapshot, captured on the manager
thread in one logical revision. For example:

```json
{
  "type":"snapshot",
  "instance":"opaque-id",
  "revision":"42",
  "phase":"active",
  "context":"opaque-current-selection-epoch",
  "desktop":{"backend":"native","availability":"verified",
    "active":"d-a","ordered":[{"id":"d-a","index":1},{"id":"d-b","index":2}]},
  "monitors":[{"id":"m-a","managed_count":2,"focused":"w-a"}],
  "health":{"pending_recovery":false,"taskbar_mode":"autohide",
    "keyboard_profile":"stock","input_available":true}
}
```

Use opaque lifetime-scoped monitor/window identifiers not raw HWNDs,
process IDs, titles, document/URL strings, accessibility trees, keystrokes,
file contents or credentials. Desktop IDs may be mapped internally from
real GUIDs, stable across reorder within the session; display index is
one-based and actual count may exceed nine. Never use public client
IDs as native ownership authority. Use explicit phase/availability enums:
inactive, starting, active, deactivating, recovery_required, unsupported,
unknown/transient. Unknown is not zero-count or "ready". Do not publish
secrets, full config files, window contents, or complete process lists.
Built-in launcher may read its own approved local app catalog, but
that is not a desktop status field.

Event subscription must provide snapshot + subscription registration
atomically at a revision (one manager-thread step), then ordered current
state replacements at later revisions. No gap between initial GetStatus
and Subscribe. Coalesce only state snapshots, not command outcomes.
If queue overflow or disconnect means loss of continuity, send a
resync-required indication or close; client reconnects with bounded
backoff and receives a new snapshot, clears stale state on new instance.
Do not attempt to replay state-changing commands after reconnect.
Subscribers retain last revision and discard earlier snapshots from
same instance. Clients use stale/offline label or safe disabled controls
on disconnect instead of assuming running. New state only when change
occurs; steady idle status uses no periodic IPC heartbeat. Local clock
and battery modules use separate legitimate event/timer sources.

### Restricted command set

Initial command allowlist, implement incrementally through existing
Hoek action APIs, not generic dispatch:

| Operation | Role / conditions |
|---|---|
| GetStatus / Subscribe / Unsubscribe | Verified status readers; redacted topic allowlist |
| FocusDirection / MoveFocused / StackFocused / Unstack / Grow / Shrink | Verified built-in control; active normal input desktop, fresh focus, current ownership, bounded enum/delta |
| SelectDesktop | Verified control; opaque desktop ID from current genuine OS catalog; no creation |
| JumpToSlot | Explicit owner action only; integer 1..9; create missing real desktops if supported |
| SendFocusedToDesktop | Explicit owner action, current owned foreground window + active desktop verified; target currently known actual desktop |
| ToggleFloatFocused | Current owned or eligible foreground only; existing durable release checks |
| OpenHoekLauncher | Verified control, opens only known sibling Hoek launcher |
| ReloadConfig | Explicit verified hub action; actual configured file, validated typed settings; no path payload |
| Deactivate | Explicit verified hub/CLI/quit control, graceful normal recovery; no force terminate |

No arbitrary command/shell/PowerShell execution, exe paths, URLs,
download-and-run or file write APIs, input injection, Win32 message
send, window closing/moving by raw handle, arbitrary desktop create/delete/
rename/reorder/pin/unpin, taskbar/Explorer manipulation outside existing
owned policy, or secret transport. App launching is **not** an exposed
IPC execute operation. The built-in launcher handles explicit GUI
selection of approved installed catalog entries locally.

The UI thread consumes only internally queued validated command enums.
A private wake message has no command payload; spoofing wake cannot
manufacture a queued command. Recheck role/correlation, manager phase,
normal Win32 input desktop (not Explorer virtual desktop), exact fresh
native GUID/foreground/ownership, expected context and maintenance lock
at execution time. For state-dependent commands, caller supplies
`expected_context` (opaque epoch tied to actual active desktop/focus/
selection, not every unrelated counter) and target stable ID if relevant.
Reject stale context rather than act on a newly focused window. Never
queue arbitrary closures from a plugin. Bound commands/time per UI
dispatch to avoid starvation of WTS/secure desktop/deactivation
notifications. Drop queued mutations on stop, maintenance, input
desktop/session loss or uncertain backend. Do not replay them on restart.
Timeout or disconnect after acceptance may mean unknown outcome:
respond with `accepted`, then final `applied` / `rejected` /
`failed` / `pending_recovery` when observable. A successful native
placement submission is not an acknowledgement of visual completion.
Duplicate request ID in one connection rejected or returns recorded
outcome within a bounded dedup window; never auto-retry mutation after
reconnect. Report unknown outcomes to UI and let owner decide.

## 4. Lifetime, compatibility, and ownership

The current window classes, identity checks, controller singleton,
normal Deactivate and explicit Recover remain the recovery authority.
Maintenance lock from packaging v2 must suppress all new activation
routes, including IPC commands. No pipe-only override to uninstall.

Panel readiness before taskbar replacement is a **safety ownership
check**, not just a status bit. Even if IPC later reports Ready, keep
same-install validated process handle, exact HWND and physical work area
verification, same monitor/reservation/visibility proof, and detect
panel death. Pipe loss, server/provider failure or mismatched session
must not conceal the native taskbar or silently simulate readiness.
Preserve existing panel orphan restoration and journal handling.
Disconnection of a read-only widget alone should not deactivate a
healthy WM.

Migration (incremental and testable):

1. Extract pure wire schema + snapshot builder tests and named-pipe
   read-only fixture using synthetic state. No native mutation.
2. Current controller publishes immutable snapshot to the worker in
   addition to legacy HWND status for the transition. Make panel/hub
   prefer verified IPC snapshots but continue exact same-install legacy
   read-only status for explicitly known old builds. Do not fallback
   because authentication failed, current build malformed its response,
   endpoint is spoofed, or unsupported native desktops. Use explicit
   unavailable/old-version state. Private HWND lifetime checks remain
   as needed for native shell safety.
3. Add restricted internal command route one action at a time; retain
   normal native hotkeys and Deactivate/Recover. Validate status/control
   only with reviewed same-install executables. Use existing legacy
   status messages only as notification/wakeup, never command authority
   or pointer source. Avoid adding new global broadcast fields.
4. Hub and panel become IPC-first with version capability gating.
   Mixed-version tests must prove coherent state or explicit refusal,
   not partial activation. Remove raw HWND/PID legacy status and global
   broadcasts only after supported old clients are retired and tested.
   Avoid two daemon instances or divergent state during upgrade.
5. Freeze documented SDK only after protocol, ownership, transport
   fuzz/VM tests and resource measurements. Future incompatible
   protocol major uses explicit discovery/handshake and migration,
   no reinterpretation of older command payloads.

## 5. Declarative modules, not arbitrary executable plugins

User wants customized bottom bar, launcher, themes and low resource
usage. Start with **data-only** manifests evaluated by trusted Hoek
renderers. Curated built-in modules first. Externally authored
declarations are untrusted configuration, not code. Do not create a
browser engine, eval expression language, DLL loading, remote hook,
Lua/JS scripts, driver, native plugin loading or addon process for a
theme/clock. No hidden event recording, network, clipboard, browsing
history, screen capture, keylogging or system-wide accessibility-tree
scraping.

Example draft module manifest, TOML-like design (schema not frozen):

```toml
schema = 1
id = "hoek.workspaces"
kind = "widget"
min_sdk = "1.0"
renderer = "workspace_list"
data_sources = ["desktop_summary"]
placement = "bottom.left"
order = 10
[style]
background = "theme.panel_background"
foreground = "theme.panel_foreground"
corner_radius_dp = 0
min_width_dp = 72
[interaction]
activate = "select_existing_desktop"
```

Manifest values select known enums/renderer/actions only, not string
interpolation into command lines. User configurable order, spacing,
visibility, square geometry by default, typed radius/colors/fonts;
value bounds and deterministic resolution. No module ID can shadow
reserved built-in IDs or expand its own capabilities. Each manifest
has well-defined SDK compatibility, module version and stable reverse-
domain identifier; unknown schema/renderer/capability or duplicate ID
rejects with actionable error. Allow only finite primitive formatting
and conditionals over local known status data; no code execution or
unbounded templates/recursion. Enforce max manifest size (e.g. 32 KiB),
number of modules (32), string sizes, depth, asset count, dimensions,
decoded byte budgets, layout minimum/maximums and safe fallback
on invalid/unavailable features.

### Module classes

* **Status widget:** workspace selector, active-layout count, recovery/
  session indicator, local clock, battery, optional CPU/RAM. Local
  time updates at visible displayed precision (minute by default);
  event-driven native notifications where available; resource metrics
  opt-in bounded sampling only while visible, not one process/thread
  per widget. No default window title or arbitrary process telemetry.
  A widget button can request a small approved Hoek action through
  the trusted panel; read-only external declarations never gain
  control, new requests require owner opt-in and explicit visible access.
* **Launcher module:** declarative grouping, sorting, icons, category
  names, accessibility labels and filters of the owner's approved
  local built-in app catalog. A module identifies existing catalog
  entries, not external paths/args, shell aliases or commands. App
  starts only on actual explicit user selection in the launcher with
  documented local app launching and validation. User-authored custom
  launch shortcuts are a separate hub feature with transparent owner
  configuration, not hidden in theme/widget declarations. No external
  module invokes a launch by sending an IPC message.
* **Theme module:** typed design tokens (colors, spacing, border size,
  font family, opacity, radius), optional restricted inert image
  assets, no HTML/CSS/remote SVG scripts/resource references or
  arbitrary filesystem paths. Resource lookup within canonical
  declared asset directory, reject traversal/reparse/absolute URLs,
  cap decoded image size, using reviewed image decoder. Square corners
  default; settings override, respect reduced motion/high contrast.
  Invalid or removed theme falls back to safe built-in while preserving
  the previous valid owner configuration unless user explicitly changes it.

Settings changes use validated typed data, staging/preview, compare
against current config revision, atomic replace with no silent
overwrites of external edits, and clear restart/reload requirement.
Theme/widget disable does not unmanage desktop or mutate shell state.
No automatic downloading from a manifest or updating third-party
modules without explicit owner approval and verified package.

For initial third-party contributions, allow source review of a
declarative pack only, include content provenance/license, no executable
SDK. A signed module proves source authenticity under its key, not
authorization to execute code or access private data. If a later
version genuinely needs custom algorithms, design a separate explicit
opt-in out-of-process worker and reviewed sandbox (restrict file,
network, token, process creation and capabilities) with strict read-only
data broker; no arbitrary in-process DLLs, COM injection, UI hooks or
shared mutable manager memory. A Job Object resource limit alone is not
a security boundary; do not label an unsandboxed process safe.
AppContainer interoperability with classic desktop named pipes has
version/namespace restrictions; evaluate actual cross-boundary transport
with supported Win10/11 before enabling any sandbox client. No blanket
ACL to grant AppContainer access to the controller. A sandboxed future
extension should consume a separately redacted broker protocol,
not the full control pipe. Fail closed if confinement not proven.

References: [Windows application isolation](https://learn.microsoft.com/en-us/windows/security/book/application-security-application-isolation),
[desktop IPC and app-container limitations](https://learn.microsoft.com/en-us/windows/apps/develop/communication/interprocess-communication).

No external WM/plugin source has been copied. Inspirations are the
project's existing modular panel/launcher, Niri-like user interaction
and general separations described here; third-party code is not required
for the initial protocol/manifest. Any later dependency must be pinned,
reviewed and include its actual applicable license/notice.

## 6. SDK structure and accessibility

Proposed crate topology:
`hoek-protocol` pure schema/validation, no Windows or IPC;
`hoek-ipc-win` reviewed transport and peer identity;
`hoek-modules` pure declarative parsing/resolution;
existing WM, panel, launcher, hub remain owners of native lifecycle.
Avoid adding heavy async/runtime/web dependencies until benchmark
demonstrates need. SDK documentation publishes versioned schema,
capability model, stable error codes, example inert packs and fixture
clients (synthetic data only), compatibility matrix, and upgrade/
deprecation policy. Do not generate a public client that has a generic
native action pipe. External read-only support is a distinct capability.

Render custom GPU/CPU UI from the same semantic view model; accessibility
is not a separate mocked UI. Keyboard Tab/focus routing, arrow navigation,
Enter/Space activation, Escape closes launcher/preview, visible focus
and text labels, high contrast/reduced motion, scaling/mixed DPI,
adequate contrast, predictable item ordering, and no color-only
workspace/health indicator. Keep enabled/focused/toggled/selected
states truthful. Implement UI Automation provider for custom Win32
controls with stable automation IDs, role/name/value and correct
Invoke, Selection/SelectionItem, Toggle, Scroll patterns as applicable.
Raise meaningful change announcements coalesced with snapshot
revisions, not every paint or metric tick. UIA provider accesses only
Hoek's own UI semantic model; it does not inspect unrelated applications.
Do not block the UI/accessibility queries waiting for a pipe round-trip.
Normal Deactivate remains keyboard accessible with a stock fallback.
Test Narrator, keyboard-only flows and Windows accessibility inspection
tools on supported builds, not merely a visual screenshot.

References: [UI Automation providers](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-providersoverview),
[control patterns](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-controlpatternsoverview),
[Inspect](https://learn.microsoft.com/en-us/windows/win32/winauto/inspect-objects).

## 7. Verification / performance gates

No performance claim before measuring on approved disposable Win10/Win11
test snapshots with exact reviewed build. Use `docs/PERFORMANCE.md`
procedure when staged. Compare old property protocol vs IPC baseline
on same host, same display topology, same synthetic app workload;
measure process CPU/working set/private bytes/handles/threads and
p50/p95/p99 end-to-end status/action latency (including DWM/native
desktop transition where applicable). Separate pipe serialization from
native action time. No screen/audio capture, telemetry upload or
benchmark injection into real unrelated apps.

Provisional engineering gates to refine against measured baseline:
* Idle IPC produces no status writes/timer wakes without state change.
  Only bounded visible-widget sampling is allowed where necessary.
* One worker or demonstrably small bounded pool; no threads/processes per
  declarative module, bounded queue memory and handles even with malformed
  or disconnected clients. No measurable unbounded leak over repeated
  connect/disconnect and burst tests.
* Status delivery after manager publishes should stay within one
  60 Hz frame (16.7 ms p95 on target device) under normal panel+hub
  subscriptions, using separate measurement from Win32 operation or
  visible frame settling. Treat target as provisional, not guarantee.
  Never trade ownership/ack correctness for timing.
* No sustained regression beyond an agreed measured resource budget
  (evaluate relative to actual 0.1.x baseline, including panel and hub).
  GPU rendering is measured separately; no claim to reduce native
  Windows total memory without evidence.

Acceptance tests before any native control:
1. Pure codec/parser roundtrip, malformed/oversize frame, truncated/zero
   length, duplicate keys, numeric overflow, unknown operation/fields,
   unsupported major/minor, invalid opaque identifiers, context/revision
   rollover, fuzz tests, queue caps and rate-limit accounting.
2. Local VM multi-client transport: peer PID/session mismatch, stale
   discovery, pre-existing/squatted pipe, same-user other logon, other
   user, remote connection refused with Windows protections intact,
   low-integrity or unauthorized role, token check failure, slow partial
   frame, stalled writer, disconnect while pending I/O, cancellation,
   server restart and instance/revision reset. Verify no leaked handles/
   workers and no privileged escalation.
3. Snapshot coherence/reordering: native desktop GUID reorder, active
   desktop count >9, unknown backend, focus switch during queue delay,
   worker/UI race, event burst coalescing, subscription race, reconnect,
   no duplicate command or stale action, EOF vs explicit unknown outcome.
4. Native ownership: secure input desktop/WTS lock or logoff while commands
   queued, maintenance lease active, stale/reused window handle, external
   native desktop move/reorder, partial off-camera tile, pinned/unknown
   ownership, deactivated or incompatible component. Existing journal and
   taskbar/wallpaper restoration invariants still gate all changes.
   Deactivate/Recover must work even if IPC fails; no hidden or forced
   termination. Mixed old/new clients only documented read-only fallback.
5. Module manifest: oversized/deep/unsupported fields, duplicate names,
   invalid style, traversal/absolute/network asset path, corrupt image,
   decode budget, unknown permission/action, unapproved catalog launch,
   malicious executable pack, revoked module state, fallback without
   profile loss, no code/network execution, reduced motion/high contrast.
6. Accessibility: actual semantic controls, keyboard-only navigation,
   Narrator/Inspect, 100/125/150/200% DPI, panel/launcher on adjacent
   displays and negative origins, degraded backend/offline state.
7. Reviewed packaging and security gate: current Defender protections
   remain enabled; independent source/dependency/artifact/IPC access
   review. No execution of quarantined or unreviewed binaries and no
   workaround via a new transport. All new binaries/dependencies and
   public SDK require explicit approved release process.

## 8. Suggested independent sprint deliverables

* **2.x A:** pure protocol types, fixtures, parser/fuzz tests, recorded
  version contract; no native dependency.
* **2.x B:** bounded read-only named-pipe fixture and actual Win10/Win11
  token/ACL/session/overlapped I/O test harness. Only synthetic snapshots.
* **2.x C:** immutable native snapshot and panel/hub subscriber; legacy
  read-only compatibility and lifecycle benchmark, no new control.
* **2.x D:** typed control route one action at a time, queue/context and
  native ownership verification. Explicit Deactivate remains independent.
* **3.x A:** declarative manifest parser and curated widgets/launcher/theme
  renderer; accessibility and resource gates.
* **3.x B:** freeze SDK, package documentation and owner-authorized
  read-only external client support after transport/provenance tests.
  Evaluate sandbox extensions only if a real use case cannot be expressed
  declaratively and confinement is demonstrated. Do not ship arbitrary code.

Each deliverable is separately reviewable, source scoped, backward
compatible or explicitly gated, and can be rejected without changing
the working current release.
