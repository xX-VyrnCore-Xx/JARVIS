!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /T /IM jarvis-desktop.exe /FI "USERNAME eq $USERNAME"'
  Pop $0
  Pop $1
  StrCmp $0 0 jarvis_uninstall_close_done
  StrCmp $0 128 jarvis_uninstall_close_done
  MessageBox MB_ICONSTOP|MB_OK "JARVIS could not be closed. Quit it from the notification area and retry uninstalling."
  Abort
  jarvis_uninstall_close_done:
  Sleep 1000
!macroend
