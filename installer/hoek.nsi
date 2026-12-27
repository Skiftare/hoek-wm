; 0.3.0 source-only: unconditional authoring blocker, no macro/command-line override.
!error "Hoek 0.3.0 source-only: setup, portable packaging and servicing are blocked until the maintenance coordinator and rollback are validated."

; Prior NSIS authoring retained below as a design reference, not a runnable setup.
Unicode true
RequestExecutionLevel user
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"
!include "Sections.nsh"
!include "WordFunc.nsh"
Name "Hoek ${VERSION}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Hoek"
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Hoek"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "Hoek per-user setup"
VIAddVersionKey "LegalCopyright" "Hoek contributors"
ShowInstDetails show
ShowUninstDetails show
Var WasWM
Var WasPanel
Var PriorLocation
Var PriorVersion
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\hoek-launcher.exe"
!define MUI_FINISHPAGE_RUN_PARAMETERS "--hub"
!define MUI_FINISHPAGE_RUN_TEXT "Open Hoek"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\HoekWM"
InstallDirRegKey HKCU "${UNKEY}" "InstallLocation"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Use absolute staging directory once; File commands below have portable basenames.
!cd "${STAGE}"

; Match exact installed executable path before asking it to exit. Never kill processes by name.
!macro STOP_OWN CLASS EXE FLAG FAIL
  FindWindow $0 "${CLASS}"
  ${If} $0 != 0
    System::Call 'user32::GetWindowThreadProcessId(p r0,*i .r1)'
    System::Call 'kernel32::OpenProcess(i 0x101000,i 0,i r1)p.r2'
    ${If} $2 == 0
      Goto ${FAIL}
    ${EndIf}
    ${If} $2 != 0
      System::Call 'kernel32::QueryFullProcessImageNameW(p r2,i 0,w .r3,*i ${NSIS_MAX_STRLEN})i.r4'
      ${If} $4 == 0
        System::Call 'kernel32::CloseHandle(p r2)'
        Goto ${FAIL}
      ${EndIf}
      ${If} $3 == "$INSTDIR\${EXE}"
        ${If} "${FLAG}" == "wm"
          StrCpy $WasWM 1
        ${ElseIf} "${FLAG}" == "session"
          StrCpy $WasWM 2
        ${ElseIf} "${FLAG}" == "panel"
          StrCpy $WasPanel 1
        ${EndIf}
        System::Call 'user32::PostMessageW(p r0,i 16,p 0,p 0)i.r4'
        System::Call 'kernel32::WaitForSingleObject(p r2,i 8000)i.r4'
        ${If} $4 != 0
          System::Call 'kernel32::CloseHandle(p r2)'
          Goto ${FAIL}
        ${EndIf}
        ; Restoration failures exit nonzero. Do not remove needed recovery assets.
        System::Call 'kernel32::GetExitCodeProcess(p r2,*i .r5)i.r4'
        ${If} $4 == 0
        ${OrIf} $5 != 0
          System::Call 'kernel32::CloseHandle(p r2)'
          Goto ${FAIL}
        ${EndIf}
      ${EndIf}
      System::Call 'kernel32::CloseHandle(p r2)'
    ${EndIf}
  ${EndIf}
!macroend

!macro STOP_ALL FAIL
 !insertmacro STOP_OWN "HoekLauncherWindow" "hoek-launcher.exe" "launcher" ${FAIL}
 !insertmacro STOP_OWN "HoekControlHubWindow" "hoek-launcher.exe" "launcher" ${FAIL}
 !insertmacro STOP_OWN "HoekPanelWindow" "hoek-panel.exe" "panel" ${FAIL}
 !insertmacro STOP_OWN "HoekControllerWindow" "hoek-session.exe" "session" ${FAIL}
 !insertmacro STOP_OWN "HoekControllerWindow" "hoek-wm.exe" "wm" ${FAIL}
!macroend

; Never execute arbitrary files in an unknown directory or replace the registered
; installation at another path. Fresh install must not contain prior Hoek EXEs.
!macro CHECK_PRIOR FAIL
  ReadRegStr $PriorLocation HKCU "${UNKEY}" "InstallLocation"
  ReadRegStr $PriorVersion HKCU "${UNKEY}" "DisplayVersion"
  ${If} $PriorLocation == ""
    ${If} $PriorVersion != ""
    ${OrIf} ${FileExists} "$INSTDIR\hoek-session.exe"
    ${OrIf} ${FileExists} "$INSTDIR\hoek-wm.exe"
    ${OrIf} ${FileExists} "$INSTDIR\hoek-launcher.exe"
    ${OrIf} ${FileExists} "$INSTDIR\hoek-panel.exe"
    ${OrIf} ${FileExists} "$INSTDIR\hoek-update.exe"
    ${OrIf} ${FileExists} "$INSTDIR\Uninstall.exe"
      Goto ${FAIL}
    ${EndIf}
  ${Else}
    ${If} $PriorVersion == ""
    ${OrIf} $PriorLocation != "$INSTDIR"
      Goto ${FAIL}
    ${EndIf}
    ${IfNot} ${FileExists} "$INSTDIR\hoek-session.exe"
      Goto ${FAIL}
    ${EndIf}
  ${EndIf}
!macroend

; STOP_ALL first verifies the controlled processes exited without recovery errors.
; On journal-capable releases, even when no controller was running (e.g. crash),
; explicitly recover the prior local installation before any bundled assets are touched.
!macro RECOVER_PRIOR FAIL
  ${If} $PriorLocation != ""
    ${If} $PriorVersion == "0.1.0"
      ; Legacy 0.1.0 supports only --quit, which fails when already inactive.
      ; Its own WM_CLOSE + successful exit is its supported shutdown path.
      ; It has no persistent journal/recovery CLI.
      DetailPrint "Legacy 0.1.0: verified controller exit; no recovery CLI."
    ${Else}
      ${If} $PriorVersion == "0.1.1"
      ${OrIf} $PriorVersion == "0.1.2"
        ClearErrors
        ExecWait '"$INSTDIR\hoek-session.exe" --deactivate' $0
        ${If} ${Errors}
        ${OrIf} $0 != 0
          Goto ${FAIL}
        ${EndIf}
      ${Else}
        ${VersionCompare} "$PriorVersion" "0.1.3" $1
        ${If} $1 == 2
          Goto ${FAIL}
        ${EndIf}
        ClearErrors
        ExecWait '"$INSTDIR\hoek-session.exe" --deactivate' $0
        ${If} ${Errors}
        ${OrIf} $0 != 0
          Goto ${FAIL}
        ${EndIf}
        ClearErrors
        ExecWait '"$INSTDIR\hoek-session.exe" --recover' $0
        ${If} ${Errors}
        ${OrIf} $0 != 0
          Goto ${FAIL}
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

Section "Hoek (required)" Main
 SectionIn RO
 StrCpy $WasWM 0
 StrCpy $WasPanel 0
 !insertmacro CHECK_PRIOR StopFailed
 !insertmacro STOP_ALL StopFailed
 !insertmacro RECOVER_PRIOR StopFailed
 SetOutPath "$INSTDIR"
 File "hoek-wm.exe"
 File "hoek-session.exe"
 File "hoek-panel.exe"
 File "hoek-launcher.exe"
 File "hoek-update.exe"
 File "hoek.example.toml"
 File "README.md"
 File "ARCHITECTURE.md"
 SetOutPath "$INSTDIR\docs"
 !cd "docs"
 File "VALIDATION.md"
 File "RELEASES.md"
 File "COMPATIBILITY.md"
 File "NATIVE_DESKTOPS.md"
 File "DEPENDENCIES.md"
 !cd ".."
 SetOutPath "$INSTDIR\wallpapers"
 !cd "wallpapers"
 File "graphite.jpg"
 File "amber.jpg"
 File "monolith.jpg"
 !cd ".."
!ifdef SIGNED_FEED
 ; Trust bootstrap only. Never overwrite an existing user trust anchor.
 SetOutPath "$LOCALAPPDATA\Hoek"
 SetOverwrite off
 File "/oname=update.conf" "update.example.conf"
 SetOverwrite on
!endif
 SetOutPath "$INSTDIR"
 WriteUninstaller "$INSTDIR\Uninstall.exe"
 WriteRegStr HKCU "${UNKEY}" "DisplayName" "Hoek"
 WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
 WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
 WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
 WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
 WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
 CreateDirectory "$SMPROGRAMS\Hoek"
 ; Migrate only known legacy shortcuts within Hoek's own Start menu folder.
 Delete "$SMPROGRAMS\Hoek\Start Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Deactivate Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Update Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Uninstall Hoek.lnk"
 CreateShortcut "$SMPROGRAMS\Hoek\Hoek.lnk" "$INSTDIR\hoek-launcher.exe" "--hub"
 ${If} $WasWM == 2
   Exec '"$INSTDIR\hoek-session.exe"'
 ${Else}
   ${If} $WasWM == 1
     Exec '"$INSTDIR\hoek-wm.exe"'
   ${EndIf}
   ${If} $WasPanel == 1
     Exec '"$INSTDIR\hoek-panel.exe"'
   ${EndIf}
 ${EndIf}
 Goto Done
 StopFailed:
  MessageBox MB_OK|MB_ICONSTOP "Hoek could not verify safe shutdown/recovery or the registered installation location. No package files were replaced. Close Hoek normally; in the existing install directory run hoek-session.exe --deactivate (legacy 0.1.0: --quit) and, if supported, --recover. Resolve any errors before retrying setup." /SD IDOK
  SetErrorLevel 1
  Abort
 Done:
SectionEnd
Section /o "Start Hoek when I sign in" Startup
 CreateShortcut "$SMSTARTUP\Hoek.lnk" "$INSTDIR\hoek-session.exe"
SectionEnd
Function .onInit
 ${IfNot} ${RunningX64}
   MessageBox MB_OK|MB_ICONSTOP "64-bit Windows 10 or later is required." /SD IDOK
   Abort
 ${EndIf}
 ${IfNot} ${AtLeastWin10}
   MessageBox MB_OK|MB_ICONSTOP "Windows 10 or later is required." /SD IDOK
   Abort
 ${EndIf}
 SetShellVarContext current
 SetRegView 64
 ReadRegStr $0 HKCU "${UNKEY}" "DisplayVersion"
 ${If} $0 != ""
   ${VersionCompare} "$0" "${VERSION}" $1
   ${If} $1 == 1
     MessageBox MB_OK|MB_ICONSTOP "A newer Hoek is installed. This setup will not downgrade it." /SD IDOK
     Abort
   ${EndIf}
 ${EndIf}
 ${If} ${FileExists} "$SMSTARTUP\Hoek.lnk"
   !insertmacro SelectSection ${Startup}
 ${EndIf}
FunctionEnd
Function .onInstSuccess
 ${IfNot} ${SectionIsSelected} ${Startup}
   Delete "$SMSTARTUP\Hoek.lnk"
 ${EndIf}
FunctionEnd
Section "Uninstall"
 SetShellVarContext current
 SetRegView 64
 !insertmacro CHECK_PRIOR UnStopFailed
 !insertmacro STOP_ALL UnStopFailed
 !insertmacro RECOVER_PRIOR UnStopFailed
 Delete "$SMSTARTUP\Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Start Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Deactivate Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Update Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Uninstall Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Hoek.lnk"
 RMDir "$SMPROGRAMS\Hoek"
 DeleteRegKey HKCU "${UNKEY}"
 Delete "$INSTDIR\hoek-wm.exe"
 Delete "$INSTDIR\hoek-session.exe"
 Delete "$INSTDIR\hoek-panel.exe"
 Delete "$INSTDIR\hoek-launcher.exe"
 Delete "$INSTDIR\hoek-update.exe"
 Delete "$INSTDIR\hoek.example.toml"
 Delete "$INSTDIR\README.md"
 Delete "$INSTDIR\ARCHITECTURE.md"
 Delete "$INSTDIR\docs\VALIDATION.md"
 Delete "$INSTDIR\docs\RELEASES.md"
 Delete "$INSTDIR\docs\COMPATIBILITY.md"
 Delete "$INSTDIR\docs\NATIVE_DESKTOPS.md"
 Delete "$INSTDIR\docs\DEPENDENCIES.md"
 RMDir "$INSTDIR\docs"
 Delete "$INSTDIR\wallpapers\graphite.jpg"
 Delete "$INSTDIR\wallpapers\amber.jpg"
 Delete "$INSTDIR\wallpapers\monolith.jpg"
 RMDir "$INSTDIR\wallpapers"
 Delete "$INSTDIR\Uninstall.exe"
 RMDir "$INSTDIR"
 Goto UnDone
 UnStopFailed:
  MessageBox MB_OK|MB_ICONSTOP "Hoek could not verify safe shutdown/recovery or the registered installation location. Recovery files were not removed. Close Hoek normally; in the existing install directory run hoek-session.exe --deactivate (legacy 0.1.0: --quit) and, if supported, --recover. Resolve any errors before retrying uninstall." /SD IDOK
  SetErrorLevel 1
  Abort
 UnDone:
SectionEnd
