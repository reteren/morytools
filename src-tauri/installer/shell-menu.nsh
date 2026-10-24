; Register the per-user Explorer menu after installation and remove it before
; uninstalling the executable. The flags are handled before Tauri starts.
; A "Send to" shortcut is the fallback without Explorer's selection limits:
; all selected files arrive in one call.
!macro NSIS_HOOK_POSTINSTALL
  ClearErrors
  StrCpy $0 "launch error"
  ExecWait '"$INSTDIR\morytools.exe" --register-shell' $0
  IfErrors morytools_register_failed
  IntCmp $0 0 morytools_register_done morytools_register_failed morytools_register_failed
  morytools_register_failed:
    DetailPrint "Explorer menu registration failed ($0)."
    MessageBox MB_OK|MB_ICONEXCLAMATION "morytools could not register the Explorer menu ($0). You can still use the app." /SD IDOK
  morytools_register_done:
  CreateShortCut "$SENDTO\morytools.lnk" "$INSTDIR\morytools.exe"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ClearErrors
  StrCpy $0 "launch error"
  ExecWait '"$INSTDIR\morytools.exe" --unregister-shell' $0
  IfErrors morytools_unregister_failed
  IntCmp $0 0 morytools_unregister_done morytools_unregister_failed morytools_unregister_failed
  morytools_unregister_failed:
    DetailPrint "Explorer menu removal failed ($0); some menu entries may remain."
  morytools_unregister_done:
  Delete "$SENDTO\morytools.lnk"
!macroend
