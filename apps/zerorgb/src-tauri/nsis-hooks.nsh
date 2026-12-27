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

; The installer asks whether to install for the current user or for all users. MultiUser.nsh picks the
; default from a value that only installers with this question write, so an installation made before
; it (always for the current user) would be updated into Program Files. This runs before the first
; page and picks the mode of the copy that is being updated.
!define MUI_CUSTOMFUNCTION_GUIINIT ZerorgbPickInstallMode

; Not a page: the only hook at the top level where the names of the registry keys are defined.
!macro NSIS_HOOK_PREFINISHPAGE
  Function ZerorgbPickInstallMode
    ReadRegStr $0 HKCU "${UNINSTKEY}" "InstallLocation"
    ReadRegStr $1 HKLM "${UNINSTKEY}" "InstallLocation"

    ${If} $CmdLineInstallDir != ""
      ; The app passes its own folder (platform/windows.rs). It is registered with quotes.
      ${If} $0 == '"$CmdLineInstallDir"'
        Call MultiUser.InstallMode.CurrentUser
      ${ElseIf} $1 == '"$CmdLineInstallDir"'
      ${AndIf} $MultiUser.InstallMode != "AllUsers"
        ${If} $MultiUser.Privileges == "Admin"
          Call MultiUser.InstallMode.AllUsers
        ${ElseIf} $UpdateMode = 1
          ; A standard user updates a copy for all users: ask for an administrator.
          ${GetParameters} $2
          ClearErrors
          ExecShell "runas" "$EXEPATH" "$2 /D=$CmdLineInstallDir"
          ${If} ${Errors}
            nsis_tauri_utils::RunAsUser "$CmdLineInstallDir\${MAINBINARYNAME}.exe" ""
          ${EndIf}
          Quit
        ${EndIf}
      ${EndIf}
    ; Versions that do not pass their folder were only installed for the current user.
    ${ElseIf} $0 != ""
      ${If} $1 == ""
      ${OrIf} $UpdateMode = 1
        Call MultiUser.InstallMode.CurrentUser
      ${EndIf}
    ${EndIf}
  FunctionEnd
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Silent installs have no window, so the function above did not run yet.
  ${If} ${Silent}
    StrCpy $3 $INSTDIR
    Call ZerorgbPickInstallMode
    ${If} $3 != $INSTDIR
      SetOutPath $INSTDIR
      RMDir $3
    ${EndIf}
  ${EndIf}

  !insertmacro ZERORGB_STOP

  ; Background service, tray and CLI, built by scripts/build-daemon.mjs. Not in bundle.resources,
  ; because tauri-build would then need it for every "cargo check" of the app.
  File "/oname=zerorgb.exe" "${TAURIDIR}\..\..\..\target\desktop\zerorgb.exe"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; With a copy for all users and one for the current user, MultiUser.nsh can pick the wrong one.
  ReadRegStr $0 HKLM "${UNINSTKEY}" "InstallLocation"
  ${If} $0 == '"$INSTDIR"'
    ${If} $MultiUser.Privileges != "Admin"
      MessageBox MB_OK|MB_ICONSTOP "ZeroRGB is installed for all users. Uninstall it as an administrator." /SD IDOK
      Abort
    ${EndIf}
    Call un.MultiUser.InstallMode.AllUsers
  ${Else}
    Call un.MultiUser.InstallMode.CurrentUser
  ${EndIf}

  !insertmacro ZERORGB_STOP
  Delete "$INSTDIR\zerorgb.exe"

  ; An update keeps the autostart settings.
  ${If} $UpdateMode <> 1
    ; Logon task of "Run as administrator" (system/admin/windows.rs). Fails when there is none.
    nsExec::ExecToStack '"$SYSDIR\schtasks.exe" /Delete /TN ZeroRGB /F'
    Pop $0
    Pop $1

    ; Autostart entry, for every signed-in user: HKCU is the administrator's when a standard user
    ; uninstalls.
    DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
    StrCpy $0 0
    ${Do}
      EnumRegKey $1 HKU "" $0
      ${If} $1 == ""
        ${ExitDo}
      ${EndIf}
      DeleteRegValue HKU "$1\Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
      DeleteRegValue HKU "$1\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}"
      IntOp $0 $0 + 1
    ${Loop}
    ClearErrors
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; The size in the list of installed apps does not include files added by hooks.
  ${GetSize} "$INSTDIR" "/S=0K /G=0" $0 $1 $2
  WriteRegDWORD SHCTX "${UNINSTKEY}" "EstimatedSize" $0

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
