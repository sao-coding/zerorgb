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

  nsExec::ExecToStack 'powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$$p = Join-Path $$env:TEMP \"PawnIO_setup.exe\"; try { Invoke-WebRequest -Uri \"https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe\" -OutFile $$p -UseBasicParsing; if ((Get-FileHash $$p -Algorithm SHA256).Hash -ne \"1F519A22E47187F70A1379A48CA604981C4FCF694F4E65B734AAA74A9FBA3032\") { exit 2 }; $$proc = Start-Process -FilePath $$p -ArgumentList \"-install\",\"-silent\" -Wait -PassThru; exit $$proc.ExitCode } catch { exit 1 } finally { Remove-Item $$p -ErrorAction SilentlyContinue }"'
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
