<#
.SYNOPSIS
Optional visible disposable-VM test stimulus for a deterministic hotkey conflict.
.DESCRIPTION
Registers exactly one ordinary test chord, Win+Ctrl+Shift+F11, while its own
visible fixture window exists. Never observes/logs/input-injects keys, never
hooks the keyboard, never conflicts intentionally with security chords. Do
not press the chord: use Hoek's inactive --check-hotkeys probe / configured
activation to observe registration error. Normal close unregisters it; process
exit also releases RegisterHotKey. Not a production utility.
#>
[CmdletBinding()]
param([Parameter(Mandatory=$true)][switch] $DisposableVm)
$ErrorActionPreference='Stop'
if(-not $DisposableVm -or $env:OS -ne 'Windows_NT'){
    throw 'Only use in an authorized disposable Windows QA VM.'
}
if([Threading.Thread]::CurrentThread.GetApartmentState() -ne 'STA'){
    throw 'Start Windows PowerShell with -NoProfile -STA; no execution policy bypass.'
}
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
$code=@'
using System;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace HoekHotkeyQa {
    static class Native {
        [DllImport("user32.dll",SetLastError=true)]
        [return:MarshalAs(UnmanagedType.Bool)]
        internal static extern bool RegisterHotKey(IntPtr hwnd,int id,uint modifiers,uint vk);
        [DllImport("user32.dll",SetLastError=true)]
        [return:MarshalAs(UnmanagedType.Bool)]
        internal static extern bool UnregisterHotKey(IntPtr hwnd,int id);
    }
    public static class Fixture {
        public static int Hold() {
            const int id=37;
            const uint modifiers=0x4000|0x8|0x2|0x4; // NOREPEAT, Win, Ctrl, Shift
            const uint vk=0x7A; // F11; F12 is debugger-reserved, not used
            bool held=false;
            bool registered=false;
            int error=0;
            IntPtr owned=IntPtr.Zero;
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            using(var form=new Form()){
                form.Text="Hoek QA - one temporary hotkey";
                form.StartPosition=FormStartPosition.CenterScreen;
                form.Size=new Size(420,180);
                var label=new Label();
                label.AutoSize=true;
                label.Location=new Point(16,16);
                label.Text="Fixture reserves Win+Ctrl+Shift+F11 only.\nDo not press it. Close this window to release.";
                form.Controls.Add(label);
                form.Shown+=delegate {
                    owned=form.Handle;
                    held=Native.RegisterHotKey(owned,id,modifiers,vk);
                    if(!held){error=Marshal.GetLastWin32Error();if(error==0)error=-1;form.Close();return;}
                    registered=true;
                    Console.WriteLine("Synthetic fixture reservation active.");
                };
                form.FormClosing+=delegate {
                    if(held){
                        if(!Native.UnregisterHotKey(owned,id)){
                            error=Marshal.GetLastWin32Error();if(error==0)error=-1;
                        }else{held=false;}
                    }
                };
                // No custom WndProc, WM_HOTKEY handling or key telemetry.
                Application.Run(form);
                if(held){
                    // The owning HWND may already be gone. Windows also
                    // releases registrations when the owning thread exits.
                    Native.UnregisterHotKey(owned,id);
                }
            }
            return !registered&&error==0 ? -1 : error;
        }
    }
}
'@
if(-not ('HoekHotkeyQa.Fixture' -as [type])){
    Add-Type -TypeDefinition $code -Language CSharp -ReferencedAssemblies @('System.Windows.Forms.dll','System.Drawing.dll')
}
Write-Host 'Holding only Win+Ctrl+Shift+F11 in the disposable fixture, if Windows permits.'
$result=[HoekHotkeyQa.Fixture]::Hold()
if($result -ne 0){
    Write-Host "BLOCKED: fixture registration or release returned Win32 error $result. Do not retry with security chords."
    exit 2
}
Write-Host 'Fixture closed; temporary standard registration released.'
exit 0
