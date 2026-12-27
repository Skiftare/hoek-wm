<#
.SYNOPSIS
Creates ONE visible dummy window for the Hoek disposable-VM GUI QA protocol.
.DESCRIPTION
Source-only fixture, not a production tool. Launch separate PowerShell processes
for A, B, C, Pinned, Min. Queries ONLY this form's HWND through documented
read-only Win32 and IVirtualDesktopManager APIs. Nothing reads, sends, or records
keyboard input, screen contents, other applications, or user files. No system
settings are changed. Logs are local and unique; there is no network access.
This script requires an interactive Windows smoke test before qualification.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)]
    [switch] $DisposableVm,
    [Parameter(Mandatory=$true)]
    [ValidatePattern('^[A-Za-z0-9_-]{1,24}$')]
    [string] $Label,
    [ValidateRange(-30000,30000)]
    [int] $X = 100,
    [ValidateRange(-30000,30000)]
    [int] $Y = 120
)

$ErrorActionPreference = 'Stop'
if (-not $DisposableVm) { throw 'Use this fixture only in a disposable Windows QA VM.' }
if ($env:OS -ne 'Windows_NT') { throw 'Windows desktop required.' }
if ([System.Threading.Thread]::CurrentThread.GetApartmentState() -ne 'STA') {
    throw 'Start Windows PowerShell with -NoProfile -STA; no execution policy bypass.'
}
Add-Type -AssemblyName System.Windows.Forms,System.Drawing

$code = @'
using System;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Diagnostics;
using System.Windows.Forms;

namespace HoekNativeQa {
    // Official public membership API, read-only methods only. Never invoke
    // MoveWindowToDesktop, private Explorer interfaces, or a foreign HWND.
    [ComImport, Guid("a5cd92ff-29be-454c-8d04-d82879fb3f1b")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IDesktopMembership {
        [PreserveSig] int IsWindowOnCurrentVirtualDesktop(
            IntPtr hwnd, [MarshalAs(UnmanagedType.Bool)] out bool current);
        [PreserveSig] int GetWindowDesktopId(IntPtr hwnd, out Guid id);
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Pt { public int x,y; }
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int left,top,right,bottom; }
    [StructLayout(LayoutKind.Sequential)]
    struct Placement {
        public uint length,flags,showCmd;
        public Pt ptMinPosition,ptMaxPosition;
        public Rect rcNormalPosition;
    }
    static class Native {
        [DllImport("user32.dll", SetLastError=true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool GetWindowPlacement(IntPtr hwnd, ref Placement placement);
        [DllImport("user32.dll", SetLastError=true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
        [DllImport("user32.dll")]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool IsIconic(IntPtr hwnd);
        [DllImport("user32.dll")]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool IsWindowVisible(IntPtr hwnd);
        [DllImport("dwmapi.dll")]
        public static extern int DwmGetWindowAttribute(IntPtr hwnd,uint attribute,out uint value,uint size);
        public const uint DWMWA_CLOAKED=14;
    }
    sealed class Fixture : Form {
        readonly StreamWriter log;
        readonly Timer timer;
        readonly string label;
        readonly int pid=Process.GetCurrentProcess().Id;
        IDesktopMembership membership;
        string last="";
        int membershipInitHResult=0;
        bool started;
        bool closing;

        public Fixture(string name,int x,int y,StreamWriter writer) {
            label=name;
            log=writer;
            Text="Hoek QA - "+name;
            StartPosition=FormStartPosition.Manual;
            Location=new Point(x,y);
            Size=new Size(420,280);
            MinimumSize=new Size(220,160);

            var heading=new Label();
            heading.Text="Synthetic QA window "+name;
            heading.Font=new Font(FontFamily.GenericSansSerif,16,FontStyle.Bold);
            heading.AutoSize=true;
            heading.Location=new Point(16,16);

            var info=new Label();
            info.Text="Move, minimize, pin or switch this test window manually.\nThis box is for synthetic typing only; text is never logged.";
            info.AutoSize=true;
            info.Location=new Point(16,60);

            var input=new TextBox();
            input.Location=new Point(16,110);
            input.Width=330;
            input.Anchor=AnchorStyles.Left|AnchorStyles.Right|AnchorStyles.Top;

            var snap=new Button();
            snap.Text="Record own state";
            snap.AutoSize=true;
            snap.Location=new Point(16,145);
            snap.Click+=delegate { Capture("manual",true); };
            Controls.Add(heading); Controls.Add(info);
            Controls.Add(input); Controls.Add(snap);

            // The one fixture's own HWND is sampled at 4 Hz in the lab only.
            // Size/move events also record state (including iconic transitions).
            timer=new Timer();
            timer.Interval=250;
            timer.Tick+=delegate { Capture("sample",false); };
            Shown+=delegate {
                try {
                    var type=Type.GetTypeFromCLSID(new Guid("aa509086-5ca9-4c25-8f95-589d3c07b48a"));
                    membership=(IDesktopMembership)Activator.CreateInstance(type);
                } catch(Exception e) { membershipInitHResult=Marshal.GetHRForException(e); }
                started=true;
                Capture("shown",true);
                timer.Start();
            };
            Resize+=delegate { Capture("resize",false); };
            LocationChanged+=delegate { Capture("move",false); };
            VisibleChanged+=delegate { Capture("visible",false); };
            FormClosing+=delegate {
                if(started && !closing)Capture("closing",true);
                closing=true;
                timer.Stop();
            };
        }

        static string Number(int n){return n.ToString(CultureInfo.InvariantCulture);}
        static string Number(uint n){return n.ToString(CultureInfo.InvariantCulture);}
        static string Boolean(bool v){return v ? "1" : "0";}
        static string HResult(int n){return "0x"+unchecked((uint)n).ToString("X8",CultureInfo.InvariantCulture);}
        static string RectFields(Rect r) {
            return Number(r.left)+","+Number(r.top)+","+Number(r.right)+","+Number(r.bottom);
        }
        void Capture(string reason,bool force) {
            if(!started || closing || !IsHandleCreated)return;
            IntPtr hwnd=Handle; // OWN WINDOW ONLY. No enumeration or foreground query.
            var placement=new Placement();
            placement.length=(uint)Marshal.SizeOf(typeof(Placement));
            bool placementOk=Native.GetWindowPlacement(hwnd,ref placement);
            Rect screen;
            bool rectOk=Native.GetWindowRect(hwnd,out screen);
            uint cloaked=0;
            int cloakResult=Native.DwmGetWindowAttribute(hwnd,Native.DWMWA_CLOAKED,out cloaked,4);
            Guid desktop=Guid.Empty;
            bool isCurrent=false;
            int idResult=membershipInitHResult,currentResult=membershipInitHResult;
            if(membership!=null) {
                try { idResult=membership.GetWindowDesktopId(hwnd,out desktop); }
                catch(Exception e){idResult=Marshal.GetHRForException(e);}
                try { currentResult=membership.IsWindowOnCurrentVirtualDesktop(hwnd,out isCurrent); }
                catch(Exception e){currentResult=Marshal.GetHRForException(e);}
            }
            // Failed reads are explicitly empty, not misleading zero geometry or
            // false membership. HRESULTs retained as hex for reproducible QA.
            string state=String.Join(",",new string[] {
                label, Number(pid), "0x"+hwnd.ToInt64().ToString("X",CultureInfo.InvariantCulture),
                Boolean(placementOk), placementOk ? Number(placement.showCmd) : "",
                placementOk ? RectFields(placement.rcNormalPosition) : ",,,",
                Boolean(rectOk), rectOk ? RectFields(screen) : ",,,",
                Boolean(Native.IsIconic(hwnd)), Boolean(Native.IsWindowVisible(hwnd)),
                HResult(cloakResult), cloakResult>=0 ? Number(cloaked) : "",
                HResult(idResult), membership!=null && idResult>=0 ? desktop.ToString("D") : "",
                HResult(currentResult), membership!=null && currentResult>=0 ? Boolean(isCurrent) : ""
            });
            if(force || state!=last) {
                log.WriteLine(DateTime.UtcNow.ToString("O",CultureInfo.InvariantCulture)+","+reason+","+state);
                last=state;
            }
        }
        protected override void Dispose(bool disposing) {
            if(disposing) {
                timer.Stop();
                timer.Dispose();
                if(membership!=null) {
                    try { Marshal.ReleaseComObject(membership); } catch { }
                    membership=null;
                }
            }
            base.Dispose(disposing);
        }
    }

    public static class Run {
        public static void Open(string label,int x,int y,string logPath) {
            // CreateNew prevents overwriting even with an unexpectedly reused name.
            using (var stream=new FileStream(logPath,FileMode.CreateNew,FileAccess.Write,FileShare.Read))
            using (var writer=new StreamWriter(stream)) {
                writer.AutoFlush=true;
                writer.WriteLine("utc,reason,label,pid,hwnd,placement_ok,show_cmd,normal_left,normal_top,normal_right,normal_bottom,rect_ok,screen_left,screen_top,screen_right,screen_bottom,iconic,visible,cloak_hresult,cloak_flags,desktop_hresult,desktop_guid,current_hresult,on_current");
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                using(var fixture=new Fixture(label,x,y,writer)) Application.Run(fixture);
            }
        }
    }
}
'@

if (-not ('HoekNativeQa.Run' -as [type])) {
    Add-Type -TypeDefinition $code -Language CSharp -ReferencedAssemblies @('System.Windows.Forms.dll','System.Drawing.dll')
}
$dir = Join-Path ([System.IO.Path]::GetTempPath()) 'Hoek-native-qa'
[void][System.IO.Directory]::CreateDirectory($dir)
$unique = [Guid]::NewGuid().ToString('N')
$logPath = Join-Path $dir ($Label + '-' + $PID + '-' + $unique + '.csv')
Write-Host "Synthetic window $Label reports only its own state to $logPath"
[HoekNativeQa.Run]::Open($Label,$X,$Y,$logPath)
Write-Host "Closed fixture. Local log: $logPath"
