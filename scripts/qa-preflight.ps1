# Source-only QA helper. Never runs/installs Hoek or changes Defender.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][switch]$ConfirmDisposableVm,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ReviewedSetupSha256,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ReviewedZipSha256,
    [Parameter(Mandatory)][string]$SetupPath,
    [Parameter(Mandatory)][string]$ZipPath,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$ReviewReference,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{40}$')][string]$SourceCommit,
    [Parameter(Mandatory)][string]$ReportPath,
    [Parameter(Mandatory)][switch]$ConfirmIndependentReview
)
$ErrorActionPreference = 'Stop'
if (-not $ConfirmDisposableVm -or -not $ConfirmIndependentReview) { throw 'Both confirmations are required.' }
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'Windows disposable VM required.' }
if (-not [Environment]::Is64BitOperatingSystem) { throw '64-bit Windows required.' }

function Assert-FixedLocalPath([string]$Path) {
    if ($Path -notmatch '^[A-Za-z]:\\') { throw 'Use an absolute local-drive path.' }
    $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($Path))
    if ($drive.DriveType -ne [IO.DriveType]::Fixed) { throw 'Use the disposable VM fixed local drive, not a network or removable path.' }
}
Assert-FixedLocalPath $ReportPath
Assert-FixedLocalPath $SetupPath
Assert-FixedLocalPath $ZipPath

# Do not use any remembered/guessed hashes. The operator supplies the independently reviewed pair.
function Get-VerifiedHash([string]$Path, [string]$Expected) {
    $file = Get-Item -LiteralPath $Path
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Artifact must be an ordinary local file, not a directory/reparse point.'
    }
    $actual = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -cne $Expected.ToLowerInvariant()) { throw "Artifact hash mismatch: $($file.Name)" }
    return $actual
}
$setupHash = Get-VerifiedHash $SetupPath $ReviewedSetupSha256
$zipHash = Get-VerifiedHash $ZipPath $ReviewedZipSha256
$os = Get-CimInstance Win32_OperatingSystem -Property Caption,Version,BuildNumber
$mp = Get-MpComputerStatus
if (-not $mp.AMServiceEnabled -or -not $mp.AntivirusEnabled -or -not $mp.RealTimeProtectionEnabled) {
    throw 'Defender is not active with real-time protection. Stop; do not weaken security policy.'
}
if ($mp.AMRunningMode -ne 'Normal' -or $mp.DefenderSignaturesOutOfDate -or
    -not $mp.AntivirusSignatureLastUpdated -or
    ((Get-Date) - $mp.AntivirusSignatureLastUpdated).TotalDays -gt 3) {
    throw 'Defender is not in normal active mode with recent definitions. Stop.'
}
$report = [ordered]@{
    Schema = 1
    CapturedUtc = (Get-Date).ToUniversalTime().ToString('o')
    DisposableVmDeclared = $true
    IndependentReviewDeclared = $true
    ReviewReference = $ReviewReference
    SourceCommit = $SourceCommit.ToLowerInvariant()
    SetupSha256 = $setupHash
    ZipSha256 = $zipHash
    OS = [ordered]@{ Caption = $os.Caption; Version = $os.Version; Build = $os.BuildNumber }
    Defender = [ordered]@{
        AntivirusEnabled = [bool]$mp.AntivirusEnabled
        RealTimeProtectionEnabled = [bool]$mp.RealTimeProtectionEnabled
        RunningMode = $mp.AMRunningMode
        Engine = $mp.AMEngineVersion
        Signature = $mp.AntivirusSignatureVersion
        SignatureUpdatedUtc = $mp.AntivirusSignatureLastUpdated.ToUniversalTime().ToString('o')
    }
    Limitation = 'Local preflight attests operator input, artifact hashes and protection status only; it is not an AV scan, malware verdict, evidence of VM isolation, or permission to bypass quarantine.'
}
# CreateNew prevents overwriting an existing report.
$bytes = [Text.UTF8Encoding]::new($false).GetBytes(($report | ConvertTo-Json -Depth 6))
$stream = [IO.File]::Open([IO.Path]::GetFullPath($ReportPath), [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
try { $stream.Write($bytes,0,$bytes.Length) } finally { $stream.Dispose() }
Write-Host "Preflight report saved: $ReportPath"
Write-Host 'No installer or Hoek process was started. Use qa-desktop.ps1 only in the same disposable VM.'
