; 3zT Rig NSIS installer
; Produces a per-machine installer that:
;   - Installs 3zt-rig.exe + 3zt-rig-video.exe + 3zt-rig-capture.exe +
;     3zt-rig-service.exe +
;     3zt-rig-fps.exe (frame-rate service) + PawnIO driver
;   - Registers the sensor service (LocalSystem, auto-start)
;   - Creates Start Menu shortcut and uninstaller
;
; Build command (from repo root, after cargo build --release):
;   makensis /DVERSION=1.25.0 build\installer.nsi
;
; Required files relative to repo root:
;   target\release\3zt-rig.exe
;   target\release\3zt-rig-video.exe
;   target\release\3zt-rig-capture.exe
;   sensor-sidecar\bin\Release\net10.0-windows\win-x64\publish\3zt-rig-service.exe
;   build\pawnio\PawnIO_setup.exe  (official setup, pinned by PAWNIO_SETUP_SHA256)
;   assets\icon.ico
;   CHANGELOG.md
;   target\THIRD-PARTY-NOTICES.txt  (licences of what the app includes; written by cargo xtask build, #649)

Unicode True
SetCompressor /SOLID lzma

; Change working directory to repo root so all paths are relative to it.
!cd ..

!ifndef VERSION
  !define VERSION "0.0.0"
!endif

; PawnIO 2.2.0 — https://github.com/namazso/PawnIO.Setup/releases/tag/2.2.0
; Fail the build if the bundled setup is not exactly that release.
!define PAWNIO_SETUP_SHA256 "1F519A22E47187F70A1379A48CA604981C4FCF694F4E65B734AAA74A9FBA3032"
!system 'certutil -hashfile build\pawnio\PawnIO_setup.exe SHA256 | findstr /I /X "${PAWNIO_SETUP_SHA256}"' = 0

Name "3zT Rig ${VERSION}"
OutFile "target\release\3zT-Rig_${VERSION}_x64-setup.exe"
; No directory page: the LocalSystem service runs from here, so it stays
; under Program Files, which only administrators can write to. A folder of
; the user's choosing could leave the service replaceable by any user.
; Earlier installs elsewhere keep their folder via the key below.
InstallDir "$PROGRAMFILES64\3zT Rig"
InstallDirRegKey HKLM "Software\3zT Rig" "InstallDir"
RequestExecutionLevel admin

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

; StdUtils 1.14 (LGPL 2.1, the DLL verbatim — see LGPL_CLARIFICATION.txt),
; for ExecShellAsUser (#416). Fail the build if the DLL is not exactly that one.
!define STDUTILS_DLL_SHA256 "B72E9013A6204E9F01076DC38DABBF30870D44DFC66962ADBF73619D4331601E"
!system 'certutil -hashfile build\nsis-plugins\StdUtils\StdUtils.dll SHA256 | findstr /I /X "${STDUTILS_DLL_SHA256}"' = 0
!addplugindir "build\nsis-plugins\StdUtils"
!include "build\nsis-plugins\StdUtils\StdUtils.nsh"

Var /GLOBAL AutoUpdate

; Stop the sensor service so its exe can be replaced or deleted (#370). A
; crashing service would be restarted by its own recovery actions within
; seconds and lock the file again, so those are cleared first (install puts
; them back when it re-creates the service); then wait until the process is
; really gone, and force it as a last resort.
!macro StopSensorService
  nsExec::ExecToLog 'cmd /C sc stop 3zt-rig-fps >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc failure 3zt-rig-service reset= 0 actions= "" >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc stop 3zt-rig-service >NUL 2>&1'
  StrCpy $R1 0
  ${Do}
    nsExec::Exec 'cmd /C tasklist /FI "IMAGENAME eq 3zt-rig-service.exe" /NH | find /I "3zt-rig-service.exe" >NUL'
    Pop $R2
    ${If} $R2 != 0
      ${Break}
    ${EndIf}
    IntOp $R1 $R1 + 1
    ${If} $R1 >= 30
      nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig-service.exe >NUL 2>&1'
      Sleep 1000
      ${Break}
    ${EndIf}
    Sleep 500
  ${Loop}
!macroend

!define MUI_ICON "assets\icon.ico"
!define MUI_UNICON "assets\icon.ico"
!define MUI_ABORTWARNING

!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Launch 3zT Rig"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchTztRig

!define MUI_PAGE_CUSTOMFUNCTION_PRE ComponentsPre
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE FinishPre
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Start 3zT Rig as the user at the desktop, not elevated (#416). Exec would
; hand it the installer's token: the account that approved UAC — on a shared
; PC another person, whose settings the app would then use. ExecShellAsUser
; asks the desktop's Explorer to start it, which runs as the signed-in user.
!macro LaunchAsUser ARGS
  ${StdUtils.ExecShellAsUser} $0 "$INSTDIR\3zt-rig.exe" "open" `${ARGS}`
  DetailPrint "Launch 3zT Rig as the desktop user: $0"
  ; "ok", or "fallback" (plain ShellExecute, no shell to ask). Anything else
  ; started nothing — better the app as the installer's user than none.
  ${If} $0 != "ok"
  ${AndIf} $0 != "fallback"
    Exec `"$INSTDIR\3zt-rig.exe" ${ARGS}`
  ${EndIf}
!macroend

Function LaunchTztRig
  !insertmacro LaunchAsUser ""
FunctionEnd

; The Start-menu folder in the current shell context (all or current user).
!macro RemoveStartMenu
  Delete "$SMPROGRAMS\3zT Rig\3zT Rig.lnk"
  Delete "$SMPROGRAMS\3zT Rig\Uninstall 3zT Rig.lnk"
  RMDir  "$SMPROGRAMS\3zT Rig"
!macroend

; ── Pre-install ────────────────────────────────────────────────────────────────
Function .onInit
  ; Detect /autoupdate flag: show progress window but skip wizard pages.
  ${GetOptions} $CMDLINE "/autoupdate" $R0
  ${IfNot} ${Errors}
    StrCpy $AutoUpdate 1
    SetAutoClose true
  ${EndIf}

  ; Stop the running app and sensor service before overwriting files.
  nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig-wallpaper.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig-video.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig-capture.exe >NUL 2>&1'
  !insertmacro StopSensorService
  ; Kill old LHM artefacts from pre-sidecar versions (< 1.20).
  nsExec::ExecToLog 'cmd /C schtasks /End /TN "3zT Rig\LibreHardwareMonitor" >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C schtasks /End /TN "TztRig\LibreHardwareMonitor" >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C schtasks /End /TN "LibreHardwareMonitor" >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM LibreHardwareMonitor.exe >NUL 2>&1'
  Sleep 1000
FunctionEnd

; ── Page skip functions (used when /autoupdate is passed) ──────────────────────
Function ComponentsPre
  ${If} $AutoUpdate == 1
    Abort
  ${EndIf}
FunctionEnd

Function FinishPre
  ${If} $AutoUpdate == 1
    Abort
  ${EndIf}
FunctionEnd

; ── Main section ───────────────────────────────────────────────────────────────
Section "3zT Rig" SecMain
  SectionIn RO

  SetOutPath "$INSTDIR"
  ; Remove old Tauri binary name if upgrading from pre-egui version.
  Delete "$INSTDIR\3zt-rig.exe"
  File "target\release\3zt-rig.exe"
  File "target\release\3zt-rig-video.exe"
  File "target\release\3zt-rig-capture.exe"
  File "target\release\3zt-rig-fps.exe"
  File "sensor-sidecar\bin\Release\net10.0-windows\win-x64\publish\3zt-rig-service.exe"
  ; Native libs that may be emitted alongside the single-file exe depending on
  ; the .NET runtime pack. They are Unix P/Invoke helpers never loaded on
  ; Windows, so /nonfatal keeps the build working whether or not they appear.
  File /nonfatal "sensor-sidecar\bin\Release\net10.0-windows\win-x64\publish\MonoPosixHelper.dll"
  File /nonfatal "sensor-sidecar\bin\Release\net10.0-windows\win-x64\publish\libMonoPosixHelper.dll"
  File "CHANGELOG.md"
  File "target\THIRD-PARTY-NOTICES.txt"

  ; Driver files staged here by versions before the PawnIO setup was bundled.
  RMDir /r "$INSTDIR\pawnio"

  ; ── PawnIO kernel driver ──────────────────────────────────────────────────
  ; The official setup creates the Root\PawnIO device node and the PawnIO
  ; service; `pnputil /add-driver` only staged the driver, so a machine without
  ; another PawnIO consumer never got the service (#205). It also upgrades or
  ; keeps an existing install shared with other tools. Run from the temp
  ; plugins dir — nothing is left in $INSTDIR.
  ; Exit 183 (ERROR_ALREADY_EXISTS) = same version already installed; fine.
  ; The `sc query PawnIO` result below is the real success signal.
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File "build\pawnio\PawnIO_setup.exe"
  nsExec::ExecToStack '"$PLUGINSDIR\PawnIO_setup.exe" -install -silent'
  Pop $R0
  Pop $R1
  DetailPrint "PawnIO install: exit $R0"
  nsExec::ExecToStack '"$SYSDIR\sc.exe" query PawnIO'
  Pop $R2
  Pop $R3
  DetailPrint "PawnIO service query: exit $R2"
  ; PawnIO installs only on Windows 10 1809 (build 17763) or newer; below
  ; that its setup exits 50 and the CPU values stay empty. The app's Status
  ; says so (sensor service, PawnIoProblems, #507); here a line for the log.
  ReadRegStr $R4 HKLM "SOFTWARE\Microsoft\Windows NT\CurrentVersion" "CurrentBuildNumber"
  ${If} $R2 != 0
  ${AndIf} $R4 < 17763
    DetailPrint "PawnIO needs Windows 10 1809 (build 17763) or newer; this is build $R4. CPU temperature and power stay empty."
  ${EndIf}
  SetOutPath "$INSTDIR"

  ; ── Crash dumps for the sensor service (#220) ──────────────────────────────
  ; A native crash (inside a driver call) can't be caught in .NET; Windows
  ; Error Reporting keeps a minidump of it, the newest 3, in a folder the
  ; service locks to administrators (DataDirectory.EnsureDumpFolder) before
  ; Windows writes into it. 64-bit view: WER doesn't read WOW6432Node for a
  ; 64-bit process.
  SetRegView 64
  WriteRegExpandStr HKLM "SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\3zt-rig-service.exe" \
    "DumpFolder" "%ProgramData%\com.3zt.rig\dumps"
  WriteRegDWORD HKLM "SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\3zt-rig-service.exe" \
    "DumpType" 1
  WriteRegDWORD HKLM "SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\3zt-rig-service.exe" \
    "DumpCount" 3
  SetRegView default

  ; ── Remove old service entry, re-create with fresh binary path ────────────
  nsExec::ExecToLog 'cmd /C sc delete 3zt-rig-service >NUL 2>&1'
  Sleep 1000
  ; The path is stored quoted (\" inside the argument): unquoted, a path with
  ; spaces lets Windows try e.g. C:\Program.exe first.
  nsExec::ExecToStack 'cmd /C sc create 3zt-rig-service binPath= "\"$INSTDIR\3zt-rig-service.exe\"" start= auto obj= LocalSystem displayname= "3zT Rig Sensor"'
  Pop $4
  Pop $5
  DetailPrint "Service create: exit $4"
  nsExec::ExecToLog 'cmd /C sc description 3zt-rig-service "Reads hardware sensors for the 3zT Rig dashboard." >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc failure 3zt-rig-service reset= 60 actions= restart/5000/restart/10000/restart/30000 >NUL 2>&1'
  nsExec::ExecToStack 'cmd /C sc start 3zt-rig-service >NUL 2>&1'
  Pop $6
  Pop $7
  DetailPrint "Service start: exit $6"

  ; ── Frame-rate service (the overlay's FPS) ───────────────────────────────
  nsExec::ExecToLog 'cmd /C sc delete 3zt-rig-fps >NUL 2>&1'
  Sleep 500
  nsExec::ExecToLog 'cmd /C sc create 3zt-rig-fps binPath= "\"$INSTDIR\3zt-rig-fps.exe\"" start= auto obj= LocalSystem displayname= "3zT Rig FPS"'
  nsExec::ExecToLog 'cmd /C sc description 3zt-rig-fps "Measures the frame rate of games for the 3zT Rig overlay." >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc failure 3zt-rig-fps reset= 60 actions= restart/5000/restart/10000/restart/30000 >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc start 3zt-rig-fps >NUL 2>&1'

  ; ── Remove old LHM tasks / dirs from pre-sidecar versions ─────────────────
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "3zT Rig\LibreHardwareMonitor" /F >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "TztRig\LibreHardwareMonitor" /F >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "LibreHardwareMonitor" /F >NUL 2>&1'
  RMDir /r "$INSTDIR\lhm"

  ; ── Start with administrator rights without asking each time ────────────
  ExecWait '"$INSTDIR\3zt-rig.exe" --register-task'

  ; ── Registry & shortcuts ─────────────────────────────────────────────────
  WriteRegStr HKLM "Software\3zT Rig" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\3zT Rig" "Version"    "${VERSION}"

  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\3zT Rig" \
    "DisplayName"      "3zT Rig"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\3zT Rig" \
    "DisplayVersion"   "${VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\3zT Rig" \
    "UninstallString"  "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\3zT Rig" \
    "DisplayIcon"      "$INSTDIR\3zt-rig.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\3zT Rig" \
    "Publisher"        "3zT"
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\3zT Rig" \
    "NoModify"         1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\3zT Rig" \
    "NoRepair"         1

  ; Shortcuts for every user (#416): in the current user's folders they
  ; landed with whoever approved UAC. Remove those from earlier installs so
  ; the Start menu doesn't show 3zT Rig twice.
  !insertmacro RemoveStartMenu
  SetShellVarContext all
  CreateDirectory "$SMPROGRAMS\3zT Rig"
  CreateShortcut "$SMPROGRAMS\3zT Rig\3zT Rig.lnk" "$INSTDIR\3zt-rig.exe"
  CreateShortcut "$SMPROGRAMS\3zT Rig\Uninstall 3zT Rig.lnk" "$INSTDIR\uninstall.exe"
  SetShellVarContext current

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; ── Write install log to ProgramData for diagnostics ─────────────────────
  ReadEnvStr $8 PROGRAMDATA
  CreateDirectory "$8\com.3zt.rig"
  FileOpen $9 "$8\com.3zt.rig\3zt-rig-install.log" w
  FileWrite $9 "version=${VERSION}$\r$\n"
  FileWrite $9 "install_dir=$INSTDIR$\r$\n"
  FileWrite $9 "pawnio_exit=$R0$\r$\n"
  FileWrite $9 "pawnio_output=$R1$\r$\n"
  FileWrite $9 "pawnio_service_query_exit=$R2$\r$\n"
  FileWrite $9 "pawnio_service_query=$R3$\r$\n"
  FileWrite $9 "windows_build=$R4$\r$\n"
  FileWrite $9 "service_create_exit=$4$\r$\n"
  FileWrite $9 "service_start_exit=$6$\r$\n"
  FileClose $9

  ; ── Auto-launch with update notification (in-app /autoupdate installs only) ──
  ; Manual installs use the finish-page "Launch 3zT Rig" checkbox instead.
  ${If} $AutoUpdate == 1
    !insertmacro LaunchAsUser "--just-updated=${VERSION}"
  ${EndIf}
SectionEnd

; ── Optional: desktop shortcut ────────────────────────────────────────────────
Section "Desktop Shortcut" SecDesktop
  Delete "$DESKTOP\3zT Rig.lnk"
  SetShellVarContext all
  CreateShortcut "$DESKTOP\3zT Rig.lnk" "$INSTDIR\3zt-rig.exe"
  SetShellVarContext current
SectionEnd

; ── Uninstaller ────────────────────────────────────────────────────────────────
Section "Uninstall"
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "3zT Rig\Run" /F >NUL 2>&1'
  !insertmacro StopSensorService
  nsExec::ExecToLog 'cmd /C sc delete 3zt-rig-service >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc delete 3zt-rig-fps >NUL 2>&1'

  ; Kill the main app if running.
  nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig-wallpaper.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig-video.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM 3zt-rig-capture.exe >NUL 2>&1'
  Sleep 1000

  Delete "$INSTDIR\3zt-rig.exe"
  Delete "$INSTDIR\3zt-rig-wallpaper.exe" ; left by older versions
  Delete "$INSTDIR\3zt-rig-video.exe"
  Delete "$INSTDIR\3zt-rig-capture.exe"
  Delete "$INSTDIR\3zt-rig-service.exe"
  Delete "$INSTDIR\3zt-rig-fps.exe"
  Delete "$INSTDIR\MonoPosixHelper.dll"
  Delete "$INSTDIR\libMonoPosixHelper.dll"
  Delete "$INSTDIR\CHANGELOG.md"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR\pawnio"
  RMDir "$INSTDIR"

  ; Both places: every user's (#416) and this user's (earlier installs).
  Delete "$DESKTOP\3zT Rig.lnk"
  !insertmacro RemoveStartMenu
  SetShellVarContext all
  Delete "$DESKTOP\3zT Rig.lnk"
  !insertmacro RemoveStartMenu
  SetShellVarContext current

  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\3zT Rig"
  DeleteRegKey HKLM "Software\3zT Rig"
  ; Name and icon of the notifications' app id (#447, notify.rs registers it).
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\com.3zt.rig"

  ; Crash dumps (#220): the WER setting and the dumps themselves.
  SetRegView 64
  DeleteRegKey HKLM "SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\3zt-rig-service.exe"
  SetRegView default
  ReadEnvStr $8 PROGRAMDATA
  RMDir /r "$8\com.3zt.rig\dumps"

  ; Remove old LHM tasks if still present.
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "TztRig\LibreHardwareMonitor" /F >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "LibreHardwareMonitor" /F >NUL 2>&1'
SectionEnd
