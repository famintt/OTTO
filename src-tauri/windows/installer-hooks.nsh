; OTTO Windows-specific defaults. The stock Tauri .onInit restores /D= and
; registered locations before this GUI callback runs. PREINSTALL also covers
; silent mode, in which .onGUIInit is never called.
!ifndef OTTO_INSTALLER_HOOKS_INCLUDED
!define OTTO_INSTALLER_HOOKS_INCLUDED
!define OTTO_REINSTALL_PAGE "${__FILEDIR__}\reinstall.nsh"

!define MUI_CUSTOMFUNCTION_GUIINIT OttoInitializeInstallDir
Var OttoInstallDirInitialized
Var OttoPreviousDir
Var OttoMigrationExitCode
Var OttoUninstallFailed
Var OttoPreviousUninstallSilent

; Only application/core processes belonging to this installation may be stopped.
; An in-place uninstaller is in the same directory, so never kill by path alone.
!define OTTO_PROCESS_HELPER "${__FILEDIR__}\stop-processes.ps1"
!macro OttoStopRunningAppBody InstallRoot
  Push $0
  Push $1
  ${If} "${InstallRoot}" != ""
    InitPluginsDir
    File /oname=$PLUGINSDIR\otto-stop-processes.ps1 "${OTTO_PROCESS_HELPER}"
    System::Call 'kernel32::GetCurrentProcessId() i .r0'
    nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\otto-stop-processes.ps1" -InstallDir "${InstallRoot}" -CallerPid $0'
    Pop $0
    Pop $1
    ${If} $0 != 0
      DetailPrint "OTTO process cleanup failed ($0): $1"
      MessageBox MB_ICONSTOP|MB_OK "无法关闭 OTTO 进程。请退出 OTTO 后重试；如果 OTTO 以管理员身份运行，请以相同权限运行安装程序。" /SD IDOK
      SetErrorLevel 1
      Abort
    ${EndIf}
  ${EndIf}
  Pop $1
  Pop $0
!macroend

Function OttoStopRunningApp
  !insertmacro OttoStopRunningAppBody "$INSTDIR"
FunctionEnd

Function OttoStopPreviousApp
  !insertmacro OttoStopRunningAppBody "$OttoPreviousDir"
FunctionEnd

; 卸载器只能调用 un. 前缀的函数，逻辑与安装侧共用同一个宏。
Function un.OttoStopRunningApp
  !insertmacro OttoStopRunningAppBody "$INSTDIR"
FunctionEnd

; Tauri includes this file before it declares its variables/constants. Define
; functions in this supported, top-level hook so CmdLineInstallDir is available.
!macro NSIS_HOOK_PREFINISHPAGE
Function OttoLogStage
  Push $0
  FileOpen $0 "$TEMP\OTTO-install.log" a
  FileSeek $0 0 END
  FileWrite $0 "stage=$R9 dir=[$INSTDIR] prev=[$OttoPreviousDir] cmd=[$CmdLineInstallDir] init=[$OttoInstallDirInitialized]$\r$\n"
  FileClose $0
  Pop $0
FunctionEnd

; Legacy OTTO uninstallers terminate every process inside their install path.
; Execute a temporary copy outside that path, retaining the final _?= argument
; so ExecWait waits for the real uninstaller. /UPDATE preserves data/autostart.
Function OttoRunPreviousUninstaller
  StrCpy $OttoMigrationExitCode -1
  StrCpy $OttoUninstallFailed 0
  StrCpy $OttoPreviousUninstallSilent 1
  ; Legacy cleanup would also terminate a setup EXE launched inside that path.
  Push $0
  Push $1
  GetFullPathName $0 "$OttoPreviousDir"
  StrCpy $1 "$0" 1 -1
  ${If} $1 != "\"
    StrCpy $0 "$0\"
  ${EndIf}
  StrLen $1 $0
  StrCpy $1 "$EXEPATH" $1
  ${If} $1 == $0
    StrCpy $OttoUninstallFailed 1
  ${EndIf}
  Pop $1
  Pop $0
  ${If} $OttoUninstallFailed != 0
    StrCpy $R9 "PREVIOUS-UNINSTALL blocked: setup is inside the legacy install directory"
    Call OttoLogStage
    MessageBox MB_ICONSTOP|MB_OK "请将安装包移到下载目录后重新运行。旧版卸载器会结束旧安装目录内的所有程序。" /SD IDOK
    SetErrors
    Return
  ${EndIf}
  ; Recheck immediately before uninstall, including when /D= selects a new path.
  ; GUI initialization may have run much earlier and targeted another directory.
  Call OttoStopPreviousApp
  InitPluginsDir
  ClearErrors
  CopyFiles /SILENT "$OttoPreviousDir\uninstall.exe" "$PLUGINSDIR\otto-previous-uninstall.exe"
  ${If} ${Errors}
    StrCpy $OttoUninstallFailed 1
  ${Else}
    ClearErrors
    ExecWait '"$PLUGINSDIR\otto-previous-uninstall.exe" /S /UPDATE _?=$OttoPreviousDir' $OttoMigrationExitCode
    ${If} ${Errors}
      StrCpy $OttoUninstallFailed 1
    ${EndIf}
    Delete "$PLUGINSDIR\otto-previous-uninstall.exe"
  ${EndIf}
  StrCpy $R9 "PREVIOUS-UNINSTALL exit=$OttoMigrationExitCode launch-error=$OttoUninstallFailed"
  Call OttoLogStage
  ClearErrors
  ${If} $OttoUninstallFailed != 0
    SetErrors
  ${EndIf}
FunctionEnd

Function OttoInitializeInstallDir
  StrCpy $OttoInstallDirInitialized 1
  StrCpy $R9 "GUIINIT"
  Call OttoLogStage
  Call OttoStopRunningApp
  StrCpy $R9 "GUIINIT-STOPPED"
  Call OttoLogStage
  ; Never replace an explicitly chosen /D= destination (including spaces).
  ${If} $CmdLineInstallDir != ""
    Return
  ${EndIf}
  ; Upgrades default to the previous install location, preserving custom paths
  ; and keeping old currentUser installations in the same registry hive.
  ReadRegStr $OttoPreviousDir SHCTX "Software\famintt\OTTO" ""
  ${If} $OttoPreviousDir != ""
    ; 上次安装被中断时目录里没有 uninstall.exe,注册表却仍写着"已安装";
    ; 这时"已安装"页里选卸载只会得到"无法卸载"。清掉卸载登记后安装器会跳过该页,
    ; 直接就地覆盖安装(安装目录仍取自注册表记录)。
    ${IfNot} ${FileExists} "$OttoPreviousDir\uninstall.exe"
      DetailPrint "Removing stale uninstall registration for $OttoPreviousDir"
      DeleteRegKey SHCTX "${UNINSTKEY}"
      StrCpy $R9 "GUIINIT-STALE"
      Call OttoLogStage
    ${EndIf}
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
    Call OttoRunPreviousUninstaller
    ${If} ${Errors}
      StrCpy $OttoMigrationExitCode -1
    ${EndIf}
    ${If} $OttoMigrationExitCode != 0
    ${OrIf} ${FileExists} "$OttoPreviousDir\OTTO.exe"
      MessageBox MB_ICONSTOP|MB_OK "Cannot move OTTO: the previous installation could not be removed. Close OTTO and retry, or select its existing directory." /SD IDOK
      SetErrorLevel 1
      Abort
    ${EndIf}
    ; Remove the original uninstaller after its temporary copy exits;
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
  ; 兜底:任何原因导致 $INSTDIR 为空时,Tauri 的 SetOutPath 会把文件写到 "\OTTO.exe",
  ; 这里恢复默认目录,避免安装中间断在写入错误对话框。
  ${If} $INSTDIR == ""
    DetailPrint "Restoring empty install directory"
    StrCpy $INSTDIR "$LOCALAPPDATA\OTTO"
    Push $0
    System::Call 'kernel32::GetDriveTypeW(w "D:\") i .r0'
    ${If} $0 > 1
      StrCpy $INSTDIR "D:\Program Files\OTTO"
    ${EndIf}
    Pop $0
  ${EndIf}
  StrCpy $R9 "PREINSTALL"
  Call OttoLogStage
  ; 交互式安装时 GUIINIT 之后可能又起过实例,写入文件前再结束一次。
  Call OttoStopRunningApp
  Call OttoMigrateInstallLocation
  ; Tauri's SetOutPath precedes PREINSTALL. Reset it if silent mode selected
  ; our default, otherwise File would still extract into the previous path.
  SetOutPath "$INSTDIR"
  ; 若该目录残留 Portable 标记，安装版会以便携模式把数据写进程序目录（普通用户不可写）。
  ; 只清理标记与打包元数据，data 与 legal 等已解压内容原样保留。
  ${If} ${FileExists} "$INSTDIR\portable.flag"
    DetailPrint "Removing leftover Portable marker files"
    Delete "$INSTDIR\portable.flag"
    Delete "$INSTDIR\portable-build.json"
    Delete "$INSTDIR\Portable-Readme.txt"
  ${EndIf}
!macroend


; 卸载时同样先结束占用可执行文件的实例，否则 Windows 删除不了正在运行的 OTTO.exe。
!macro NSIS_HOOK_PREUNINSTALL
  Call un.OttoStopRunningApp
!macroend
!endif
