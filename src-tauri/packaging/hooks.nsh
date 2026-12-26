; An older installer still installs the newest version: the app looks for it, checks it and hands it over.
; Without internet, the version in this installer stays.
!macro NSIS_HOOK_POSTINSTALL
  ${If} $UpdateMode <> 1
    DetailPrint "Looking for the newest version..."
    ExecWait '"$INSTDIR\s10-studio.exe" --fetch-latest "$PLUGINSDIR\newest-setup.exe"' $0
    ${If} $0 = 0
    ${AndIf} ${FileExists} "$PLUGINSDIR\newest-setup.exe"
      DetailPrint "Installing the newest version..."
      ExecWait '"$PLUGINSDIR\newest-setup.exe" /S /UPDATE /D=$INSTDIR'
    ${EndIf}
  ${EndIf}
!macroend
