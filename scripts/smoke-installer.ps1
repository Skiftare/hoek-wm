# CI-only disposable runner test. Refuse to touch an existing installation or profile.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP) { throw 'CI disposable runner required' }
$dir = Join-Path $env:RUNNER_TEMP ('hoek-smoke-' + [guid]::NewGuid().ToString('N'))
$profileDir = Join-Path $env:LOCALAPPDATA 'Hoek'
$reg = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HoekWM'
if ((Test-Path $reg) -or (Test-Path $profileDir)) { throw 'Existing state: refusing installer smoke test' }
$cfg = Join-Path $profileDir 'config.toml'
New-Item -ItemType Directory $profileDir | Out-Null
Set-Content -LiteralPath $cfg -Value 'test_marker = "keep"' -NoNewline
try {
    # NSIS /D must be last, and is intentionally not quoted even when the path contains spaces.
    $setup = (Resolve-Path 'dist/Hoek-Setup.exe').Path
    $p = Start-Process -FilePath $setup -ArgumentList "/S /D=$dir" -PassThru -Wait
    if ($p.ExitCode -ne 0) { throw "Setup failed: $($p.ExitCode)" }
    foreach ($exe in 'hoek-session','hoek-wm','hoek-panel','hoek-launcher','hoek-update','Uninstall') {
        if (-not (Test-Path -LiteralPath (Join-Path $dir "$exe.exe"))) { throw "Missing $exe.exe" }
    }
    foreach ($wallpaper in 'graphite.jpg','amber.jpg','monolith.jpg') {
        if (-not (Test-Path -LiteralPath (Join-Path $dir "wallpapers/$wallpaper"))) { throw "Missing bundled wallpaper: $wallpaper" }
    }
    if ((Get-ItemProperty $reg).InstallLocation -ne $dir) { throw 'Wrong per-user registration' }
    # NSIS should reuse a previously selected /D directory when updater invokes a new installer with no /D.
    $repeat = Start-Process -FilePath $setup -ArgumentList '/S' -Wait -PassThru
    if ($repeat.ExitCode -ne 0 -or (Get-ItemProperty $reg).InstallLocation -ne $dir) { throw 'Upgrade lost original path' }
    $programs = [Environment]::GetFolderPath('Programs')
    $shortcut = Join-Path $programs 'Hoek\Deactivate Hoek.lnk'
    if (-not (Test-Path $shortcut)) { throw 'Deactivate shortcut missing' }
    $ws = New-Object -ComObject WScript.Shell
    $link = $ws.CreateShortcut($shortcut)
    if ($link.Arguments -ne '--deactivate' -or $link.TargetPath -ne (Join-Path $dir 'hoek-session.exe')) { throw 'Deactivate shortcut target mismatch' }
    # The command is idempotent on a clean desktop: must not start any session.
    $deactivate = Start-Process -FilePath (Join-Path $dir 'hoek-session.exe') -ArgumentList '--deactivate' -PassThru
    if (-not $deactivate.WaitForExit(15000)) { $deactivate.Kill(); throw 'Deactivate timed out on clean desktop' }
    if ($deactivate.ExitCode -ne 0) { throw 'Deactivate on inactive desktop failed' }
    $startup = Join-Path ([Environment]::GetFolderPath('Startup')) 'Hoek.lnk'
    if (Test-Path $startup) { throw 'Unexpected first-install autostart' }
    $u = Start-Process -FilePath (Join-Path $dir 'Uninstall.exe') -ArgumentList '/S' -Wait -PassThru
    if ($u.ExitCode -ne 0) { throw "Uninstall failed: $($u.ExitCode)" }
    for ($i=0; $i -lt 100 -and (Test-Path $reg); $i++) { Start-Sleep -Milliseconds 100 }
    if ((Test-Path $reg) -or (Test-Path (Join-Path $dir 'hoek-session.exe'))) { throw 'Uninstall incomplete' }
    if ((Get-Content -LiteralPath $cfg -Raw) -ne 'test_marker = "keep"') { throw 'User configuration was changed' }
} finally {
    # This profile did not exist before the test, but remove only our sentinel and test trust config.
    if (Test-Path $cfg) { Remove-Item -LiteralPath $cfg -Force }
    $trust=Join-Path $profileDir 'update.conf'
    if (Test-Path $trust) { Remove-Item -LiteralPath $trust -Force }
    if (-not (Get-ChildItem -LiteralPath $profileDir -Force)) { Remove-Item -LiteralPath $profileDir }
}
