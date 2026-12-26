; Windows can't replace or delete a running program. The app stops its engines before it updates itself, but a
; plan6-desktop that is busy just then goes on for a while, and someone can start the installer while the app is open.
; The app goes first: it would start plan6 again.
!macro CLOSE_COMPUTER_USE
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  !insertmacro CLOSE_PROGRAM "$INSTDIR\plan6.exe"
  !insertmacro CLOSE_PROGRAM "$INSTDIR\plan6-desktop.exe"
!macroend

; Closes a program, and makes sure that its file can be replaced now. If not, a person can try again; without one, and
; when they cancel, everything stops here (exit code 2), before the first file changes: never half of a new version.
; The message is Tauri's, in the person's language; CheckIfAppIsRunning has put the app's name into it.
!macro CLOSE_PROGRAM file
  ${Do}
    ${IfNot} ${FileExists} "${file}"
      ${ExitDo}
    ${EndIf}
    !insertmacro RestartManager_ShutdownFile "${file}" $0
    ; Windows can hold a file for a moment after its program ended.
    ${For} $1 1 10
      ClearErrors
      FileOpen $2 "${file}" a
      ${IfNot} ${Errors}
        FileClose $2
        ${ExitFor}
      ${EndIf}
      Sleep 500
    ${Next}
    ${If} $1 <= 10
      ${ExitDo}
    ${EndIf}
    StrCpy $2 "$FailedToKillAppMessage (${file}, $0)"
    ${If} ${Silent}
      !insertmacro WriteErrorToConsole "$2$\n"
      Abort
    ${ElseIf} $PassiveMode = 1
    ${OrIf} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$2" IDCANCEL`
      Abort "$2"
    ${EndIf}
  ${Loop}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro CLOSE_COMPUTER_USE
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CLOSE_COMPUTER_USE
!macroend
