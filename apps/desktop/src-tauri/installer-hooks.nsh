; Stop the optional ModelDock companion before install/uninstall so its
; executable under %LOCALAPPDATA%\Orchester is not locked during replacement
; or removal. taskkill exits non-zero when the process is not running.
!macro OrchesterStopModelDock
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /T /IM Orchester.ModelDock.exe'
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro OrchesterStopModelDock
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro OrchesterStopModelDock
!macroend
