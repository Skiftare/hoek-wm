# Source-only manual Win10/11 QA harness. No Hoek execution, hotkey injection, or screenshots.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][switch]$ConfirmDisposableVm,
    [Parameter(Mandatory)][switch]$ConfirmReviewedArtifacts,
    [Parameter(Mandatory)][string]$PreflightReport,
    [Parameter(Mandatory)][string]$ReportPath,
    [ValidateRange(1,10)][int]$CaptureDelaySeconds = 4,
    [ValidateRange(0,12)][int]$RestoreTolerancePixels = 4
)
$ErrorActionPreference = 'Stop'
if (-not $ConfirmDisposableVm -or -not $ConfirmReviewedArtifacts) { throw 'Both confirmations required.' }
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'Windows disposable VM required.' }
if ([Threading.Thread]::CurrentThread.ApartmentState -ne 'STA') { throw 'Run this helper in PowerShell -STA.' }
function Assert-FixedLocalPath([string]$Path) {
    if ($Path -notmatch '^[A-Za-z]:\\') { throw 'Use an absolute local-drive path.' }
    $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($Path))
    if ($drive.DriveType -ne [IO.DriveType]::Fixed) { throw 'Use the disposable VM fixed local drive, not a network or removable path.' }
}
Assert-FixedLocalPath $PreflightReport
Assert-FixedLocalPath $ReportPath
$pre = Get-Content -LiteralPath $PreflightReport -Raw | ConvertFrom-Json
if ($pre.Schema -ne 1 -or $pre.DisposableVmDeclared -ne $true -or $pre.IndependentReviewDeclared -ne $true -or
    $pre.SetupSha256 -notmatch '^[a-f0-9]{64}$' -or $pre.ZipSha256 -notmatch '^[a-f0-9]{64}$' -or
    $pre.SourceCommit -notmatch '^[a-f0-9]{40}$' -or [string]::IsNullOrWhiteSpace($pre.ReviewReference)) {
    throw 'Missing reviewed-artifact preflight report.'
}
$age = [DateTimeOffset]::UtcNow - [DateTimeOffset]::Parse([string]$pre.CapturedUtc)
if ($age.TotalHours -lt -0.1 -or $age.TotalHours -gt 12) { throw 'Preflight must be from this session (within 12 hours).' }
$os = Get-CimInstance Win32_OperatingSystem -Property BuildNumber
$mp = Get-MpComputerStatus
if ($os.BuildNumber -ne $pre.OS.Build -or -not $mp.AMServiceEnabled -or -not $mp.AntivirusEnabled -or
    -not $mp.RealTimeProtectionEnabled -or $mp.AMRunningMode -ne 'Normal' -or
    $mp.DefenderSignaturesOutOfDate -or -not $mp.AntivirusSignatureLastUpdated -or
    ((Get-Date) - $mp.AntivirusSignatureLastUpdated).TotalDays -gt 3) {
    throw 'VM build/protection changed from required preflight; stop.'
}
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
if (-not ('HoekQa.ReadOnlyDesktop' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Security.Cryptography;
namespace HoekQa {
    public static class ReadOnlyDesktop {
        [StructLayout(LayoutKind.Sequential)]
        public struct RECT { public int Left, Top, Right, Bottom; }
        [StructLayout(LayoutKind.Sequential)]
        struct APPBARDATA {
            public uint cbSize;
            public IntPtr hWnd;
            public uint uCallbackMessage, uEdge;
            public RECT rc;
            public IntPtr lParam;
        }
        [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT rc);
        [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
        [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("shell32.dll")] static extern UIntPtr SHAppBarMessage(uint op, ref APPBARDATA data);
        [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true, SetLastError=true)]
        static extern bool SystemParametersInfoW(uint action, uint size, StringBuilder value, uint flags);
        public static ulong TaskbarState() {
            APPBARDATA a = new APPBARDATA();
            a.cbSize = (uint)Marshal.SizeOf(typeof(APPBARDATA));
            return SHAppBarMessage(4, ref a).ToUInt64(); // ABM_GETSTATE, read-only
        }
        public static string WallpaperFingerprint() {
            StringBuilder s = new StringBuilder(32768);
            if (!SystemParametersInfoW(0x73, (uint)s.Capacity, s, 0)) return null; // SPI_GETDESKWALLPAPER
            using (SHA256 h = SHA256.Create()) {
                return BitConverter.ToString(h.ComputeHash(Encoding.Unicode.GetBytes(s.ToString()))).Replace("-", "").ToLowerInvariant();
            }
        }
    }
}
'@
}
[Windows.Forms.Application]::EnableVisualStyles()

function New-Dummy([string]$Name,[int]$X,[int]$Y) {
    $form = [Windows.Forms.Form]::new()
    $form.Text = "Hoek QA - Dummy $Name"
    $form.StartPosition = 'Manual'
    $form.Location = [Drawing.Point]::new($X,$Y)
    $form.Size = [Drawing.Size]::new(340,245)
    $form.BackColor = [Drawing.Color]::FromArgb(27,27,29)
    $label = [Windows.Forms.Label]::new()
    $label.Text = "SYNTHETIC WINDOW $Name"
    $label.ForeColor = [Drawing.Color]::White
    $label.Dock = 'Fill'
    $label.TextAlign = 'MiddleCenter'
    $label.Font = [Drawing.Font]::new('Segoe UI',18)
    $form.Controls.Add($label)
    return $form
}
$screen = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$script:DummyA = New-Dummy 'A' ($screen.Left+40) ($screen.Top+60)
$script:DummyB = New-Dummy 'B' ($screen.Left+410) ($screen.Top+95)
$script:WindowControl = [Windows.Forms.Form]::new()
$script:WindowControl.Text = 'Hoek QA - Manual checkpoints'
$script:WindowControl.StartPosition = 'Manual'
$script:WindowControl.Location = [Drawing.Point]::new(($screen.Left+80),($screen.Top+350))
$script:WindowControl.Size = [Drawing.Size]::new(510,230)
$script:WindowControl.MinimumSize = [Drawing.Size]::new(370,190)

$script:Steps = [Windows.Forms.ComboBox]::new()
$script:Steps.DropDownStyle = 'DropDownList'
[void]$script:Steps.Items.AddRange(@('Baseline','Tiled','Focus-A','Focus-B','Workspace-2','Workspace-1','Minimize-A','Deactivate-1','Deactivate-2'))
$script:Steps.SelectedIndex = 0
$script:Steps.SetBounds(14,14,230,30)
$script:Button = [Windows.Forms.Button]::new()
$script:Button.Text = 'Capture after delay'
$script:Button.SetBounds(254,14,220,32)
$script:Status = [Windows.Forms.Label]::new()
$script:Status.Text = 'Before starting Hoek, capture baseline. Follow docs/VM-QA.md.'
$script:Status.SetBounds(14,58,460,100)
$script:WindowControl.Controls.AddRange(@($script:Steps,$script:Button,$script:Status))

$script:Timer = [Windows.Forms.Timer]::new()
$script:Timer.Interval = $CaptureDelaySeconds * 1000
$script:Baseline = $null
$script:Pending = $null
$script:Tolerance = $RestoreTolerancePixels
$script:Writer = $null
function Write-Record($Record) {
    $script:Writer.WriteLine(($Record | ConvertTo-Json -Depth 10 -Compress))
    $script:Writer.Flush()
}
function Own-State($Form,[string]$Name,[IntPtr]$Foreground) {
    # Never inspect other processes, other windows' captions, or their handles.
    $h = $Form.Handle
    $r = [HoekQa.ReadOnlyDesktop+RECT]::new()
    if (-not [HoekQa.ReadOnlyDesktop]::GetWindowRect($h,[ref]$r)) { throw "Cannot query synthetic window $Name" }
    $rect = [Drawing.Rectangle]::FromLTRB($r.Left,$r.Top,$r.Right,$r.Bottom)
    $onscreen = $false
    foreach ($display in [Windows.Forms.Screen]::AllScreens) {
        if ([Drawing.Rectangle]::Intersect($rect,$display.Bounds).Width -gt 0 -and
            [Drawing.Rectangle]::Intersect($rect,$display.Bounds).Height -gt 0) { $onscreen=$true; break }
    }
    return [ordered]@{
        Name=$Name; Left=$r.Left; Top=$r.Top; Right=$r.Right; Bottom=$r.Bottom
        Visible=[HoekQa.ReadOnlyDesktop]::IsWindowVisible($h)
        Minimized=[HoekQa.ReadOnlyDesktop]::IsIconic($h); OnScreen=$onscreen
        Foreground=($Foreground -eq $h)
    }
}
function Capture-State([string]$Step) {
    $fg=[HoekQa.ReadOnlyDesktop]::GetForegroundWindow()
    return [ordered]@{
        Type='Snapshot'; Step=$Step; TimeUtc=[DateTimeOffset]::UtcNow.ToString('o')
        A=(Own-State $script:DummyA 'A' $fg)
        B=(Own-State $script:DummyB 'B' $fg)
        ForegroundControl=($fg -eq $script:WindowControl.Handle)
        TaskbarState=[HoekQa.ReadOnlyDesktop]::TaskbarState()
        WallpaperFingerprint=[HoekQa.ReadOnlyDesktop]::WallpaperFingerprint()
    }
}
function Compare-Restore($Now,$Base) {
    if ($null -eq $Base) { return [ordered]@{Status='NotMeasured';Reason='No baseline'} }
    $detail=[ordered]@{}
    foreach ($name in 'A','B') {
        $equal=$true
        foreach ($edge in 'Left','Top','Right','Bottom') {
            if ([Math]::Abs([long]$Now[$name][$edge]-[long]$Base[$name][$edge]) -gt $script:Tolerance) { $equal=$false }
        }
        $detail[$name] = $equal -and ($Now[$name].Visible -eq $Base[$name].Visible) -and ($Now[$name].Minimized -eq $Base[$name].Minimized)
    }
    $detail['TaskbarState'] = ($Now.TaskbarState -eq $Base.TaskbarState)
    $detail['WallpaperFingerprint'] = if ($null -eq $Now.WallpaperFingerprint -or $null -eq $Base.WallpaperFingerprint) { $null } else { ($Now.WallpaperFingerprint -ceq $Base.WallpaperFingerprint) }
    $status = if ($detail.Values -contains $false) {'Fail'} elseif ($detail.Values -contains $null) {'Inconclusive'} else {'Pass'}
    return [ordered]@{Status=$status; Detail=$detail; TolerancePixels=$script:Tolerance}
}
$script:Button.Add_Click({
    if ($script:Steps.SelectedItem -eq 'Baseline' -and $null -ne $script:Baseline) {
        $script:Status.Text='Baseline already captured; restart the harness for a new run.'
        return
    }
    if ($script:Steps.SelectedItem -ne 'Baseline' -and $null -eq $script:Baseline) {
        $script:Status.Text='Capture baseline before starting Hoek.'; return
    }
    $script:Pending=[string]$script:Steps.SelectedItem
    $script:Status.Text="Sampling $($script:Pending) in $($script:Timer.Interval/1000)s. If checking focus, manually focus the expected dummy now."
    $script:Button.Enabled=$false
    $script:Steps.Enabled=$false
    $script:Timer.Start()
})
$script:Timer.Add_Tick({
    $script:Timer.Stop()
    try {
        $snap=Capture-State $script:Pending
        if ($snap.Step -eq 'Baseline') {
            if ($snap.A.Minimized -or $snap.B.Minimized -or -not $snap.A.OnScreen -or -not $snap.B.OnScreen) { throw 'Baseline requires both dummy windows on screen and not minimized.' }
            $script:Baseline=$snap
        }
        if ($snap.Step -eq 'Focus-A' -or $snap.Step -eq 'Focus-B') {
            $snap['Observation']=if ($snap.Step -eq 'Focus-A') {$snap.A.Foreground} else {$snap.B.Foreground}
        } elseif ($snap.Step -eq 'Minimize-A') {
            $snap['Observation']=-not $snap.A.Minimized
        } elseif ($snap.Step -like 'Deactivate-*') {
            $snap['Restore']=Compare-Restore $snap $script:Baseline
        }
        Write-Record $snap
        $result=if ($snap.Contains('Restore')) { $snap.Restore.Status } elseif ($snap.Contains('Observation')) { [string]$snap.Observation } else { 'Recorded' }
        $script:Status.Text="$($snap.Step): $result. Continue according to VM-QA.md."
    } catch {
        $script:Status.Text="Capture failed: $($_.Exception.Message)"
    } finally {
        $script:Button.Enabled=$true
        $script:Steps.Enabled=$true
    }
})
$stream = [IO.File]::Open([IO.Path]::GetFullPath($ReportPath), [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read)
try {
    $script:Writer=[IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false))
    Write-Record ([ordered]@{Type='Header';Schema=1;CapturedUtc=[DateTimeOffset]::UtcNow.ToString('o');Preflight=$pre;Note='Only synthetic window state is observed; no automated hotkeys or Hoek execution. Human validates steps.'})
    $script:DummyA.Show()
    $script:DummyB.Show()
    $script:WindowControl.Show()
    [Windows.Forms.Application]::Run($script:WindowControl)
} finally {
    $script:Timer.Stop(); $script:Timer.Dispose()
    # Close only forms created by this script.
    $script:DummyA.Dispose(); $script:DummyB.Dispose(); $script:WindowControl.Dispose()
    if ($script:Writer) {$script:Writer.Dispose()} else {$stream.Dispose()}
}
Write-Host "QA report saved: $ReportPath"
