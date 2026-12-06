; VANTA NSIS installer
; Produces a per-machine installer that:
;   - Installs vanta.exe + vanta-video.exe + vanta-capture.exe +
;     vanta-dock.exe +
;     vanta-fps.exe (frame-rate service) + PawnIO driver
;   - Lets the recorder save into protected folders (Controlled Folder Access)
;   - Creates Start Menu shortcut and uninstaller
;
; Build command (from repo root, after cargo build --release):
;   makensis /DVERSION=1.25.0 build\installer.nsi
;
; Required files relative to repo root:
;   target\release\vanta.exe
;   target\release\vanta-video.exe
;   target\release\vanta-capture.exe
;   target\release\vanta-dock.exe, vanta-fps.exe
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

Name "VANTA ${VERSION}"
OutFile "target\release\VANTA_${VERSION}_x64-setup.exe"
; No directory page: the LocalSystem service runs from here, so it stays
; under Program Files, which only administrators can write to. A folder of
; the user's choosing could leave the service replaceable by any user.
; Earlier installs elsewhere keep their folder via the key below.
InstallDir "$PROGRAMFILES64\VANTA"
InstallDirRegKey HKLM "Software\VANTA" "InstallDir"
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
  nsExec::ExecToLog 'cmd /C sc stop vanta-fps >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc failure vanta-service reset= 0 actions= "" >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc stop vanta-service >NUL 2>&1'
  StrCpy $R1 0
  ${Do}
    nsExec::Exec 'cmd /C tasklist /FI "IMAGENAME eq vanta-service.exe" /NH | find /I "vanta-service.exe" >NUL'
    Pop $R2
    ${If} $R2 != 0
      ${Break}
    ${EndIf}
    IntOp $R1 $R1 + 1
    ${If} $R1 >= 30
      nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-service.exe >NUL 2>&1'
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
!define MUI_FINISHPAGE_RUN_TEXT "Launch VANTA"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchTztRig

!define MUI_PAGE_CUSTOMFUNCTION_PRE ComponentsPre
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE FinishPre
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Start VANTA as the user at the desktop, not elevated (#416). Exec would
; hand it the installer's token: the account that approved UAC — on a shared
; PC another person, whose settings the app would then use. ExecShellAsUser
; asks the desktop's Explorer to start it, which runs as the signed-in user.
!macro LaunchAsUser ARGS
  ${StdUtils.ExecShellAsUser} $0 "$INSTDIR\vanta.exe" "open" `${ARGS}`
  DetailPrint "Launch VANTA as the desktop user: $0"
  ; "ok", or "fallback" (plain ShellExecute, no shell to ask). Anything else
  ; started nothing — better the app as the installer's user than none.
  ${If} $0 != "ok"
  ${AndIf} $0 != "fallback"
    Exec `"$INSTDIR\vanta.exe" ${ARGS}`
  ${EndIf}
!macroend

Function LaunchTztRig
  !insertmacro LaunchAsUser ""
FunctionEnd

; The Start-menu folder in the current shell context (all or current user).
!macro RemoveStartMenu
  Delete "$SMPROGRAMS\VANTA\VANTA.lnk"
  Delete "$SMPROGRAMS\VANTA\Uninstall VANTA.lnk"
  RMDir  "$SMPROGRAMS\VANTA"
!macroend

; ── Pre-install ────────────────────────────────────────────────────────────────
Function .onInit
  ; Detect /autoupdate flag: show progress window but skip wizard pages.
  ${GetOptions} $CMDLINE "/autoupdate" $R0
  ${IfNot} ${Errors}
    StrCpy $AutoUpdate 1
    SetAutoClose true
  ${EndIf}

  ; The CPU driver was declined before: its component (index 2) starts
  ; unticked, and stays so through silent updates.
  ReadRegDWORD $R5 HKLM "Software\VANTA" "NoCpuDriver"
  ${If} $R5 == 1
    SectionSetFlags 2 0
  ${EndIf}

  ; Stop the running app and sensor service before overwriting files.
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-wallpaper.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-video.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-capture.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-dock.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-files.exe >NUL 2>&1'
  !insertmacro StopSensorService
  ; Kill old LHM artefacts from pre-sidecar versions (< 1.20).
  nsExec::ExecToLog 'cmd /C schtasks /End /TN "VANTA\LibreHardwareMonitor" >NUL 2>&1'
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
Section "VANTA" SecMain
  SectionIn RO

  SetOutPath "$INSTDIR"
  ; Remove old Tauri binary name if upgrading from pre-egui version.
  Delete "$INSTDIR\vanta.exe"
  File "target\release\vanta.exe"
  File "target\release\vanta-video.exe"
  File "target\release\vanta-capture.exe"
  File "target\release\vanta-fps.exe"
  File "target\release\vanta-dock.exe"
  ; The file manager of earlier versions is gone.
  Delete /REBOOTOK "$INSTDIR\vanta-files.exe"
  ; The Windows 11 shell engine (Explorer loads a copy of it, so this one
  ; is never held open).
  File "target\release\vanta_shell.dll"
  ; Left by versions with the .NET sensor service.
  Delete "$INSTDIR\vanta-service.exe"
  Delete "$INSTDIR\MonoPosixHelper.dll"
  Delete "$INSTDIR\libMonoPosixHelper.dll"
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
  ; The driver is a choice (the "CPU temperature and power" component, the
  ; third one: index 2). Not chosen: nothing is installed, the choice is
  ; remembered for later updates, and VANTA's own switch for the driver
  ; starts off (it reads NoCpuDriver the first time). A driver already on
  ; the PC is left alone: other tools may share it.
  SectionGetFlags 2 $R5
  IntOp $R5 $R5 & 1
  ${If} $R5 == 1
    DeleteRegValue HKLM "Software\VANTA" "NoCpuDriver"
    InitPluginsDir
    SetOutPath "$PLUGINSDIR"
    File "build\pawnio\PawnIO_setup.exe"
    nsExec::ExecToStack '"$PLUGINSDIR\PawnIO_setup.exe" -install -silent'
    Pop $R0
    Pop $R1
  ${Else}
    WriteRegDWORD HKLM "Software\VANTA" "NoCpuDriver" 1
    StrCpy $R0 "not chosen"
    StrCpy $R1 ""
  ${EndIf}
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

  ; ── The old .NET sensor service, gone: CPU values are read in VANTA ────
  SetRegView 64
  DeleteRegKey HKLM "SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\vanta-service.exe"
  SetRegView default
  nsExec::ExecToLog 'cmd /C sc delete vanta-service >NUL 2>&1'

  ; ── Recordings into protected folders (asked once, here) ──────────────────
  ; With Windows' Controlled Folder Access on, the recorder couldn't save
  ; into Videos or Pictures. Allowed by name; nothing else changes.
  nsExec::ExecToLog `powershell -NoProfile -NonInteractive -Command "try { Add-MpPreference -ControlledFolderAccessAllowedApplications '$INSTDIR\vanta-capture.exe' -ErrorAction Stop } catch {}"`

  ; ── Frame-rate service (the overlay's FPS) ───────────────────────────────
  nsExec::ExecToLog 'cmd /C sc delete vanta-fps >NUL 2>&1'
  Sleep 500
  nsExec::ExecToLog 'cmd /C sc create vanta-fps binPath= "\"$INSTDIR\vanta-fps.exe\"" start= auto obj= LocalSystem displayname= "VANTA FPS"'
  nsExec::ExecToLog 'cmd /C sc description vanta-fps "Measures the frame rate of games for the VANTA overlay." >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc failure vanta-fps reset= 60 actions= restart/5000/restart/10000/restart/30000 >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc start vanta-fps >NUL 2>&1'

  ; ── Remove old LHM tasks / dirs from pre-sidecar versions ─────────────────
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "VANTA\LibreHardwareMonitor" /F >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "TztRig\LibreHardwareMonitor" /F >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "LibreHardwareMonitor" /F >NUL 2>&1'
  RMDir /r "$INSTDIR\lhm"

  ; ── Start with administrator rights without asking each time ────────────
  ExecWait '"$INSTDIR\vanta.exe" --register-task'

  ; ── Registry & shortcuts ─────────────────────────────────────────────────
  WriteRegStr HKLM "Software\VANTA" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\VANTA" "Version"    "${VERSION}"

  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA" \
    "DisplayName"      "VANTA"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA" \
    "DisplayVersion"   "${VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA" \
    "UninstallString"  "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA" \
    "DisplayIcon"      "$INSTDIR\vanta.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA" \
    "Publisher"        "3zT"
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA" \
    "NoModify"         1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA" \
    "NoRepair"         1

  ; Shortcuts for every user (#416): in the current user's folders they
  ; landed with whoever approved UAC. Remove those from earlier installs so
  ; the Start menu doesn't show VANTA twice.
  !insertmacro RemoveStartMenu
  SetShellVarContext all
  CreateDirectory "$SMPROGRAMS\VANTA"
  CreateShortcut "$SMPROGRAMS\VANTA\VANTA.lnk" "$INSTDIR\vanta.exe"
  CreateShortcut "$SMPROGRAMS\VANTA\Uninstall VANTA.lnk" "$INSTDIR\uninstall.exe"
  SetShellVarContext current

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; ── Write install log to ProgramData for diagnostics ─────────────────────
  ReadEnvStr $8 PROGRAMDATA
  CreateDirectory "$8\com.vanta.app"
  FileOpen $9 "$8\com.vanta.app\vanta-install.log" w
  FileWrite $9 "version=${VERSION}$\r$\n"
  FileWrite $9 "install_dir=$INSTDIR$\r$\n"
  FileWrite $9 "pawnio_exit=$R0$\r$\n"
  FileWrite $9 "pawnio_output=$R1$\r$\n"
  FileWrite $9 "pawnio_service_query_exit=$R2$\r$\n"
  FileWrite $9 "pawnio_service_query=$R3$\r$\n"
  FileWrite $9 "windows_build=$R4$\r$\n"
  FileClose $9

  ; ── Auto-launch with update notification (in-app /autoupdate installs only) ──
  ; Manual installs use the finish-page "Launch VANTA" checkbox instead.
  ${If} $AutoUpdate == 1
    !insertmacro LaunchAsUser "--just-updated=${VERSION}"
  ${EndIf}
SectionEnd

; ── Optional: desktop shortcut ────────────────────────────────────────────────
Section "Desktop Shortcut" SecDesktop
  Delete "$DESKTOP\VANTA.lnk"
  SetShellVarContext all
  CreateShortcut "$DESKTOP\VANTA.lnk" "$INSTDIR\vanta.exe"
  SetShellVarContext current
SectionEnd

; ── CPU temperature and power (optional) ───────────────────────────────────────
; The third component (index 2: the main section reads its tick by that
; number, because it runs first). Its work is done in the main section, so
; the install report there has the driver's result.
Section "CPU temperature and power (PawnIO driver)" SecDriver
SectionEnd
; ── Uninstaller ────────────────────────────────────────────────────────────────
Section "Uninstall"
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "VANTA\Run" /F >NUL 2>&1'
  !insertmacro StopSensorService
  nsExec::ExecToLog 'cmd /C sc delete vanta-service >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C sc delete vanta-fps >NUL 2>&1'

  ; Kill the main app if running.
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-wallpaper.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-video.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-capture.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-dock.exe >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C taskkill /F /IM vanta-files.exe >NUL 2>&1'
  Sleep 1000

  ; What VANTA set in Windows for this user that points at its files:
  ; folders open in File Explorer again, the dock no longer starts, and the
  ; taskbar engine keeps Windows' own look.
  ReadRegStr $0 HKCU "Software\Classes\Directory\shell" ""
  ${If} $0 == "vanta"
    DeleteRegValue HKCU "Software\Classes\Directory\shell" ""
  ${EndIf}
  DeleteRegKey HKCU "Software\Classes\Directory\shell\vanta"
  ReadRegStr $0 HKCU "Software\Classes\Drive\shell" ""
  ${If} $0 == "vanta"
    DeleteRegValue HKCU "Software\Classes\Drive\shell" ""
  ${EndIf}
  DeleteRegKey HKCU "Software\Classes\Drive\shell\vanta"
  DeleteRegKey HKCU "Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "VANTA Dock"
  WriteRegStr HKCU "Software\VANTA\Shell" "TaskbarStyle" "normal"

  Delete "$INSTDIR\vanta.exe"
  Delete "$INSTDIR\vanta-wallpaper.exe" ; left by older versions
  Delete "$INSTDIR\vanta-video.exe"
  Delete "$INSTDIR\vanta-capture.exe"
  Delete "$INSTDIR\vanta-service.exe"
  Delete "$INSTDIR\vanta-fps.exe"
  Delete "$INSTDIR\vanta-files.exe"
  Delete "$INSTDIR\vanta-dock.exe"
  Delete /REBOOTOK "$INSTDIR\vanta_shell.dll"
  Delete /REBOOTOK "$INSTDIR\vanta_shell.dll.old"
  Delete "$INSTDIR\MonoPosixHelper.dll"
  Delete "$INSTDIR\libMonoPosixHelper.dll"
  Delete "$INSTDIR\CHANGELOG.md"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR\pawnio"
  RMDir "$INSTDIR"

  ; Both places: every user's (#416) and this user's (earlier installs).
  Delete "$DESKTOP\VANTA.lnk"
  !insertmacro RemoveStartMenu
  SetShellVarContext all
  Delete "$DESKTOP\VANTA.lnk"
  !insertmacro RemoveStartMenu
  SetShellVarContext current

  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA"
  DeleteRegKey HKLM "Software\VANTA"
  DeleteRegKey HKCU "Software\VANTA"
  ; Name and icon of the notifications' app id (#447, notify.rs registers it).
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\com.vanta.app"

  ; Crash dumps (#220): the WER setting and the dumps themselves.
  SetRegView 64
  DeleteRegKey HKLM "SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\vanta-service.exe"
  SetRegView default
  ReadEnvStr $8 PROGRAMDATA
  RMDir /r "$8\com.vanta.app\dumps"

  ; Remove old LHM tasks if still present.
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "TztRig\LibreHardwareMonitor" /F >NUL 2>&1'
  nsExec::ExecToLog 'cmd /C schtasks /Delete /TN "LibreHardwareMonitor" /F >NUL 2>&1'
SectionEnd
