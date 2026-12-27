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
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\hoek-session.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Hoek"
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
    ${If} $2 != 0
      System::Call 'kernel32::QueryFullProcessImageNameW(p r2,i 0,w .r3,*i ${NSIS_MAX_STRLEN})i.r4'
      ${If} $4 != 0
      ${AndIf} $3 == "$INSTDIR\${EXE}"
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
      ${EndIf}
      System::Call 'kernel32::CloseHandle(p r2)'
    ${EndIf}
  ${EndIf}
!macroend

!macro STOP_ALL FAIL
 !insertmacro STOP_OWN "HoekLauncherWindow" "hoek-launcher.exe" "launcher" ${FAIL}
 !insertmacro STOP_OWN "HoekPanelWindow" "hoek-panel.exe" "panel" ${FAIL}
 !insertmacro STOP_OWN "HoekControllerWindow" "hoek-session.exe" "session" ${FAIL}
 !insertmacro STOP_OWN "HoekControllerWindow" "hoek-wm.exe" "wm" ${FAIL}
!macroend

Section "Hoek (required)" Main
 SectionIn RO
 StrCpy $WasWM 0
 StrCpy $WasPanel 0
 !insertmacro STOP_ALL StopFailed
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
 CreateShortcut "$SMPROGRAMS\Hoek\Start Hoek.lnk" "$INSTDIR\hoek-session.exe"
 CreateShortcut "$SMPROGRAMS\Hoek\Deactivate Hoek.lnk" "$INSTDIR\hoek-session.exe" "--deactivate"
 CreateShortcut "$SMPROGRAMS\Hoek\Update Hoek.lnk" "$INSTDIR\hoek-update.exe"
 CreateShortcut "$SMPROGRAMS\Hoek\Uninstall Hoek.lnk" "$INSTDIR\Uninstall.exe"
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
  MessageBox MB_OK|MB_ICONSTOP "Hoek did not stop. Close it normally and retry setup." /SD IDOK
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
 !insertmacro STOP_ALL UnStopFailed
 Delete "$SMSTARTUP\Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Start Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Deactivate Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Update Hoek.lnk"
 Delete "$SMPROGRAMS\Hoek\Uninstall Hoek.lnk"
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
 RMDir "$INSTDIR\docs"
 Delete "$INSTDIR\wallpapers\graphite.jpg"
 Delete "$INSTDIR\wallpapers\amber.jpg"
 Delete "$INSTDIR\wallpapers\monolith.jpg"
 RMDir "$INSTDIR\wallpapers"
 Delete "$INSTDIR\Uninstall.exe"
 RMDir "$INSTDIR"
 Goto UnDone
 UnStopFailed:
  MessageBox MB_OK|MB_ICONSTOP "Hoek did not stop. Close it normally and retry uninstall." /SD IDOK
  Abort
 UnDone:
SectionEnd
