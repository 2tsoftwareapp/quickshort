; Quickshort Windows installer — NSIS.
; Built on CI: makensis /DVERSION=1.2.3 /DOUT=Quickshort-Windows-Setup.exe installer.nsi
; Unsigned build: SmartScreen will warn once ("More info" -> "Run anyway").

!define APPNAME "Quickshort"
!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef OUT
  !define OUT "Quickshort-Windows-Setup.exe"
!endif
!ifndef BIN
  !define BIN "..\..\target\release\quickshort.exe"
!endif
!ifndef EDITOR_BIN
  !define EDITOR_BIN "..\..\target\release\qs-editor.exe"
!endif

!include "MUI2.nsh"
!include "LogicLib.nsh"
!define MUI_ICON "quickshort.ico"
!define MUI_UNICON "quickshort.ico"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "setup-header.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP "setup-welcome.bmp"

Name "${APPNAME}"
OutFile "${OUT}"
Unicode true
InstallDir "$PROGRAMFILES64\${APPNAME}"
InstallDirRegKey HKCU "Software\${APPNAME}" "InstallDir"
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!define MUI_WELCOMEPAGE_TITLE "Welcome to Quickshort"
!define MUI_WELCOMEPAGE_TEXT "Capture your screen, annotate screenshots, and share them from the system tray.$\r$\n$\r$\nSetup installs Quickshort ${VERSION} and its editor."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchAsUser
!define MUI_FINISHPAGE_RUN_TEXT "Open Quickshort"
!define MUI_FINISHPAGE_TITLE "Quickshort is ready"
!define MUI_FINISHPAGE_TEXT "Open Quickshort from the Start menu or the system tray. Press Print Screen to start a capture."
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Setup runs elevated and a child would inherit that, so ask Explorer (the
; signed-in user's shell) to start the app with normal rights.
Function LaunchAsUser
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\quickshort.exe"'
FunctionEnd

; $R1 = 1 when a running process holds PATH, so it cannot be replaced
!macro IsLocked PATH
  StrCpy $R1 0
  ${If} ${FileExists} "${PATH}"
    ClearErrors
    FileOpen $R0 "${PATH}" a
    ${If} ${Errors}
      StrCpy $R1 1
    ${Else}
      FileClose $R0
    ${EndIf}
  ${EndIf}
!macroend

; Free both executables before touching them.
!macro CloseRunningApp
  ; the editor may hold unsaved edits: ask, never end it for the user
  ${Do}
    !insertmacro IsLocked "$INSTDIR\qs-editor.exe"
    ${If} $R1 == 0
      ${ExitDo}
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
      "The ${APPNAME} editor is open. Save your work, close it, then press Retry." \
      /SD IDCANCEL IDRETRY +2
    Abort
  ${Loop}
  ; the tray app holds no unsaved work, so setup closes it
  !insertmacro IsLocked "$INSTDIR\quickshort.exe"
  ${If} $R1 == 1
    MessageBox MB_OKCANCEL|MB_ICONINFORMATION \
      "${APPNAME} is running and will be closed to continue." \
      /SD IDOK IDOK +2
    Abort
    nsExec::Exec 'taskkill /F /IM quickshort.exe'
    Pop $R0
    ; give Windows a moment to release the file
    Sleep 1000
  ${EndIf}
!macroend

Section "Install"
  !insertmacro CloseRunningApp
  SetOutPath "$INSTDIR"
  File "${BIN}"
  File "${EDITOR_BIN}"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APPNAME}"
  CreateShortcut "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk" "$INSTDIR\quickshort.exe"
  CreateShortcut "$SMPROGRAMS\${APPNAME}\Uninstall ${APPNAME}.lnk" "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "Software\${APPNAME}" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" \
    "DisplayName" "${APPNAME}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" \
    "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" \
    "UninstallString" "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" \
    "DisplayIcon" "$INSTDIR\quickshort.exe"
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" \
    "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" \
    "NoRepair" 1

  ; .qsdoc documents open in the editor on double-click
  WriteRegStr HKCR ".qsdoc" "" "Quickshort.Document"
  WriteRegStr HKCR "Quickshort.Document" "" "Quickshort Document"
  WriteRegStr HKCR "Quickshort.Document\DefaultIcon" "" "$INSTDIR\qs-editor.exe,0"
  WriteRegStr HKCR "Quickshort.Document\shell\open\command" "" '"$INSTDIR\qs-editor.exe" "%1"'

SectionEnd

Section "Uninstall"
  !insertmacro CloseRunningApp
  ; launch-at-login entry the app writes from its settings
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${APPNAME}"
  Delete "$INSTDIR\quickshort.exe"
  Delete "$INSTDIR\qs-editor.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\Uninstall ${APPNAME}.lnk"
  RMDir "$SMPROGRAMS\${APPNAME}"
  DeleteRegKey HKCR ".qsdoc"
  DeleteRegKey HKCR "Quickshort.Document"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}"
  DeleteRegKey HKCU "Software\${APPNAME}"
SectionEnd
