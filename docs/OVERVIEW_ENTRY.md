# Future 2.x overview hub entry

This is source-only wiring, not a feature claim for the current release.
The **Overview…** button is explicit and currently reports unavailable,
even if the verified controller reports a native desktop index and count.
Those scalar values are labeled only as status; they never produce mock
cards. No process enumeration, screenshots, window titles, HWND/PID export,
capture, background geometry collection or desktop activation.

## Dormant same-process wiring

The future workspace adds `hoek-panel`'s library target (pure overview_view,
Windows overview_window and D2D renderer), linked into `hoek-launcher`
only on Windows. The separate panel binary remains unchanged. `hoek-core`
exports the pure overview model; no dependency starts a process or window.
`OverviewController` owns the optional native host on the hub UI thread and
converts Windows-sys MSG to winapi MSG field by field, not by transmute.
It is dormant on all actual launch paths: the private VerifiedGeometry
source has no public constructor and returns ManagerAdapterNotIntegrated.
The explicit click therefore reports actual unavailable state. Host dispatch,
update and close signatures are checked through normal source wiring;
bridge unit tests do not create a window, fake geometry or transport.

## Integration boundary
Once the read-only local transport and native adapter pass their own identity,
ACL and Windows VM gates:

1. On the explicit hub click, start a bounded read-only worker (not a blocking
   IPC read on the STA hub UI thread). Tie its result to a unique current
   explicit request token, exact installation/controller/logon and still-valid
   owner HWND/thread. Discard completion on owner close, later request,
   authority change or lost foreground. Query the same authenticated
   controller/user/logon/session with the versioned status/overview protocol.
   Bounded geometry pages must share the exact server instance, snapshot
   revision and monitor topology; assemble the full native desktop order
   within the model's limits (256 desktops, 16 monitors, 2048 tiles).
   Discard mixed revisions, missing pages, inconsistent/invalid IDs, missing
   active desktop or lost authority. Never derive geometry from the legacy
   HWND scalar properties.
2. Validate the complete core geometry-only Snapshot. Open the panel
   owner's read-only modeless native renderer on the hub's own UI thread:
   `OverviewHost::open_from_hub(owner_hwnd, verified_snapshot)`.
   It is a normal owned window; no --overview CLI, system hook or overlay.
   If verification or renderer initialization fails, show explicit unavailable;
   never fake success.
3. Keep the host owned by the hub while open. In its message loop first call
   `OverviewHost::handle_message(&MSG)`; handle consumed events there.
   Remaining hub keyboard shortcuts apply only to the hub and its own child
   controls. Session loss/unverified status, explicit activate/deactivate/recover
   or host failure closes the existing host; never repopulate it from scalar
   status. Use the exact Win32 ABI handle/message adapter at the library
   boundary; no guessing a foreign HWND or thread.
4. Only update the open host with authenticated, validated immutable
   snapshots. On unavailable/rejected/stale state invoke `mark_stale`
   or close; stop geometry requests when closed. A new server instance
   requires new verified authority, not a recycled HWND/revision.
   No continuous desktop reads while the overview is closed.
5. The native renderer is read-only. Focus/selection highlights are
   presentation; no desktop switch or window action until a separate,
   authorized typed command/authority path is integrated and tested.

Until these conditions are met, the user's actual system overview remains
Windows Win+Tab. Check actual Win10/11 foreground ownership, high contrast,
mixed DPI/monitor topology, keyboard interaction, renderer recovery and no
background requests before claiming live overview support.

## Remaining contracts (not present in this checkpoint)

- Manager-side immutable owned-tile geometry export with complete native
  desktop/monitor catalog, opaque IDs and monotonic instance/revision. No
  HWND/PID/titles/content. It must not mutate windows to collect a snapshot.
- Authenticated read-only local transport and a client completion/cancellation
  envelope that guarantees coherent bounded pages and verified source identity.
  Current scalar controller HWND properties are not this transport.
- Native renderer compilation and real VM accessibility, focus and recovery
  gates. The view publishes accessibility descriptors; an attached UIA/MSAA
  provider is not claimed by the current read-only D2D host.
