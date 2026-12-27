# Hoek packaging v2 (0.3.x design, not implemented)

## Decision

Keep the existing NSIS distribution for the current sprint. Prototype a native
Windows Installer package with WiX on a separate development branch only after
the maintenance interlock below is implemented and tested. MSI is attractive
because Windows Installer owns product registration, file replacement, repair,
and rollback for MSI-to-MSI upgrades. It does **not** make a window manager safe,
guarantee restoration, establish reputation, or repair the previous Defender
detection by itself.

Previous Hoek setup versions were quarantined by Defender. This proposal is
not an evasion path: do not repackage flagged bytes hoping for a different
verdict. No exclusions, policy changes, unsigned drivers, forced process
termination, elevation, Explorer injection/kill, or AV disabling. First
investigate the exact affected build and review independent source, dependency,
payload and artifact provenance. Any new distribution must pass the release
gate below. A false-positive submission, certificate purchase, fee agreement,
or WinGet repository submission requires approval.

## Existing compatibility contract

Current NSIS implementation is `installer/hoek.nsi`; packaging and smoke tests
live in `scripts/package.py`, `scripts/package-windows.ps1`,
`scripts/smoke-installer.ps1`. Its default location is
`%LOCALAPPDATA%\Programs\Hoek`, and the first install permits a custom path.
Its per-user, 64-bit HKCU uninstall entry is
`Software\Microsoft\Windows\CurrentVersion\Uninstall\HoekWM`; relevant values
include `DisplayName`, `DisplayVersion`, `InstallLocation`, and the existing quoted
`UninstallString`. Reinstallation uses the existing validated registered path.

Preserve:

* The same canonical install directory on MSI-to-MSI upgrade, not a second copy.
  Never infer the path from an arbitrary public MSI property, environment
  variable or command in a registry value. Resolve the product installation
  context and owned path independently, reject mismatches, and reject
  reparse/redirected, network, non-user-controlled, ambiguous or system roots.
* Exactly one installed Start menu entry,
  `Programs\Hoek\Hoek.lnk`, targeting the installed
  `hoek-launcher.exe --hub`. No additional "update" shortcut, automatic WM
  activation or desktop shortcut.
* Optional, user-chosen Startup\Hoek.lnk targeting `hoek-session.exe`.
  Default off for a new installation; preserve existing enabled/disabled state
  through a successful upgrade and rollback. Remove only the owned link on
  successful uninstall. Revalidate exact shortcut target; never delete an
  unrelated user's similarly named shortcut.
* All user-managed data in `%LOCALAPPDATA%\Hoek`, including `config.toml`,
  `update.conf` and recovery state. They are **not MSI-owned files/components**.
  Install an immutable example TOML under the program directory only; the hub
  may initialize a missing profile after explicit use. Do not repair, replace,
  purge, or downgrade-migrate user settings or signing trust. Ordinary
  uninstall preserves profile data and any unresolved journals.
* All current session safety behavior: exact same-install process ownership,
  normal Deactivate, recovery checks, bounded waits, failure reporting.
  Previous 0.1.0 uses verified WM_CLOSE because no later recovery interface
  exists; 0.1.1/2 use Deactivate; >=0.1.3 supports Deactivate + Recover. Do not
  pretend the older protocol has proven modern journal recovery.

## MSI authoring baseline

Use a pinned, reviewed WiX version plus pinned SDK/extensions and Windows
runner. Select the actual version only after checking tool acquisition terms,
license, cost and support. WiX source is MS-RL; its binary distributions have
separate maintenance-fee/EULA terms that vary with version. Do not
automatically accept those terms or commit any license credentials.
Review and include applicable notices/source for redistributed WiX code or
custom actions; generated packages themselves are ordinarily not subject to
MS-RL solely because WiX built them. See [WiX licensing](https://docs.firegiant.com/wix/),
[MS-RL license](https://github.com/wixtoolset/wix/blob/main/LICENSE.TXT) and
[maintenance fee terms](https://docs.firegiant.com/wix/osmf/).

Author a strictly per-user package (WiX package scope `perUser`), not a
dual-scope package. LocalAppDataFolder/Programs/Hoek, per-user MSI registration,
user Program Menu and Startup folders. No Services, scheduled tasks, HKLM,
global PATH, shell associations or security settings. A custom action must
never run with elevated/system credentials or session 0; if required user
context cannot be proved, fail before modifying the installation. Do not
trust caller-supplied ALLUSERS or change machine policy.

* Use one stable UpgradeCode for the MSI product family; unique ProductCode
  per version, unique PackageCode per distinct MSI. Keep identifiers recorded
  in version-controlled release metadata. Freeze one release per version.
  MSI compares the three numeric ProductVersion fields, with major/minor
  bounded to 255 and build bounded to 65535. Keep Hoek's strict numeric
  version in this range; disallow same-version major upgrade and downgrade.
  Do not update ProductVersion with a prerelease suffix or hidden fourth field.
* Individually author owned files/components and directory entries. Stable
  component GUIDs for the same resources/paths; no overlapping component key
  paths. Per-user profile and nonadvertised shortcut components require
  appropriate HKCU key paths (ICE38/ICE43). Ensure repair never starts Hoek.
  Include only declared payload files and license notices, not tools, build
  cache, user data or update secrets.
* Use major upgrades and choose `RemoveExistingProducts` scheduled
  `afterInstallInitialize`, `IgnoreRemoveFailure=no`, only once the pre-existing
  maintenance lease and *both* new/old execute-sequence validation are
  reliable. This schedule permits rollback of the old MSI's removal when
  installation of its successor fails. Scheduling prior to InstallInitialize
  forfeits that rollback; scheduling later than InstallFinalize is outside
  the transaction. If testing rejects the earlier schedule, late in-transaction
  scheduling is possible only after proving Component Rules and same-directory
  replacement. No unconditional removal of an old registration or recursive
  directory deletion.
* Use normal MSI file/shortcut/registry tables. Avoid custom actions that
  mutate machine state. For essential state-changing custom actions, use
  appropriately scoped deferred actions with paired rollback action and
  mandatory rollback enablement. Don't set NoImpersonate or use broad
  shell-expression evaluation. Validate MSI database (including relevant
  ICEs) and exact effective token/scope during real install tests.
* Package restart handling is deliberately conservative. Investigate
  `MSIRESTARTMANAGERCONTROL=DisableShutdown` to retain detection without
  automatic termination, and disable automatic restart
  (`MSIDISABLERMRESTART` as appropriate). For Hoek-owned files still in use,
  abort, never continue on a scheduled reboot replacement; use `/norestart`
  for updater-initiated transactions. Do not set global Restart Manager
  policies. Explicitly test full/basic/silent paths because suppressing the
  restart UI alone does not ensure the package cannot schedule replacement.

Primary references: [Package scope](https://docs.firegiant.com/wix/schema/wxs/packagescopetype/),
[Installation context](https://learn.microsoft.com/en-us/windows/win32/msi/installation-context),
[ProductVersion](https://learn.microsoft.com/en-us/windows/win32/msi/productversion),
[MajorUpgrade](https://docs.firegiant.com/wix/schema/wxs/majorupgrade/),
[RemoveExistingProducts](https://learn.microsoft.com/en-us/windows/win32/msi/removeexistingproducts-action),
[Component rules](https://learn.microsoft.com/en-us/windows/win32/msi/organizing-applications-into-components),
[ICE reference](https://learn.microsoft.com/en-us/windows/win32/msi/ice-reference),
[Custom action security](https://learn.microsoft.com/en-us/windows/win32/msi/custom-action-security),
[Deferred actions](https://learn.microsoft.com/en-us/windows/win32/msi/deferred-execution-custom-actions),
[Rollback actions](https://learn.microsoft.com/en-us/windows/win32/msi/rollback-custom-actions),
[Restart Manager control](https://learn.microsoft.com/en-us/windows/win32/msi/msirestartmanagercontrol),
[MSIDISABLERMRESTART](https://learn.microsoft.com/en-us/windows/win32/msi/msidisablermrestart).

## Mandatory maintenance interlock (implement before MSI migration)

A successful exit code from a one-off Deactivate command is insufficient:
Startup, manual hub activation, remote-session processes, an in-flight updater,
or a previously owned minimized window can create a race while the installer
is replacing files. MSI rollback covers its own resources, not arbitrary
Hoek window/taskbar/wallpaper effects. Therefore maintenance and runtime must
cooperate.

Proposed protocol, not an existing API:

1. All future runtime start routes (session/controller, panel, launcher hub
   activation, optional Startup entry, CLI) share a per-user installation
   maintenance guard checked **before** hooking input, claiming windows,
   reserving an AppBar or changing shell state. A read-only recovery/status
   route remains usable. Account for multiple interactive sessions of the
   same user: a session-local singleton alone is not sufficient. Use a
   user-scoped durable lock/lease under the profile, atomic acquisition and
   permission checks, plus exact canonical path and process/session identity.
   The guard is for cooperating Hoek instances, not defense against a
   malicious same-user process with equal privileges. No persistent service
   or background watchdog is required.
2. A user-approved hub/updater maintenance action acquires that interlock,
   closes only verified same-install Hoek runtime components normally, waits
   boundedly for genuine exit, and runs verified old-version Deactivate /
   Recover where available. Recover can legitimately leave ambiguous
   minimized, hidden or inactive-desktop windows unresolved. A nonzero
   exit, missing executable, held lock, mismatching installation, inaccessible
   same-user session, unresolved journal or unverified component is a
   blocking failure. Never clear a pending record to make an installer pass.
   Show which recovery remains and let the user act; never switch user
   desktops/activate windows to manufacture a success.
3. Before any MSI file removal/rewrite, an execute-sequence guard independently
   validates actual lease, scope, installed version/path, absence of owned
   running executables and pending recovery state. Check both the new MSI
   servicing operation and the old MSI uninstall entry, including
   `UPGRADINGPRODUCTCODE` nested removal. A public MSI property, UI-only
   check, command-line flag, or previous success response is not a guard.
   All direct `msiexec`, Apps & Features, repair, silent and upgrade entry
   points must obey it. If the required prepared state is missing, fail
   with directions to open Hoek's hub and complete maintenance. No direct
   MSI route may bypass the guard.
4. Sequence design constraint: a deferred action scheduled before
   `RemoveExistingProducts` in the afterInstallInitialize window cannot be
   assumed to have run before the nested old uninstall, because deferred
   actions are script execution. Do not depend on that ordering to establish
   safety. The interlock must already exist before the transaction (explicit
   maintenance action), and the old MSI's execute sequence must independently
   reject unsafe removal. Validate removal conditions after InstallValidate
   where REMOVE=ALL is known, and independently verify in relevant deferred
   paths before actual asset changes. Test the real nested transaction and
   rollback. MSI must not automatically clear an interlock during inner old
   uninstallation; only the outer coordinator after final verified outcome.
5. The coordinator is allowed only as a transparent, bounded, explicit
   operation. It must not be an installed EXE that remains open and blocks
   its own replacement. If needed, use a small reviewed, verified staging
   helper outside the app directory which waits for the updater process to
   exit, validates the maintenance state, invokes MSI at the canonical
   system path, waits for completion and exits. No autostart, service,
   interaction with other applications, hidden background job or arbitrary
   command execution. A remote manifest supplies signed artifact data, never
   an arbitrary command line.
6. On success verify exact installed MSI family/version/path, payload
   hashes and shortcut/autostart state, plus empty pending recovery.
   On failure let MSI rollback complete, verify the old package and file
   hashes and keep the session deactivated. Do not auto-launch.
   Only release the guard after confirmed complete transition or
   confirmed rollback. Cancellation, crash, lost coordinator, or ambiguous
   MSI registration leaves a recoverable, clearly diagnosed maintenance
   marker; explicit repair validates installed state and no active
   transaction/owned processes before clearing it. Never age out solely
   by wall-clock time. No destructive "reset" of the profile.
7. For MSI repair/uninstall via standard ARP UI, require prepared maintenance
   if installed runtime could be active; allow user to cancel and use the
   hub/standalone reviewed recovery before retry. In silent deployment a
   nonzero exit is preferable to breaking the desktop. WinGet must not be
   published until direct maintenance semantics also work in its supported
   install/upgrade/uninstall flows.

This is why a tiny MSI with a simple PreInstall command is not sufficient.
The same-folder upgrade rollback contract is a testable requirement, not
an assumption. See [rollback installation](https://learn.microsoft.com/en-us/windows/win32/msi/rollback-installation)
and [conditioning removal actions](https://learn.microsoft.com/en-us/windows/win32/msi/conditioning-actions-to-run-during-removal).

## Migration from the current NSIS family

NSIS and MSI do not share an upgrade family or transaction. Do not point
an MSI RemoveExistingProducts action at the current HKCU HoekWM registration,
silently uninstall it, or overwrite its folder while it still owns an
uninstaller/shortcuts. The current MSI prototype should reject the present
NSIS registration/path and direct users to a safe migration.

First build and test pure MSI-to-MSI lifecycle on test snapshots. If
migration is approved, design an explicit separate bridge step:

* Detect only the known old per-user registration and exact path. Validate
  old artifacts and the old installer version. Prove safe deactivation
  and recovery using the installed version's available protocol. An
  untrusted, quarantined, incomplete, or unknown old package is not
  executed and cannot be migrated automatically.
* Use explicit consent and the known validated old uninstall mechanism.
  Confirm it succeeded, removal is complete, no old runtime remains,
  and the full profile/recovery data is byte-for-byte unchanged. Never
  run a registry-supplied arbitrary command or delete the entire folder.
* Install MSI only after these checks. Preserve the desired same folder
  for a verified migration if it is still safe to use, plus the user's
  previous autostart choice. Migration between package technologies is
  not transactional: if MSI fails after old uninstall, report that neither
  package may be installed. Preserve user data, leave desktop restored,
  and provide a separately verified repair/reinstall route. Do not claim
  automatic rollback from MSI to NSIS. A previous approved recovery package
  must be available before entering this step; no quarantined build fallback.

## Signed update manifest v2

The existing updater verifies an Ed25519 signature over the exact
schema=1 text (version, asset_url, size, SHA-256), downloads over restricted
HTTPS, checks size/hash, and requires explicit installation consent. The
GitHub feed expects an EXE. Keep that existing parser strict and backward
compatible; do not make a filename change or an unsigned MSI fallback.

For MSI design a schema=2 in a **new explicitly versioned feed asset name**;
exact LF-terminated field order, bounded whole manifest, one signature over
all bytes, no extras/duplicates, strict numeric version.

```text
schema=2
version=<major.minor.build>
format=msi
architecture=x64
scope=user
asset_url=Hoek-Setup.msi
size=<exact bytes>
sha256=<64 lowercase hex chars>
upgrade_code=<stable MSI family GUID>
product_code=<this version MSI ProductCode GUID>
```

This is a nonfunctional example, not a valid or signed release manifest.
Freeze field encoding and tests before release. Specify detached signature
algorithm and encoding, reject unknown algorithms/schema/format/scope/arch,
bad UTF-8, duplicate/missing fields, CRLF/ambiguous encoding, unsupported
version, unsafe/mismatched URL or file name, incorrect size/hash and wrong
MSI product metadata. For private or public HTTPS feed continue the existing
credential/downgrade/redirect restrictions; never include bearer secrets in
manifest, logs or child environment. The trusted Ed25519 public key must
remain provisioned via an independently trusted user-approved path, never
taken from the release being verified. Key rotation must be a separately
authenticated upgrade/trust transition; no trust-on-first-download.

Migration plan for old updater builds: either release an independently
reviewed intermediary EXE that adds explicit support for the v2 feed
without removing v1 checks, or publish a documented manual, authorized
migration path. An old updater should reject unsupported MSI, not
rename an MSI to EXE, introduce unsigned fallback, or reinterpret v1.
Do not replace an already published v1 asset to point at new bytes.
Until there is a compatible updater and a validated migration route,
direct MSI updates are unavailable.

The eventual installer branch of the updater:
* downloads to a private, unique staging directory, bounded size and HTTPS;
* verifies exact signed manifest and SHA-256, staged file identity and
  open-handle recheck against replacement (test sharing with MSI reader);
* independently verifies MSI family GUID, ProductCode, ProductVersion,
  x64/user scope and expected package metadata via read-only MSI APIs;
  compare actual installed MSI version from the package registry, not
  only the executing updater's own version;
* invokes only the canonical Windows system `msiexec.exe` with fixed
  trusted arguments, `/i <verified local MSI> /norestart`, after user
  confirms old/new version and all maintenance preconditions are met;
* never launches a downloaded file through file association, arbitrary
  manifest command, scripts or elevation. Hold staging file protections
  until MSI opens/completes, then safely delete temporary payload. Treat
  reboot-required / unexpectedly restarted / unknown completion as failure
  needing review, not a completed in-app update. Do not automatically
  reactivate Hoek or restart Explorer.

## Release provenance and genuine code signing

* Pin source commit/tag, dependency lock, Rust and WiX/SDK versions,
  installer source, tool artifact hashes and CI action revisions.
  Independently recreate unsigned payload and installer where feasible;
  document MSVC/PDB/package timestamps, package GUID and CAB metadata
  nondeterminism, and compare actual extracted file hashes. Do not claim
  byte-for-byte reproducibility without two matching independent builds.
* Generate deterministic sorted payload hash manifest and SBOM with exact
  source attribution. Review installer tables/custom action payload and
  each EXE/DLL/script. No packed, encrypted or obfuscated helper.
* Authenticode signing is optional only pending actual user approval and
  a legitimate verified publisher identity/certificate. Do not invent
  publisher identity, self-sign and pretend it is trusted, install a root
  certificate on the user's machine, purchase certificates or store private
  keys in source/CI logs. If approved, use protected signing service or
  key store, select exact approved identity, sign binaries before packaging
  and sign completed MSI, with SHA-256 and approved RFC 3161 timestamp.
  Verify signatures and identity against the actual expected publisher.
  Signed bytes differ from unsigned bytes; record final post-signing hashes
  and sign the update manifest over those exact immutable artifacts.
  Do not claim that signing ensures Defender acceptance.
  See [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool)
  and [Authenticode timestamps](https://learn.microsoft.com/en-us/windows/win32/seccrypto/time-stamping-authenticode-signatures).
* Independent static review compares exact released hashes against
  reviewed source/payload. Defender scan on isolated fixture with current
  definitions and protections; retain scan results, OS/definition version,
  hash and test date. An exact-build false-positive report may be prepared,
  but submission/third-party upload only with approval. Do not execute
  quarantined assets, change antivirus or try alternative packaging to
  avoid detection. Any detection, unexplained provenance mismatch, missing
  signing trust or incomplete lifecycle test remains a release blocker.

## WinGet (later, not a substitute for signed updates)

Once a stable reviewed public HTTPS MSI exists, author a version, installer
and locale manifest using the then-current official WinGet schema/tool.
Use a package identifier/publisher approved by the owner; do not imply
a verified identity from the project nickname. Installer metadata should
include actual x64/user scope, MSI installer type, immutable direct
release URL, exact final InstallerSha256, ProductCode, and actual ARP
display name/version/publisher and upgrade identity. Advertise only supported
Windows versions; if desktop activation itself requires known Win10/11
build revisions, document those separately from MSI's minimum OS.

Run `winget validate --manifest <local manifest directory>` and verify
`winget hash --file <exact reviewed artifact>` output against the final
release digest using the installed client's documented syntax. Local
validation is schema checking, not product security certification. Test
real WinGet install, upgrade, failure and uninstall flows in disposable
Windows test snapshots where WinGet is normally available; no AV weakening
or forced shutdown. Use no hash/malware-check override. If per-user
maintenance interlock prevents unattended servicing without explicit
preparation, document this, improve supported flows, and postpone WinGet
publication rather than whitelist a bypass. MSI arguments cannot grant
permission to ignore maintenance state.

Only after independent package, lifecycle and Defender gate passes,
owner approval to submit, approved identity and public version
immutability, prepare a PR to the official community manifest repository.
Do not submit or upload any artifacts now. A WinGet accepted manifest
does not replace the independently pinned signed in-app update feed.

Primary references: [manifest authoring](https://learn.microsoft.com/en-us/windows/package-manager/package/manifest),
[manifest validation](https://learn.microsoft.com/en-us/windows/package-manager/winget/validate),
[hash command](https://learn.microsoft.com/en-us/windows/package-manager/winget/hash),
[repository submission](https://learn.microsoft.com/en-us/windows/package-manager/package/winget-validation),
[repository validation issues](https://learn.microsoft.com/en-us/windows/package-manager/package/repository).

## Next-sprint implementation checklist and release gate

1. **Runtime/CLI:** maintenance guard protocol, multi-route/same-user-session
   interlock, explicit preparation/cancel/repair UI, durable recovery and
   accurate status. Pure tests + Windows process/lock tests. Existing
   version remains available and restorable.
2. **Installer:** pinned WiX version/license reviewed; minimal user MSI
   fixture using inert payload, same-directory A/B upgrades, standard repair
   and uninstall; ICE and MSI table audit. No active runtime mutation in
   this fixture. Test nonadmin path, custom path, upgrade flags and
   rollback with injected deterministic file-install failure.
3. **Integration:** combine real reviewed package with runtime interlock.
   Verify ordinary activation/deactivation on supported Win10/11 VMs before
   failure tests; no user's production desktop without approval.
4. **Updater:** schema=2 verification/parser and local staging proof,
   strict format/metadata/installed-version checks, fixed MSI invocation
   and genuine completion/cleanup after process exits. Preserve v1 tests.
5. **Migration:** explicit NSIS transition after pure MSI lifecycle works;
   cannot silently lose old repair options, settings or trust configuration.
6. **Independent acceptance:** build replay/payload audit, protected signing
   if approved, exact artifacts and Defender review, then WinGet local tests.
   No publication implied by completing any subset.

Minimum test matrix (fresh snapshots for supported Windows 10 and Windows 11):
fresh install/uninstall standard user; path with spaces; exact one hub
shortcut; autostart off/on/preserved; update same path; refused path/ALLUSERS
mismatch; refused downgrade/same version substitution; direct ARP/MSI
uninstall/repair/upgrade prepared and unprepared; silent mode; old active
or merely starting process; concurrent manual/Startup activation; same-user
other session; locked payload; corrupt/ambiguous journal; missing recovery
EXE; Deactivate or Recover failure; cancel before removal; injected upgrade
failure after old MSI removal; unexpected reboot requirement; crash with
maintenance marker; valid and invalid signatures/hashes/version/product
metadata; trusted-config preservation; signed artifact stage replacement
attempt; Defender check; optional explicit NSIS migration and migration
failure. Validate exact existing payload/hash/registration/shortcut and
profile files on failure, no session activation after installer exits.
Verify native taskbar/wallpaper/window placement and desktop visibility
before/after Deactivate; pending ambiguous windows must block servicing.

Record test commit, package hash, OS build/revision, test context/PID
ownership, MSI verbose log outcome and whether rollback restored the
old MSI. Capture no personal window content or secrets. No tests, new
installer or migration have been run as part of this design.
