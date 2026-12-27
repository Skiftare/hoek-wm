# 0.3.0 source-only. Retain the old packaging flow below as design reference.
throw 'Hoek 0.3.0 source-only: setup, portable packaging and servicing are blocked until the maintenance coordinator and rollback are validated.'
$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'Windows x64 build required' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location $root
try {
    $target = 'x86_64-pc-windows-msvc'
    $out = Join-Path $root 'target'
    $a = @('--target',$target,'--target-dir',$out)
    if (Test-Path Cargo.lock) { $a += '--locked' }
    & cargo test --workspace @a
    if ($LASTEXITCODE -ne 0) { throw 'cargo test failed' }
    & cargo build --workspace --release --bins @a
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    & (Join-Path $out "$target/release/hoek-wm.exe") --help
    if ($LASTEXITCODE -ne 0) { throw 'daemon help smoke test failed' }
    & python (Join-Path $PSScriptRoot 'package.py') --bin-dir (Join-Path $out "$target/release")
    if ($LASTEXITCODE -ne 0) { throw 'Packaging failed' }
} finally { Pop-Location }
