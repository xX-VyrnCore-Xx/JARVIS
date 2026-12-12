!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /T /IM jarvis-desktop.exe /FI "USERNAME eq $USERNAME"'
  Pop $0
  Pop $1
  StrCmp $0 0 jarvis_uninstall_close_done
  StrCmp $0 128 jarvis_uninstall_close_done
  MessageBox MB_ICONSTOP|MB_OK "JARVIS could not be closed. Quit it from the notification area and retry uninstalling."
  Abort
  jarvis_uninstall_close_done:
  ; The core and its helpers are separate programs. If one outlives the app (a restart race, a tree that was
  ; not closed in time) it keeps its files locked, so stop them too: this user's processes only, and "not
  ; found" is fine.
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /T /IM jarvisd.exe /FI "USERNAME eq $USERNAME"'
  Pop $0
  Pop $1
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /T /IM jarvis-worker.exe /FI "USERNAME eq $USERNAME"'
  Pop $0
  Pop $1
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /T /IM jarvis-thermal.exe /FI "USERNAME eq $USERNAME"'
  Pop $0
  Pop $1
  Sleep 1000
  IfSilent jarvis_uninstall_keep_data
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also permanently delete JARVIS settings, projects, and downloaded models in $APPDATA\JARVIS? Choose No to keep your data." IDYES jarvis_uninstall_delete_data
  Goto jarvis_uninstall_keep_data
  jarvis_uninstall_delete_data:
  RMDir /r "$APPDATA\JARVIS"
  jarvis_uninstall_keep_data:
!macroend
