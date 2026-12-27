<#
.SYNOPSIS
One-shot, read-only monitor/work-area evidence for disposable Windows QA.
.DESCRIPTION
Source-only fixture. Queries public GDI monitor geometry and ABM_GETSTATE
(native taskbar auto-hide bit); no HWNDs, device names, input, screenshots,
window contents, AppBar registration or system setting changes. The temporary
thread DPI context is local to this process and restored. A stable comparison
does NOT prove all Hoek behavior; see docs/DAILY_DRIVER_ACCEPTANCE.md.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)]
    [switch] $DisposableVm,
    [ValidatePattern('^[A-Za-z0-9_-]{1,24}$')]
    [string] $Label = 'workarea',
    [ValidateSet('Snapshot','Restored','ReservedBottom','ReservedTop')]
    [string] $Expectation = 'Snapshot',
    [ValidateSet('all','primary')]
    [string] $Coverage = 'all',
    [ValidatePattern('^[A-Za-z0-9_-]{1,24}-[a-fA-F0-9]{32}\.workarea\.json$')]
    [string] $BaselineName
)
$ErrorActionPreference = 'Stop'
if (-not $DisposableVm -or $env:OS -ne 'Windows_NT') {
    throw 'Only use in an authorized disposable Windows QA VM.'
}
if ($Expectation -ne 'Snapshot' -and [string]::IsNullOrWhiteSpace($BaselineName)) {
    throw 'An existing fixture BaselineName is required for comparison.'
}
if ($Expectation -eq 'Snapshot' -and $BaselineName) {
    throw 'BaselineName is only for a comparison.'
}

$code=@'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace HoekWorkareaQa {
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int left,top,right,bottom; }
    [StructLayout(LayoutKind.Sequential)]
    struct MonitorInfo {
        public uint size;
        public Rect monitor,work;
        public uint flags;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct AppBarData {
        public uint size;
        public IntPtr hwnd;
        public uint callback,edge;
        public Rect rect;
        public IntPtr param;
    }
    [StructLayout(LayoutKind.Sequential)]
    public sealed class Row {
        public int Left,Top,Right,Bottom,WorkLeft,WorkTop,WorkRight,WorkBottom;
        public bool Primary;
        internal string TopologyKey {
            get {
                return String.Format(System.Globalization.CultureInfo.InvariantCulture,
                    "{0},{1},{2},{3},{4}",Left,Top,Right,Bottom,Primary);
            }
        }
        internal string StateKey {
            get {
                return TopologyKey+String.Format(System.Globalization.CultureInfo.InvariantCulture,
                    ",{0},{1},{2},{3}",WorkLeft,WorkTop,WorkRight,WorkBottom);
            }
        }
    }
    public sealed class Snapshot {
        public Row[] Monitors;
        public bool AutoHide;
        internal string StateKey {
            get {
                var parts=new List<string>();
                foreach(Row row in Monitors)parts.Add(row.StateKey);
                return String.Join("|",parts.ToArray())+";"+AutoHide.ToString();
            }
        }
    }
    static class Native {
        [UnmanagedFunctionPointer(CallingConvention.Winapi)]
        [return:MarshalAs(UnmanagedType.Bool)]
        internal delegate bool MonitorProc(IntPtr monitor,IntPtr dc,IntPtr rect,IntPtr data);
        [DllImport("user32.dll",SetLastError=true)]
        [return:MarshalAs(UnmanagedType.Bool)]
        internal static extern bool EnumDisplayMonitors(IntPtr dc,IntPtr clip,MonitorProc proc,IntPtr data);
        [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)]
        [return:MarshalAs(UnmanagedType.Bool)]
        internal static extern bool GetMonitorInfoW(IntPtr monitor,ref MonitorInfo info);
        [DllImport("user32.dll",SetLastError=true)]
        internal static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
        [DllImport("user32.dll")]
        internal static extern IntPtr GetShellWindow();
        [DllImport("shell32.dll")]
        internal static extern UIntPtr SHAppBarMessage(uint message,ref AppBarData data);
        internal const uint ABM_GETSTATE=4;
        internal const ulong ABS_AUTOHIDE=1;
    }
    public static class Probe {
        static Snapshot Once() {
            if(Native.GetShellWindow()==IntPtr.Zero)
                throw new InvalidOperationException("Explorer shell is not available; retry after it settles.");
            var rows=new List<Row>();
            string failure=null;
            Native.MonitorProc callback=delegate(IntPtr monitor,IntPtr dc,IntPtr rc,IntPtr data){
                if(rows.Count>=16){failure="More than 16 monitors; bounded fixture unavailable.";return false;}
                var info=new MonitorInfo();
                info.size=(uint)Marshal.SizeOf(typeof(MonitorInfo));
                if(!Native.GetMonitorInfoW(monitor,ref info)){failure="Monitor info unavailable.";return false;}
                var a=info.monitor;var b=info.work;
                if(a.right<=a.left||a.bottom<=a.top||b.right<=b.left||b.bottom<=b.top||
                   b.left<a.left||b.top<a.top||b.right>a.right||b.bottom>a.bottom){
                    failure="Invalid monitor/work rectangle.";return false;
                }
                rows.Add(new Row{Left=a.left,Top=a.top,Right=a.right,Bottom=a.bottom,
                    WorkLeft=b.left,WorkTop=b.top,WorkRight=b.right,WorkBottom=b.bottom,
                    Primary=(info.flags&1)!=0});
                return true;
            };
            bool enumerated=Native.EnumDisplayMonitors(IntPtr.Zero,IntPtr.Zero,callback,IntPtr.Zero);
            GC.KeepAlive(callback);
            if(!enumerated||failure!=null||rows.Count==0)
                throw new InvalidOperationException(failure??"Monitor enumeration unavailable.");
            rows.Sort(delegate(Row a,Row b){
                int n=a.Left.CompareTo(b.Left);if(n!=0)return n;
                n=a.Top.CompareTo(b.Top);if(n!=0)return n;
                n=a.Right.CompareTo(b.Right);if(n!=0)return n;
                return a.Bottom.CompareTo(b.Bottom);
            });
            int primary=0;
            for(int i=0;i<rows.Count;i++){
                if(rows[i].Primary)primary++;
                if(i>0&&rows[i].Left==rows[i-1].Left&&rows[i].Top==rows[i-1].Top&&
                   rows[i].Right==rows[i-1].Right&&rows[i].Bottom==rows[i-1].Bottom)
                    throw new InvalidOperationException("Overlapping identical monitor bounds; comparison ambiguous.");
            }
            if(primary!=1)throw new InvalidOperationException("Primary monitor identity ambiguous.");
            var appbar=new AppBarData();
            appbar.size=(uint)Marshal.SizeOf(typeof(AppBarData));
            // ABM_GETSTATE is a read-only global query, not ABM_SETSTATE.
            ulong state=Native.SHAppBarMessage(Native.ABM_GETSTATE,ref appbar).ToUInt64();
            if(Native.GetShellWindow()==IntPtr.Zero)
                throw new InvalidOperationException("Explorer changed during observation.");
            return new Snapshot{Monitors=rows.ToArray(),AutoHide=(state&Native.ABS_AUTOHIDE)!=0};
        }
        public static Snapshot Stable() {
            // Physical coordinates in a local per-monitor-v2 thread context.
            // Unsupported/failure is not treated as physical geometry.
            IntPtr previous=Native.SetThreadDpiAwarenessContext(new IntPtr(-4));
            if(previous==IntPtr.Zero)throw new InvalidOperationException("Physical DPI context unavailable.");
            try {
                Snapshot a=Once(),b=Once();
                if(a.StateKey!=b.StateKey)
                    throw new InvalidOperationException("Display/work-area/taskbar state changed during sample.");
                return b;
            } finally {
                if(Native.SetThreadDpiAwarenessContext(previous)==IntPtr.Zero)
                    throw new InvalidOperationException("Failed to restore fixture thread DPI context.");
            }
        }
    }
}
'@
if (-not ('HoekWorkareaQa.Probe' -as [type])) {
    Add-Type -TypeDefinition $code -Language CSharp
}
$dir = Join-Path ([System.IO.Path]::GetTempPath()) 'Hoek-native-qa'
[void][System.IO.Directory]::CreateDirectory($dir)
if ((Get-Item -LiteralPath $dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw 'Fixture log directory is a reparse point.'
}

$sample=[HoekWorkareaQa.Probe]::Stable()
$record=[ordered]@{
    Schema=1
    Utc=[DateTime]::UtcNow.ToString('O')
    Label=$Label
    AutoHide=[bool]$sample.AutoHide
    Monitors=@($sample.Monitors | ForEach-Object {
        [ordered]@{
            Left=$_.Left; Top=$_.Top; Right=$_.Right; Bottom=$_.Bottom
            WorkLeft=$_.WorkLeft; WorkTop=$_.WorkTop; WorkRight=$_.WorkRight; WorkBottom=$_.WorkBottom
            Primary=[bool]$_.Primary
        }
    })
}
$name=$Label+'-'+[Guid]::NewGuid().ToString('N')+'.workarea.json'
$path=Join-Path $dir $name
$bytes=[Text.Encoding]::UTF8.GetBytes(($record | ConvertTo-Json -Depth 5))
$stream=[IO.File]::Open($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
try { $stream.Write($bytes,0,$bytes.Length); $stream.Flush() } finally { $stream.Dispose() }
Write-Host "Local read-only work-area evidence: $name"
if($Expectation -eq 'Snapshot'){exit 0}

$baselinePath=Join-Path $dir $BaselineName
$item=Get-Item -LiteralPath $baselinePath -Force
if($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
   $item.Length -le 0 -or $item.Length -gt 65536){
    throw 'Invalid fixture baseline file.'
}
$base=Get-Content -LiteralPath $baselinePath -Raw | ConvertFrom-Json
if($base.Schema -ne 1 -or $base.Monitors.Count -lt 1 -or $base.Monitors.Count -gt 16 -or
   $null -eq $base.AutoHide -or $base.AutoHide -isnot [bool]){
    throw 'Invalid fixture baseline schema.'
}
foreach($b in $base.Monitors){
    foreach($key in @('Left','Top','Right','Bottom','WorkLeft','WorkTop','WorkRight','WorkBottom')){
        if($null -eq $b.$key -or ($b.$key -isnot [int] -and $b.$key -isnot [long]) -or
           [long]$b.$key -lt [int]::MinValue -or [long]$b.$key -gt [int]::MaxValue){
            throw 'Invalid fixture baseline geometry.'
        }
    }
    if($b.Primary -isnot [bool] -or $b.Right -le $b.Left -or $b.Bottom -le $b.Top -or
       $b.WorkRight -le $b.WorkLeft -or $b.WorkBottom -le $b.WorkTop -or
       $b.WorkLeft -lt $b.Left -or $b.WorkTop -lt $b.Top -or
       $b.WorkRight -gt $b.Right -or $b.WorkBottom -gt $b.Bottom){
        throw 'Invalid fixture baseline work area.'
    }
}
if($base.Monitors.Count -ne $record.Monitors.Count){
    Write-Host 'BLOCKED: monitor topology differs; return to baseline topology before comparison.'
    exit 2
}
$keys=@('Left','Top','Right','Bottom','Primary')
for($i=0;$i -lt $base.Monitors.Count;$i++){
    foreach($key in $keys){
        if($base.Monitors[$i].$key -ne $record.Monitors[$i][$key]){
            Write-Host 'BLOCKED: monitor topology differs; return to baseline topology before comparison.'
            exit 2
        }
    }
}
$errors=New-Object 'System.Collections.Generic.List[string]'
if($base.AutoHide -ne $record.AutoHide){
    $errors.Add('Native taskbar auto-hide bit differs from the baseline.')
}
$workKeys=@('WorkLeft','WorkTop','WorkRight','WorkBottom')
for($i=0;$i -lt $base.Monitors.Count;$i++){
    $b=$base.Monitors[$i];$n=$record.Monitors[$i]
    $reserved=($Expectation -ne 'Restored') -and ($Coverage -eq 'all' -or $b.Primary)
    if(-not $reserved){
        foreach($key in $workKeys){
            if($b.$key -ne $n[$key]){$errors.Add("Monitor $($i+1): $key changed.")}
        }
    }else{
        $edge=if($Expectation -eq 'ReservedBottom'){'WorkBottom'}else{'WorkTop'}
        foreach($key in $workKeys){
            if($key -ne $edge -and $b.$key -ne $n[$key]){
                $errors.Add("Monitor $($i+1): unexpected $key change.")
            }
        }
        if(($edge -eq 'WorkBottom' -and $n[$edge] -ge $b.$edge) -or
           ($edge -eq 'WorkTop' -and $n[$edge] -le $b.$edge)){
            $errors.Add("Monitor $($i+1): no additional inward reservation at expected edge.")
        }
    }
}
if($errors.Count){
    Write-Host 'FAIL: work-area / auto-hide comparison.'
    $errors | ForEach-Object { Write-Host "  $_" }
    exit 1
}
Write-Host "PASS: $Expectation work-area/auto-hide assertions only. Manual panel, desktop, process and restoration checks still required."
exit 0
