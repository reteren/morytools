; Register the per-user Explorer menu after installation and remove it before
; uninstalling the executable. The flags are handled before Tauri starts.
!macro NSIS_HOOK_POSTINSTALL
  ExecWait '"$INSTDIR\morytools.exe" --register-shell'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ExecWait '"$INSTDIR\morytools.exe" --unregister-shell'
!macroend
