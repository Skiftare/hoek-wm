# Hoek 0.3.0 source-only integration gates

**Distribution status: blocked.** 0.3.0 is a development branch, not an
installable or production release. The previous NSIS authoring is retained
only as historical source for the future coordinator. The source branch
deliberately refuses all fresh setup, upgrade, direct/silent uninstall,
portable ZIP generation and release packaging until servicing is separately
implemented and accepted. This does not retroactively control old installers
or uninstallers. Do not execute old quarantined packages or cached `dist`
outputs; do not lower or bypass Defender protections.

## Enforced development posture

- `installer/hoek.nsi`: unconditional authoring error before any actual setup
  instructions; no command-line or macro option enables this prototype.
- `scripts/package.py`: unconditional refusal before reading any binaries or
  creating a distribution directory; includes `--zip-only`.
- `scripts/package-windows.ps1` and `scripts/smoke-installer.ps1`: unconditional
  refusal before building/running packages or touching the profile/registry.
- CI: regular Linux and Windows source tests; Windows release-profile compile
  check. No installer smoke, packaging step, daemon activation or artifact
  upload. Native lab fixtures which mutate desktop/servicing state remain
  ignored. `scripts/check-source-only.py` verifies the refusal and actual
  Python packaging entrypoint exits before output, with synthetic absent
  input and test-owned temporary path only.
- Release workflow: verification fails before the build and publishing jobs.
  The protected exact artifact SHA review and signing steps are unchanged; no
  key, certificate or trust override can unlock this source-only gate.

This is an intentional engineering blockade, not a proof of runtime safety,
an independently reviewed package, or an alternate route around the previous
Defender incident. Earlier branches and published tags are not altered.

## 0.3.0 source-integration acceptance

Treat the previously validated prototype tests as component evidence only.
The source integration must establish **all** of these properties separately:

| Area | Source/CI gate | Required native evidence before enabling servicing |
| --- | --- | --- |
| Maintenance policy and journal | Bounded and canonical records; unknown/corrupt/missing-in-ambiguous-context state fails closed; user/family/path scope and generation preserved. Pure tests + Windows compile. | Actual ordinary unelevated account, trustworthy local profile/ACL/volume/file identity, cooperative cross-process and same-user-session exclusion, crash/abandoned lease behavior. No age-based clearing. |
| Runtime admission | Shared preflight at every mutating route, before hooks, window claim, wallpaper/taskbar or AppBar mutations. Clean legacy absence only positively verified; unknown state denies. Recovery remains narrow, not maintenance write authority. Unit tests for route/decision. | Start/stop/activate races, other same-user session, already-running or just-starting components, all owned process identities and exact native restoration in disposable Win10/11. |
| Schema-2 update manifest | Strict detached Ed25519 verification, canonical data, version/kind/arch/scope, exact approved host/repo and artifact metadata, bounded size/hash. Existing locked dependencies only. No signing key. | Trusted configured key, actual package metadata and secure staging/identity, explicit consent, actual version and provenance. Signature alone does not permit launch. |
| Updater servicing | Refuse all install paths while coordinator absent; no launch/download-as-install fallback. Check/trust-status remain distinct and read-only with explicit action, no automatic install. Preserve v1 verification behavior. | Only reviewed coordinator may invoke exact verified package after complete maintenance evidence. Test all invalid/ambiguous states, abort/recovery and actual completion. |
| NSIS servicing | Authoring and packaging blocked now; source design only. No direct setup/ARP/command-line flag can replace authenticated coordinator transaction. | Verified staged outer coordinator, durable owner/state lock and actual installer child identity, guarded file/shortcut/registry transaction; same directory and profile preservation, explicit rollback with postconditions and crash recovery. |
| Verification and release | No artifact created from this 0.3.0 development workflow. | Exact extracted payload and installer provenance, independent security review and actual AV examination with Protections on, Win10/11 non-admin GUI/servicing lab, explicit owner approval, protected approved artifact hashes. |

The initial implementation is not permitted to claim that native program
activation or installation works merely because Rust compiles or pure tests
pass. An on-disk maintenance record is evidence to validate, not a bypass flag.

## Tests required before removing any distribution block

1. **Runtime/identity:** normal and abnormal startup/deactivate, exact
   installation path and same-user session identity; independent owned
   process evidence; unverified, elevated, session-0, corrupt/unknown
   record, foreign owner, redirect/reparse and locked file all fail safely.
   Never force-close unrelated processes, change machine policy, or
   manufacture successful native recovery.
2. **Coordinator/transaction:** explicit owner-approved staged operation;
   verified live owner and bound child; write-before-mutate, progress
   readback and recoverable durable record. Run half-completed setup,
   rejected direct/silent/ARP paths, concurrent Startup/hub activation,
   cross-session conflicts, timeout/cancel and coordinator/child crash.
   Test NSIS's default self-copy uninstaller behavior: wrapper exit is not
   actual completion. Any explicit staged child selection must prove actual
   owner, process/file identity and transaction state; a path argument alone
   is not authority.
3. **Rollback/preservation:** inert fresh disposable fixture first, then
   verified same-version and newer-package scenarios with injected failure
   before/after each staged change. Compare actual file/package registration
   and shortcut/autostart targets with prior inventory; preserve all
   user-managed config, update trust and pending journals. No automatic
   reactivation, reboot replacement, recursive deletion or fake atomic
   multi-step swap. NSIS is not MSI transaction rollback. Unknown outcome
   leaves explicit recovery pending, not an assumed clean install/uninstall.
4. **Update trust:** exact reviewed artifact(s); signed manifest verifies
   correct identity, size, hash, version and actual kind; wrong/missing
   trust, corrupt signature, stale or substituted metadata, rollback,
   mismatched path and failed/cancelled maintenance all deny launch. Test
   no installer execution under incomplete coordinator/record. Never
   introduce unsigned fallback, arbitrary manifest command or signature
   bypass.
5. **Independent acceptance:** review exact build inputs/dependencies,
   extracted payload, installer code and hashes. Only on a disposable standard
   user Windows 10/11 lab with normally active, current Defender protections
   and reviewed artifacts, perform actual fresh install/upgrade/uninstall/
   rollback and native desktop checks. No unresolved detection or unknown
   provenance. Record version/OS, exact artifact SHA(s), observed results
   and definitions. Approval of source or a clean CI job is not AV review.
   A separate exact-artifact submission or signing service purchase requires
   authorization. Do not force any installer or run quarantined files.

The current protected release review still applies after real safety tests.
Removal of these source-only blockers requires a new reviewed source change;
there is no runtime switch, environment variable or command-line bypass.

See [packaging v2 design](PACKAGING_V2.md) for MSI only after actual native
maintenance and nested rollback prove safe. Official NSIS process-lifecycle
references: [command-line arguments](https://nsis.sourceforge.io/Docs/Chapter3.html)
and [uninstaller exit behavior](https://nsis.sourceforge.io/Docs/AppendixD.html).
