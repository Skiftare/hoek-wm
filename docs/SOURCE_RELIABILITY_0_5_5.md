# Source-only checkpoint 0.5.5

Three focused changes after the [verified 0.5.4 source](SOURCE_RELIABILITY_0_5_4.md):

- Treat unknown DWM cloaking as unknown, not as proof of visibility. Manager recovery and mutation paths retain unresolved ownership rather than guessing; the standalone recovery uses the same read helper.
- Before reading maintenance profile state, independently check the current kernel process instance and match its session to its token. This is self-context validation, not peer authentication or a lifetime maintenance lease.
- The Hub describes the taskbar mode **at activation**, not current Explorer visibility. This does not resolve a physical duplicate taskbar and does not change taskbar suppression or restore behavior.

Source-only distribution gates are unchanged. Real Windows desktop/Defender/maintenance validation and signed artifacts remain prerequisites for a release. See [daily-driver acceptance](DAILY_DRIVER_ACCEPTANCE.md) and [lab readiness](LAB_READINESS.md).
