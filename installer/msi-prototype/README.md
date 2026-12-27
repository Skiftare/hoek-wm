# MSI source inventory prototype (future 0.3.x)

**Not an installer, not a build input, not a release manifest.** Nothing in this
directory may be wired into distribution, the updater, WinGet, or a runnable
MSI package yet. All install, upgrade, repair, uninstall and migration flags in
the model are deliberately false. This prototype does not implement a
maintenance guard, genuine payload verification, MSI rollback or code signing.
Read [the packaging v2 design](../../docs/PACKAGING_V2.md) before extending it.

## Purpose

`inventory.py` is a small, pure Python 3 standard-library authoring model. It
accepts explicit synthetic file name/size/SHA-256 metadata, rejects unknown,
missing, duplicate, ambiguous or traversal-like paths and invalid numeric sizes
or digests, and emits deterministic JSON design metadata. It reads no actual
payload, file paths, registry, profile data or real keys; does not execute
anything, write files, create shortcuts, launch WiX or modify the desktop.
Its component keys are symbolic; no MSI product/family/package/component GUIDs,
publisher identity or certificate is allocated.

The allowlist matches the non-trust package payload names in the reviewed
0.1.6 packaging source (commit
`88207976c3d824e14212ed95c99b420c3f44bb6f`):
five executables, three bundled wallpapers, seven documentation files including
`ARCHITECTURE.md`, `README.md`, and the example settings TOML. It is not a
claim that any corresponding binary has been verified. Reconcile this list
with the actual future supported release; no recursive wildcard harvesting.
The old optional public-key example is excluded until a separate reviewed
v2 trust provisioning design exists. Real `config.toml`, `update.conf`,
recovery journals and keys never become package components.

Planned per-user root: `LocalAppDataFolder/Programs/Hoek`. The user profile
`LocalAppDataFolder/Hoek` remains entirely user-managed. Only one ordinary hub
shortcut `ProgramMenuFolder/Hoek/Hoek.lnk`, targeting
`hoek-launcher.exe --hub`. Optional startup is a separate explicitly requested
shortcut; default off, never automatically activates the session. A future
implementation must preserve the prior verified startup state through both
upgrade and rollback; this model cannot inspect it. Custom install paths are
not supported by this prototype. Preserve and validate any existing install
location before actual servicing, rather than silently relocating it.

## Test

```sh
cd installer/msi-prototype
python3 -m unittest -v test_inventory.py
```

The eight pure tests passed with Python 3.12.16 on Linux. Tests use synthetic byte
metadata derived from the path labels, never actual PE or installer bytes.
No installed Windows behavior, antivirus result, MSI or toolchain is implied.

## Toolchain provenance and required gate

There are **no external dependencies** and no WiX version or component GUID
allocation in this prototype. The future WiX/SDK/extensions and runner versions
must be pinned and independently reviewed against the official tool source and
license/maintenance-fee terms before download/build; do not assume past terms
still apply. Official sources:

- [WiX source project](https://github.com/wixtoolset/wix) and [documentation](https://docs.firegiant.com/wix/)
- [WiX package scope](https://docs.firegiant.com/wix/schema/wxs/packagescopetype/)
- [WiX maintenance fee terms](https://docs.firegiant.com/wix/osmf/)
- [Microsoft MSI ProductVersion](https://learn.microsoft.com/en-us/windows/win32/msi/productversion)
- [Microsoft MSI removal/rollback transaction behavior](https://learn.microsoft.com/en-us/windows/win32/msi/removeexistingproducts-action)

The numeric version validator intentionally limits the three canonical fields
to 255, 255 and 65535; rejects prerelease/fourth fields and noncanonical input.
No new MSI source or generated package is runnable or published here. The next
implementation must independently enforce the prepared per-user maintenance
lease across runtime routes, MSI execute sequences, nested uninstall, repair
and silent servicing; validate prior NSIS/installed identities; test actual
rollback and no-reboot handling on disposable Win10/11 VMs; validate payload and
installer tables, provenance, independent exact artifact AV review, and signed
update trust. Do not remove the existing security gate, relax Defender,
execute quarantined artifacts, or treat a different installer format as
clearance. Any purchase, account terms, submission or release requires
appropriate separate approval.
