; Installer di Steroitor: per utente (niente amministratore). Si compila con build.ps1, che passa VERSION, EXE e OUT.
; Stessa cartella e stessa chiave di disinstallazione dell'installer Tauri della 1.x: la 2.x la aggiorna al suo posto.
Unicode true
!include "MUI2.nsh"

!define NAME "Steroitor"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Steroitor"
; Installazione della 0.1.0-alpha ("Steroitor Native"), da togliere.
!define OLD_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\SteroitorNative"

Name "${NAME} ${VERSION}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\${NAME}"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ICON "..\..\src-tauri\icons\icon.ico"
!define MUI_UNICON "..\..\src-tauri\icons\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\steroitor.exe"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Italian"

Section
  ; La vecchia "Steroitor Native": file, collegamento e voce in App installate.
  ReadRegStr $0 HKCU "${OLD_KEY}" "InstallLocation"
  StrCmp $0 "" old_done
    Delete "$0\steroitor.exe"
    Delete "$0\icon.ico"
    Delete "$0\uninstall.exe"
    RMDir "$0"
  old_done:
  Delete "$SMPROGRAMS\Steroitor Native.lnk"
  DeleteRegKey HKCU "${OLD_KEY}"

  SetOutPath "$INSTDIR"
  File "/oname=steroitor.exe" "${EXE}"
  File "..\..\src-tauri\icons\icon.ico"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\steroitor.exe" "" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Steroitor"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

; Impostazioni e sessione (%APPDATA%\it.overzoom.steroitor) restano.
Section "Uninstall"
  Delete "$INSTDIR\steroitor.exe"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
