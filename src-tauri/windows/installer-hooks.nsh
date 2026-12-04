; OTTO Windows-specific defaults. The stock Tauri .onInit restores /D= and
; registered locations before this GUI callback runs. PREINSTALL also covers
; silent mode, in which .onGUIInit is never called.
!ifndef OTTO_INSTALLER_HOOKS_INCLUDED
!define OTTO_INSTALLER_HOOKS_INCLUDED

!define MUI_CUSTOMFUNCTION_GUIINIT OttoInitializeInstallDir
Var OttoInstallDirInitialized
Var OttoPreviousDir
Var OttoMigrationExitCode

; Tauri includes this file before it declares its variables/constants. Define
; functions in this supported, top-level hook so CmdLineInstallDir is available.
!macro NSIS_HOOK_PREFINISHPAGE
Function OttoInitializeInstallDir
  StrCpy $OttoInstallDirInitialized 1
  ; Never replace an explicitly chosen /D= destination (including spaces).
  ${If} $CmdLineInstallDir != ""
    Return
  ${EndIf}
  ; Upgrades default to the previous install location, preserving custom paths
  ; and keeping old currentUser installations in the same registry hive.
  ReadRegStr $OttoPreviousDir SHCTX "Software\famintt\OTTO" ""
  ${If} $OttoPreviousDir != ""
    Return
  ${EndIf}
  ; A machine without D: keeps Tauri's usable current-user fallback. Changing
  ; installMode to perMachine would break upgrades from existing HKCU installs.
  Push $0
  System::Call 'kernel32::GetDriveTypeW(w "D:\") i .r0'
  ${If} $0 > 1
    StrCpy $INSTDIR "D:\Program Files\OTTO"
  ${EndIf}
  Pop $0
FunctionEnd

Function OttoMigrateInstallLocation
  ReadRegStr $OttoPreviousDir SHCTX "Software\famintt\OTTO" ""
  ${If} $OttoPreviousDir == ""
    Return
  ${EndIf}
  GetFullPathName $OttoPreviousDir "$OttoPreviousDir"
  GetFullPathName $INSTDIR "$INSTDIR"
  ${If} $OttoPreviousDir == $INSTDIR
    Return
  ${EndIf}
  ; Directory relocation must remove the old managed files and registration,
  ; while /UPDATE preserves app data and startup settings. The executable is
  ; quoted; NSIS requires _?= to be the final UNQUOTED argument so spaces in
  ; the remainder are interpreted as part of the old installation directory.
  ${If} ${FileExists} "$OttoPreviousDir\uninstall.exe"
    DetailPrint "Moving OTTO from $OttoPreviousDir to $INSTDIR"
    ClearErrors
    ExecWait '"$OttoPreviousDir\uninstall.exe" /S /UPDATE _?=$OttoPreviousDir' $OttoMigrationExitCode
    ${If} ${Errors}
      StrCpy $OttoMigrationExitCode -1
    ${EndIf}
    ${If} $OttoMigrationExitCode != 0
    ${OrIf} ${FileExists} "$OttoPreviousDir\OTTO.exe"
      MessageBox MB_ICONSTOP|MB_OK "Cannot move OTTO: the previous installation could not be removed. Close OTTO and retry, or select its existing directory." /SD IDOK
      SetErrorLevel 1
      Abort
    ${EndIf}
    ; _?= runs the uninstaller in place. Only remove the uninstaller itself;
    ; RMDir is deliberately non-recursive and leaves unrelated user files.
    Delete "$OttoPreviousDir\uninstall.exe"
    RMDir "$OttoPreviousDir"
  ${ElseIf} ${FileExists} "$OttoPreviousDir\OTTO.exe"
    MessageBox MB_ICONSTOP|MB_OK "The previous OTTO installation has no uninstaller. Select its existing directory to upgrade in place." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
FunctionEnd
!macroend

!macro NSIS_HOOK_PREINSTALL
  ${If} $OttoInstallDirInitialized != 1
    Call OttoInitializeInstallDir
  ${EndIf}
  Call OttoMigrateInstallLocation
  ; Tauri's SetOutPath precedes PREINSTALL. Reset it if silent mode selected
  ; our default, otherwise File would still extract into the previous path.
  SetOutPath "$INSTDIR"
!macroend

!endif
