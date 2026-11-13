; Register the per-user Explorer menu after installation and remove it before
; uninstalling the executable. The flags are handled before Tauri starts.
;
; The Windows 11 short menu (Phase 12, stage B; D-052) is switched on in
; Settings. Its DLL may be loaded by Explorer's COM surrogate (dllhost) while
; we install over it: a loaded DLL cannot be overwritten but can be renamed,
; so the old one steps aside first and goes at the next reboot. Uninstalling
; removes the package (that asks for administrator rights, only if it is
; registered).
; A held DLL makes the finish page offer a reboot: "later" is the default
; choice, so Enter or a hasty click does not restart the PC (2.9.5, author).
; This file is included before the pages, so the finish page sees it.
!define MUI_FINISHPAGE_REBOOTLATER_DEFAULT

!macro NSIS_HOOK_PREINSTALL
  Delete "$INSTDIR\morytools_shell.dll.old"
  IfFileExists "$INSTDIR\morytools_shell.dll" 0 morytools_dll_free
    Rename "$INSTDIR\morytools_shell.dll" "$INSTDIR\morytools_shell.dll.old"
    Delete /REBOOTOK "$INSTDIR\morytools_shell.dll.old"
  morytools_dll_free:
!macroend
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
  ; An update that uninstalls first runs this uninstaller in place
  ; ($EXEDIR = $INSTDIR); a real uninstall runs a copy from %TEMP%. Only the
  ; real one removes the Windows 11 menu package: after an update it keeps
  ; working, its external location is the same folder.
  StrCmp $EXEDIR $INSTDIR morytools_keep_win11 0
    ExecWait '"$INSTDIR\morytools.exe" --unregister-win11-menu'
  morytools_keep_win11:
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

!macro NSIS_HOOK_POSTUNINSTALL
  ; Still loaded by dllhost: it goes at the next reboot.
  Delete /REBOOTOK "$INSTDIR\morytools_shell.dll"
  Delete /REBOOTOK "$INSTDIR\morytools_shell.dll.old"
!macroend
