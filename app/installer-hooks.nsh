; Each resumed session's tab runs hangar-resume.exe for as long as the session lasts, and a hangar-cli.exe waits for
; the machine it offered a code to; Windows won't overwrite an exe that is running: an update meanwhile would keep the
; old one without a word. A running exe can be renamed, though, so the installed one steps aside first, under a name of
; its own, and the new one takes its place. The ones left aside go once nothing runs them: on the next install, or on
; uninstall.
!macro HANGAR_STEP_ASIDE NAME
  Delete "$INSTDIR\${NAME}.old*.exe"
  IfFileExists "$INSTDIR\${NAME}.exe" 0 ${NAME}_done
    Push $0
    System::Call "kernel32::GetTickCount() i .r0"
    Rename "$INSTDIR\${NAME}.exe" "$INSTDIR\${NAME}.old-$0.exe"
    Pop $0
  ${NAME}_done:
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro HANGAR_STEP_ASIDE "hangar-resume"
  !insertmacro HANGAR_STEP_ASIDE "hangar-cli"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$INSTDIR\hangar-resume.old*.exe"
  Delete "$INSTDIR\hangar-cli.old*.exe"
!macroend
