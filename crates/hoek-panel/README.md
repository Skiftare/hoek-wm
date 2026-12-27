# Hoek panel

A single native AppBar on the **primary monitor**, independent of the window manager and Explorer. Left: Deactivate Hoek and the actual active Hoek workspace (when reported by the running manager). Middle: Apps, launching the adjacent `hoek-launcher.exe`. Right: local date/time and battery level if Windows can report it. No fake network, keyboard, notification or tray indicators. Click the labelled Deactivate Hoek control to invoke the session controller and restore the normal desktop, or right-click for Open apps / Deactivate Hoek / Exit panel only. Deactivation requires the adjacent `hoek-session.exe`. No application windows are killed by the panel.

```powershell
.\hoek-panel.exe
.\hoek-panel.exe --config C:\configs\hoek.toml
.\hoek-panel.exe --stop
```

Reads the shared config at startup: `panel.enabled`, `panel.edge` (`top`/`bottom`), `panel.height_px`, and all `appearance` colors plus `radius_px`. Dimensions scale with monitor DPI. `radius_px=0` means a square button; rounding affects panel controls, not the rectangular area reserved with the Windows shell. Changes take effect after stop/start. An explicit config path is also passed to the launcher. No shell is used to launch executables, including the deactivation command, no administrator privileges or auto-start are needed, and Windows' taskbar is neither hidden nor replaced.

The UI thread blocks in the Win32 message loop. It redraws on native invalidation, workspace, power, display and clock changes; there is one timer aligned to the next minute, not a continuous draw loop. Direct2D chooses the render target (acceleration where available); DirectWrite draws text. The application does not select a high-performance adapter. A single device-loss retry is made per paint, without a tight recovery loop.

AppBar registration is renewed after Explorer restarts. Full-screen AppBar notifications lower the panel, and ordinary exit unregisters the AppBar. Display and DPI changes re-negotiate placement. Screen edges, reserve/restore behavior, scaling, fullscreen behavior, and working-set/idle consumption must still be verified on actual Windows 10/11 desks. There is no promise that an added panel consumes less memory than not running it.

References: [Microsoft: desktop toolbars](https://learn.microsoft.com/windows/win32/shell/application-desktop-toolbars) and [Direct2D rendering overview](https://learn.microsoft.com/windows/win32/direct2d/render-targets-overview).
