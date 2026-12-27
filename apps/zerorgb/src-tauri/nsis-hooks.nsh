; Stops the app and the background service of this folder, so that their files can be replaced.
!macro ZERORGB_STOP
  ; The app first: an open window starts the service again.
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"

  ${If} ${FileExists} "$INSTDIR\zerorgb.exe"
    ; A clean stop restores the devices.
    nsExec::ExecToStack /TIMEOUT=20000 '"$INSTDIR\zerorgb.exe" daemon-stop'
    Pop $0 ; exit code
    Pop $1 ; output

    ; Windows does not let a running program be opened for writing: wait up to 10 s for its end.
    StrCpy $1 0
    ${Do}
      ClearErrors
      FileOpen $0 "$INSTDIR\zerorgb.exe" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      Sleep 500
      IntOp $1 $1 + 1
    ${LoopUntil} $1 >= 20

    ; Still there: end the processes that run this very file, whoever started them. Other copies of
    ; zerorgb.exe are not touched.
    !insertmacro CheckIfAppIsRunning "$INSTDIR\zerorgb.exe" "${PRODUCTNAME}"
  ${EndIf}
  ClearErrors
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro ZERORGB_STOP

  ; Background service, tray and CLI, built by scripts/build-daemon.mjs. Not in bundle.resources,
  ; because tauri-build would then need it for every "cargo check" of the app.
  File "/oname=zerorgb.exe" "${TAURIDIR}\..\..\..\target\desktop\zerorgb.exe"
!macroend

; Removes the logon task of "Run as administrator" (system/admin/windows.rs) and the Run value that
; 0.3.2 wrote for all users when it ran as administrator. Only users who turned these on have them,
; and only they get a UAC prompt; a silent uninstall leaves them.
!macro ZERORGB_REMOVE_ADMIN_AUTOSTART
  nsExec::Exec '"$SYSDIR\schtasks.exe" /Delete /TN ZeroRGB /F'
  Pop $0
  SetRegView 64
  DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"

  ; Without administrator rights both are still there.
  nsExec::ExecToStack '"$SYSDIR\schtasks.exe" /Query /TN ZeroRGB'
  Pop $0 ; exit code, 0 when the task exists
  Pop $1 ; output
  ReadRegStr $2 HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${If} $0 == 0
  ${OrIf} $2 != ""
    ${IfNot} ${Silent}
      ExecShellWait "runas" "$SYSDIR\cmd.exe" '/d /c schtasks /Delete /TN ZeroRGB /F & reg delete HKLM\Software\Microsoft\Windows\CurrentVersion\Run /v "${PRODUCTNAME}" /f /reg:64 & reg delete HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run /v "${PRODUCTNAME}" /f /reg:64' SW_HIDE
    ${EndIf}
  ${EndIf}
  ClearErrors
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro ZERORGB_STOP
  Delete "$INSTDIR\zerorgb.exe"

  ; An update keeps the settings and the downloaded files.
  ${If} $UpdateMode <> 1
    ; HTML widget renderer (html_sidecar.rs), downloaded to one of these folders.
    Delete "$INSTDIR\zerorgb-html-renderer.exe"
    Delete "$INSTDIR\zerorgb-html-renderer.tmp"
    RMDir /r "$LOCALAPPDATA\zerorgb\bin"
    RMDir "$LOCALAPPDATA\zerorgb"

    !insertmacro ZERORGB_REMOVE_ADMIN_AUTOSTART
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}"
    ClearErrors
  ${EndIf}
!macroend

; Deletes the files and folders in the temp folder that match a pattern.
!macro ZERORGB_DELETE_TEMP PATTERN
  FindFirst $0 $1 "$TEMP\${PATTERN}"
  ${DoWhile} $1 != ""
    Delete "$TEMP\$1"
    RMDir /r "$TEMP\$1"
    FindNext $0 $1
  ${Loop}
  FindClose $0
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    ; Logs, caches and window data are never worth keeping (paths: zerorgb-core/src/paths.rs).
    RMDir /r "$APPDATA\zerorgb\logs"
    RMDir /r "$APPDATA\zerorgb\cache"
    RMDir /r "$APPDATA\zerorgb\dump-frames"
    RMDir /r "$APPDATA\zerorgb\store\tmp"
    RMDir /r "$APPDATA\${BUNDLEID}"
    RMDir /r "$LOCALAPPDATA\${BUNDLEID}"
    !insertmacro ZERORGB_DELETE_TEMP "zerorgb-*-updater-*"
    !insertmacro ZERORGB_DELETE_TEMP "zerorgb-PawnIO_setup-*"

    ; Install folder and language of the installer.
    DeleteRegKey HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"

    ; "Delete app data" checkbox: also the settings, plugins and stored passwords
    ; (zerorgb-service/src/secrets/mod.rs).
    ${If} $DeleteAppDataCheckboxState = 1
      RMDir /r "$APPDATA\zerorgb"
      nsExec::Exec '"$SYSDIR\cmdkey.exe" /delete:http_api_token.zerorgb'
      Pop $0
      nsExec::Exec '"$SYSDIR\cmdkey.exe" /delete:mqtt_password.zerorgb'
      Pop $0
      nsExec::Exec '"$SYSDIR\cmdkey.exe" /delete:mqtt_builtin_password.zerorgb'
      Pop $0
    ${EndIf}
    ClearErrors
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; The size in the list of installed apps does not include files added by hooks.
  ${GetSize} "$INSTDIR" "/S=0K /G=0" $0 $1 $2
  WriteRegDWORD SHCTX "${UNINSTKEY}" "EstimatedSize" $0

  ; Autostart of 0.3.2 opened the app minimized; now it starts the service. Whether it is turned off
  ; in Task Manager is stored in another key and stays.
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${StrLoc} $1 $0 "--minimized" ">"
  ${If} $1 != ""
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" '"$INSTDIR\${MAINBINARYNAME}.exe" --start-daemon'
  ${EndIf}
  ClearErrors

  ; Skip during silent (/S), passive (/P, used by tauri-plugin-updater), or update (/UPDATE) installs.
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    Goto _pawnio_done
  ${EndIf}

  ; Skip if PawnIO service or library is already installed.
  ClearErrors
  ReadRegDWORD $0 HKLM "SYSTEM\CurrentControlSet\Services\PawnIO" "Start"
  IfErrors +2
    Goto _pawnio_done
  IfFileExists "$PROGRAMFILES64\PawnIO\PawnIOLib.dll" _pawnio_done

  MessageBox MB_YESNO|MB_ICONQUESTION "Install PawnIO driver?$\r$\n$\r$\nPawnIO is required to read CPU temperature, motherboard fan speeds, and RAM RGB." IDYES +2
    Goto _pawnio_done

  ; Delegate download, SHA256 digest verification, WinVerifyTrust check, and -install -silent to zerorgb-app.exe.
  nsExec::ExecToStack '"$INSTDIR\zerorgb-app.exe" --install-pawnio'
  Pop $0 ; exit code
  Pop $1 ; output

  ${If} $0 == 0
    Goto _pawnio_done
  ${ElseIf} $0 == 3010
    SetRebootFlag true
    Goto _pawnio_done
  ${Else}
    MessageBox MB_OK|MB_ICONEXCLAMATION "PawnIO installation did not complete (code $0). You can install it later from ZeroRGB settings."
  ${EndIf}

_pawnio_done:
!macroend
