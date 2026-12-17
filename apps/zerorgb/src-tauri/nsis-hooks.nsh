!macro NSIS_HOOK_POSTINSTALL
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
