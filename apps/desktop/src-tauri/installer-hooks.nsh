; Windows can't replace or delete a running program. The app stops its engines before it updates itself, but a
; plan6-desktop that is busy just then goes on for a while, and someone can start the installer while the app is open.
; The app goes first: it would start plan6 again.
!macro CLOSE_COMPUTER_USE
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  !insertmacro RestartManager_ShutdownFile "$INSTDIR\plan6.exe" $0
  !insertmacro RestartManager_ShutdownFile "$INSTDIR\plan6-desktop.exe" $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro CLOSE_COMPUTER_USE
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CLOSE_COMPUTER_USE
!macroend
