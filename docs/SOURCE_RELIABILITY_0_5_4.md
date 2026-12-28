# Source-only checkpoint 0.5.4

Three narrowly scoped corrections on the independently verified 0.5.3 source:

- Native workspace moves recheck the requested ordinal against the selected desktop GUID immediately before both move paths, not only GUID presence. A reordered desktop list stops the request.
- Repeated launcher focus notifications no longer overwrite the preferred column during vertical navigation across a short row.
- The prospective maintenance policy binds transaction and partial-install evidence to the exact lease, including process identity, session and creation time, rather than operation ID alone. This is a pure policy correction, not an installed maintenance coordinator or OS-authenticated lease.

Regression tests cover the changed behavior. Source-only distributions remain blocked. No live Windows GUI, native maintenance transaction, installer, security verdict or signing is claimed. See [daily-driver acceptance](DAILY_DRIVER_ACCEPTANCE.md), [lab readiness](LAB_READINESS.md), and the [verified 0.5.3 checkpoint](FINAL_SOURCE_CHECKPOINT.md).
