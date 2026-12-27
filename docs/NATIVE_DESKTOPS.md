# Native Windows virtual desktops (0.1.5 development)

**Status:** source integration and automatic tests are not a live Windows compatibility claim.
The project contains no replacement Explorer shell. Windows owns the actual desktops, visibility,
order, transitions and applications on each desktop. Hoek stores layout per monitor and native
desktop GUID; it does not hide/minimize applications to imitate a desktop switch.

## Availability and fallback

The public [IVirtualDesktopManager](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-ivirtualdesktopmanager)
interface is authoritative for window membership, current-desktop membership and documented moves.
Enumeration, current desktop GUID, creation and switching are absent from this public interface.
The private COM bridge is therefore isolated behind a runtime client build/revision allowlist and
read-only catalog probe. Unsupported/unknown Windows builds or failed COM probes stop Hoek session
activation before window, bar or wallpaper mutations. Use Win+Tab or Win+Ctrl+Left/Right normally.

The source allowlist is intentionally narrow:

| Windows client build | Permitted revision | Basis |
|---|---:|---|
| 10 22H2, 19045 | nonzero known revision | bridge's exact build_19045 module |
| 11 22H2/23H2, 22621/22631 | >=3155 | bridge's later revision-specific modules |
| 11 24H2, 26100 | >=2605 | upstream bridge documented minimum |
| 11 25H2, 26200 | 7171 only | pinned fork README explicitly tested revision |
| Other, missing revision, Server or unknown | none | fail closed; no speculative vtable calls |

A named ABI family is not a guarantee of every cumulative update. Microsoft may change its private
interface with an update. The bridge internally detects Windows release; Hoek disallows unknown
families and missing build metadata before the first call. The only registry access in this
adapter is read-only HKLM SOFTWARE\Microsoft\Windows NT\CurrentVersion UBR, for OS revision detection;
no arbitrary keys, desktop ID enumeration, system policy edits, elevation or injection.

Indexes remain one-based and reflect the real Windows order. Layout belongs to the stable GUID,
not the index; a user can add/remove/reorder desktops through Task View. A hotkey jump to a
missing slot 1–9 explicitly creates one desktop at a time until the target exists. Unexpected
creation/order/active changes stop further requests; existing desktops are never deleted or
renamed. More than nine existing OS desktops are not deleted or faked. A moved window must
be an explicitly selected currently managed HWND, with the manager's ownership guard checked
again at the mutation boundary. Documented movement is tried first. The pinned bridge may
provide movement of the selected other-process window if the public interface rejects it;
neither path elevates. Destination must then verify through the public membership query.

The pinned bridge's own boolean current-membership function is deliberately unused: its
ABI declaration differs from the public Windows BOOL signature. Hoek uses the generated
Microsoft windows-rs interface instead. No bridge notification thread is started, no
integration-tests/examples are enabled, and normal foreground/cloak/desktop state events
drive the daemon's reads.

## Live acceptance checklist (not yet run)

Use an isolated Windows 10/11 VM of an allowlisted build with Defender enabled. Record precise
build/revision, source commit, and installer hash. Verify that native Task View displays the same
desktop count/order and active desktop as Hoek's panel for every jump and external Task View
switch; open four applications on distinct native desktops. On a two-monitor VM verify that
Windows switches both monitors together and no Hoek minimize/hide command simulates the switch.
Create explicit slot 9 from slot 1; check only the missing 2–9 are created, existing desks/windows
stay unchanged. Move the actual selected managed window to a different existing desktop; an
unmanaged, stale, elevated, ambiguous/pinned or inaccessible window must not move. Remove/reorder
a desktop via native Task View; do not allow stale indices to retarget an action. Deactivate Hoek:
all real desktops remain, windows remain on their chosen desktop, Windows navigation works, and
only provably owned geometry is restored. Repeat with an unsupported build: no native bridge or
synthetic desktop mutation should occur.

## Third-party provenance

Hoek uses the MIT-licensed `winvd` source package from
[Lej77/VirtualDesktopAccessor](https://github.com/Lej77/VirtualDesktopAccessor/tree/858c878060bce939c0fb012404407ddfa1593eb7),
tag v0.0.48-extra.2, exact Git revision `858c878060bce939c0fb012404407ddfa1593eb7`,
feature `multiple-windows-versions` only. Relevant upstream source:
`src/interfaces_multi.rs`, `src/interfaces_multi/build_dyn.rs` and the per-build modules;
`src/desktop.rs` and `src/comobjects.rs` expose the typed wrapper. The crate dependency, rather
than custom vtable declarations in Hoek, provides those internals. Upstream license follows;
include this notice in any distribution using that dependency.

```
Copyright (c) 2015-2023 Jari Otto Oskari Pennanen

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.  IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```
