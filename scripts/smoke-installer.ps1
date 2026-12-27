# 0.3.0 source-only. Retain the old fixture below as design reference; do not execute it.
throw 'Hoek 0.3.0 source-only: setup, portable packaging and servicing are blocked until the maintenance coordinator and rollback are validated.'
# CI-only disposable runner test. Refuse to touch an existing installation or profile.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP) { throw 'CI disposable runner required' }
$dir = Join-Path $env:RUNNER_TEMP ('hoek-smoke-' + [guid]::NewGuid().ToString('N'))
$profileDir = Join-Path $env:LOCALAPPDATA 'Hoek'
$reg = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HoekWM'
$programs = [Environment]::GetFolderPath('Programs')
$menu = Join-Path $programs 'Hoek'
if ((Test-Path $reg) -or (Test-Path $profileDir) -or (Test-Path $menu)) { throw 'Existing state: refusing installer smoke test' }
$cfg = Join-Path $profileDir 'config.toml'
$uninstallProbe = Join-Path $env:RUNNER_TEMP ('hoek-uninstall-probe-' + [guid]::NewGuid().ToString('N') + '.exe')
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
    foreach ($notice in 'NATIVE_DESKTOPS.md','DEPENDENCIES.md') {
        if (-not (Test-Path -LiteralPath (Join-Path $dir "docs/$notice"))) { throw "Missing third-party license/provenance notice: $notice" }
    }
    if ((Get-ItemProperty $reg).InstallLocation -ne $dir) { throw 'Wrong per-user registration' }
    # A missing registered recovery executable must block setup AND uninstall,
    # leaving existing registry/files/config intact. Only temporarily rename our
    # own freshly-installed fixture, never a user's files.
    # NSIS docs Appendix D: the launcher stub cannot propagate the child's exit
    # code. Run an exact CI-only copy with _?= as the last unquoted parameter
    # so we can actually assert the uninstaller's errorlevel.
    Copy-Item -LiteralPath (Join-Path $dir 'Uninstall.exe') -Destination $uninstallProbe
    $session = Join-Path $dir 'hoek-session.exe'
    $held = Join-Path $dir 'hoek-session.qa-held'
    $asset = Join-Path $dir 'wallpapers/graphite.jpg'
    $assetHash = (Get-FileHash -LiteralPath $asset -Algorithm SHA256).Hash
    Move-Item -LiteralPath $session -Destination $held
    try {
        $blocked = Start-Process -FilePath $setup -ArgumentList '/S' -Wait -PassThru
        if ($blocked.ExitCode -eq 0 -or (Test-Path -LiteralPath $session) -or
            -not (Test-Path -LiteralPath $held) -or (Get-ItemProperty $reg).InstallLocation -ne $dir) {
            throw 'Unsafe upgrade: replacement proceeded without the existing recovery tool'
        }
        $blockedUninstall = Start-Process -FilePath $uninstallProbe -ArgumentList "/S _?=$dir" -Wait -PassThru
        Write-Host "Blocked direct uninstall exit=$($blockedUninstall.ExitCode)"
        if ($blockedUninstall.ExitCode -eq 0) { throw 'Direct uninstall: missing recovery tool was not reported as failure' }
        if (-not (Test-Path $reg)) { throw 'Unsafe uninstall removed registry state' }
        if ((Get-ItemProperty $reg).InstallLocation -ne $dir) { throw 'Unsafe uninstall changed registry location' }
        if (-not (Test-Path -LiteralPath $held)) { throw 'Unsafe uninstall removed held recovery fixture' }
        if (-not (Test-Path -LiteralPath $asset)) { throw 'Unsafe uninstall removed bundled wallpaper' }
        if ((Get-FileHash -LiteralPath $asset -Algorithm SHA256).Hash -ne $assetHash) { throw 'Unsafe uninstall modified bundled wallpaper' }
        if ((Get-Content -LiteralPath $cfg -Raw) -ne 'test_marker = "keep"') { throw 'Unsafe uninstall modified config' }
        Write-Host 'Unsafe upgrade/uninstall fixture blocked; registry/assets/config preserved.'
    } finally {
        if ((Test-Path -LiteralPath $held) -and -not (Test-Path -LiteralPath $session)) {
            Move-Item -LiteralPath $held -Destination $session
        }
    }
    # Simulate known older Start menu links on this disposable CI profile.
    $ws = New-Object -ComObject WScript.Shell
    foreach ($old in 'Start Hoek','Deactivate Hoek','Update Hoek','Uninstall Hoek') {
        $legacy = $ws.CreateShortcut((Join-Path $menu "$old.lnk"))
        $legacy.TargetPath = Join-Path $dir 'hoek-session.exe'
        $legacy.Save()
    }
    # NSIS should reuse a previously selected /D directory when updater invokes a new installer with no /D.
    $repeat = Start-Process -FilePath $setup -ArgumentList '/S' -Wait -PassThru
    if ($repeat.ExitCode -ne 0 -or (Get-ItemProperty $reg).InstallLocation -ne $dir) { throw 'Upgrade lost original path' }
    $shortcut = Join-Path $menu 'Hoek.lnk'
    if (-not (Test-Path $shortcut)) { throw 'Hub shortcut missing' }
    $links = @(Get-ChildItem -LiteralPath $menu -Filter '*.lnk' -File)
    if ($links.Count -ne 1 -or $links[0].Name -ne 'Hoek.lnk') { throw 'Legacy shortcut migration failed' }
    $link = $ws.CreateShortcut($shortcut)
    if ($link.Arguments -ne '--hub' -or $link.TargetPath -ne (Join-Path $dir 'hoek-launcher.exe')) { throw 'Hub shortcut target mismatch' }
    # The command is idempotent on a clean desktop: must not start any session.
    $deactivate = Start-Process -FilePath (Join-Path $dir 'hoek-session.exe') -ArgumentList '--deactivate' -PassThru
    if (-not $deactivate.WaitForExit(15000)) { $deactivate.Kill(); throw 'Deactivate timed out on clean desktop' }
    if ($deactivate.ExitCode -ne 0) { throw 'Deactivate on inactive desktop failed' }
    $startup = Join-Path ([Environment]::GetFolderPath('Startup')) 'Hoek.lnk'
    if (Test-Path $startup) { throw 'Unexpected first-install autostart' }
    $u = Start-Process -FilePath (Join-Path $dir 'Uninstall.exe') -ArgumentList '/S' -Wait -PassThru
    if ($u.ExitCode -ne 0) { throw "Uninstall failed: $($u.ExitCode)" }
    for ($i=0; $i -lt 100 -and (Test-Path $reg); $i++) { Start-Sleep -Milliseconds 100 }
    if ((Test-Path $reg) -or (Test-Path (Join-Path $dir 'hoek-session.exe')) -or (Test-Path $menu)) { throw 'Uninstall incomplete' }
    if ((Get-Content -LiteralPath $cfg -Raw) -ne 'test_marker = "keep"') { throw 'User configuration was changed' }
} finally {
    # The direct-uninstaller copy is a uniquely named fixture outside the install directory.
    if (Test-Path -LiteralPath $uninstallProbe) { Remove-Item -LiteralPath $uninstallProbe -Force }
    # This profile did not exist before the test, but remove only our sentinel and test trust config.
    if (Test-Path $cfg) { Remove-Item -LiteralPath $cfg -Force }
    $trust=Join-Path $profileDir 'update.conf'
    if (Test-Path $trust) { Remove-Item -LiteralPath $trust -Force }
    if (-not (Get-ChildItem -LiteralPath $profileDir -Force)) { Remove-Item -LiteralPath $profileDir }
}
