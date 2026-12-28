#requires -Version 7.2
# Local source-only lab build. Never executes, packages or installs Hoek.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][switch]$DisposableVm,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{40}$')][string]$ReviewedSourceCommit
)
$ErrorActionPreference = 'Stop'
if (-not $DisposableVm) { throw 'Declare a disposable Windows VM; do not use the real desktop.' }
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
    [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [Runtime.InteropServices.Architecture]::X64) {
    throw 'Windows x64 VM required.'
}
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
try {
    if ([Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Use an ordinary unelevated lab account.'
    }
} finally { $identity.Dispose() }

function Assert-LocalDirectory([string]$Path) {
    if ($Path -notmatch '^[A-Za-z]:\\' -or
        [IO.DriveInfo]::new([IO.Path]::GetPathRoot($Path)).DriveType -ne [IO.DriveType]::Fixed) {
        throw 'Use a fixed local VM drive.'
    }
    for ($dir = Get-Item -LiteralPath $Path; $null -ne $dir; $dir = $dir.Parent) {
        if (-not $dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Redirected lab directory refused.'
        }
    }
}
$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
Assert-LocalDirectory $root
$commit = $ReviewedSourceCommit.ToLowerInvariant()
$evidence = "$root-evidence"
if (Test-Path -LiteralPath $evidence) { throw 'Evidence directory already exists; use a fresh checkout.' }
$git = (Get-Command git.exe -CommandType Application | Select-Object -First 1).Source
$rustup = (Get-Command rustup.exe -CommandType Application | Select-Object -First 1).Source
$python = (Get-Command python.exe -CommandType Application | Select-Object -First 1).Source

function Assert-CleanSource {
    $top = @(& $git rev-parse --show-toplevel)
    if ($LASTEXITCODE -ne 0 -or $top.Count -ne 1 -or [IO.Path]::GetFullPath($top[0]) -ine $root) {
        throw 'Expected the reviewed repository root.'
    }
    $head = @(& $git rev-parse --verify HEAD)
    if ($LASTEXITCODE -ne 0 -or $head.Count -ne 1 -or $head[0].Trim() -cne $commit) {
        throw 'Source commit does not match the reviewed SHA.'
    }
    $dirty = @(& $git status --porcelain=v1 --untracked-files=all --ignored=matching)
    if ($LASTEXITCODE -ne 0 -or $dirty.Count -ne 0) { throw 'Fresh clean checkout required (including ignored files).' }
}

function Read-DefenderStatus {
    $mp = Get-MpComputerStatus
    if (-not $mp.AMServiceEnabled -or -not $mp.AntivirusEnabled -or -not $mp.RealTimeProtectionEnabled -or
        $mp.AMRunningMode -ne 'Normal' -or $mp.DefenderSignaturesOutOfDate -or
        -not $mp.AntivirusSignatureLastUpdated -or
        ((Get-Date) - $mp.AntivirusSignatureLastUpdated).TotalDays -gt 3) {
        throw 'Normal active Defender with recent definitions required; do not change security policy to pass.'
    }
    $mp | Select-Object AMServiceEnabled, AntivirusEnabled, RealTimeProtectionEnabled,
        AMRunningMode, AMEngineVersion, AntivirusSignatureVersion, AntivirusSignatureLastUpdated
}

Push-Location -LiteralPath $root
try {
    Assert-CleanSource
    $os = Get-CimInstance Win32_OperatingSystem -Property Caption, Version, BuildNumber, ProductType
    if ($os.ProductType -ne 1 -or $os.Version -notlike '10.*') { throw 'Windows 10/11 client VM required.' }
    $before = Read-DefenderStatus

    # Tool provenance, VM isolation, source/dependency review and exclusions
    # are operator prerequisites, not proved by these checks.
    $toolchain = '1.100.1-x86_64-pc-windows-msvc'
    $target = 'x86_64-pc-windows-msvc'
    $rust = @(& $rustup run $toolchain rustc -vV)
    if ($LASTEXITCODE -ne 0 -or $rust -notcontains "host: $target" -or $rust -notcontains 'release: 1.100.1') {
        throw 'Required official pinned MSVC toolchain unavailable.'
    }
    $cargo = @(& $rustup run $toolchain cargo --version)
    if ($LASTEXITCODE -ne 0 -or $cargo.Count -ne 1) { throw 'Cargo unavailable.' }
    & $python -I -B scripts/check-source-only.py
    if ($LASTEXITCODE -ne 0) { throw 'Source-only gate verification failed.' }
    Assert-CleanSource
    $lock = (Get-FileHash -LiteralPath 'Cargo.lock' -Algorithm SHA256).Hash

    New-Item -ItemType Directory -Path $evidence | Out-Null
    'BUILD INCOMPLETE - UNREVIEWED - NOT FOR EXECUTION' | Set-Content -LiteralPath "$evidence/status.txt"
    $commit | Set-Content -LiteralPath "$evidence/source-commit.txt"
    $lock | Set-Content -LiteralPath "$evidence/Cargo.lock.sha256.txt"
    $rust | Set-Content -LiteralPath "$evidence/rustc.txt"
    $cargo | Set-Content -LiteralPath "$evidence/cargo.txt"
    $os | Select-Object Caption, Version, BuildNumber | ConvertTo-Json | Set-Content -LiteralPath "$evidence/os.json"
    $before | ConvertTo-Json | Set-Content -LiteralPath "$evidence/defender-before.json"

    $bins = @('hoek-launcher','hoek-panel','hoek-session','hoek-update','hoek-wm')
    $build = Join-Path $evidence 'target'
    $buildArgs = @('run',$toolchain,'cargo','build','--workspace','--locked','--release','--target',$target,'--target-dir',$build)
    foreach ($bin in $bins) { $buildArgs += @('--bin', $bin) }
    & $rustup @buildArgs 2>&1 | Tee-Object -FilePath "$evidence/build.log"
    if ($LASTEXITCODE -ne 0) { throw 'Build failed; no candidate ready for review.' }

    Assert-CleanSource
    if ((Get-FileHash -LiteralPath 'Cargo.lock' -Algorithm SHA256).Hash -cne $lock) { throw 'Lockfile changed.' }
    Read-DefenderStatus | ConvertTo-Json | Set-Content -LiteralPath "$evidence/defender-after.json"

    $out = Join-Path $build "$target/release"
    Assert-LocalDirectory $out
    $expected = @($bins | ForEach-Object { "$_.exe" })
    $files = @(Get-ChildItem -LiteralPath $out -File -Force)
    $exes = @($files | Where-Object Extension -eq '.exe' | Sort-Object Name)
    if ($exes.Count -ne $expected.Count -or
        @(Compare-Object -ReferenceObject $expected -DifferenceObject @($exes.Name)).Count -ne 0 -or
        @($files | Where-Object Extension -in @('.dll','.com','.cmd','.bat','.ps1','.sys','.scr','.cpl','.ocx','.msi')).Count -ne 0) {
        throw 'Unexpected runtime file inventory; not ready for review.'
    }
    $inventory = @($exes | ForEach-Object {
        if ($_.Length -le 0 -or ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Unexpected candidate file type.'
        }
        [PSCustomObject]@{ Name = $_.Name; Bytes = $_.Length; SHA256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
    })
    $inventory | Export-Csv -LiteralPath "$evidence/payload.csv" -NoTypeInformation
    'BUILT - UNREVIEWED - NOT FOR EXECUTION' | Set-Content -LiteralPath "$evidence/status.txt"
    Write-Host "Candidate for independent review only: $out"
    Write-Host "Evidence: $evidence. NOT security clearance, no Hoek executable launched."
} finally { Pop-Location }
