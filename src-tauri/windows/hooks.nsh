!define CLIPNEST_HOOK_DIR "${__FILEDIR__}"

!macro NSIS_HOOK_POSTINSTALL
  SetOutPath "$PLUGINSDIR"
  File "${CLIPNEST_HOOK_DIR}\install-tools.ps1"
  DetailPrint "Checking ClipNest download engine..."
  ExecWait '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\install-tools.ps1"' $0
  ${If} $0 != 0
    MessageBox MB_ICONSTOP|MB_OK "ClipNest could not install its required download tools. Setup will stop. Run the installer again after checking your internet connection."
    Abort
  ${EndIf}
!macroend
