; OTTO Windows-specific defaults. The stock Tauri .onInit restores /D= and
; registered locations before this GUI callback runs. PREINSTALL also covers
; silent mode, in which .onGUIInit is never called.
!ifndef OTTO_INSTALLER_HOOKS_INCLUDED
!define OTTO_INSTALLER_HOOKS_INCLUDED

!define MUI_CUSTOMFUNCTION_GUIINIT OttoInitializeInstallDir
Var OttoInstallDirInitialized
Var OttoPreviousDir
Var OttoMigrationExitCode

; 安装路径一直是黑盒,这里把关键变量写进 $TEMP\OTTO-install.log,
; 便于在用户机器上复核 $INSTDIR / 注册表记录 / 命令行参数的取值。
Function OttoLogStage
  Push $0
  Push $9
  FileOpen $0 "$TEMP\OTTO-install.log" a
  FileWrite $0 "stage=$9 dir=[$INSTDIR] prev=[$OttoPreviousDir] cmd=[$CmdLineInstallDir] init=[$OttoInstallDirInitialized]$\r$\n"
  FileClose $0
  Pop $9
  Pop $0
FunctionEnd
; 应用关窗只会收进托盘(WM_CLOSE 不退出),所以先礼貌结束进程树,再无条件强制结束;
; 主程序被强杀后它拉起的 otter-client.exe / mihomo.exe 会变成孤儿进程,继续占用
; 安装目录里的可执行文件,安装器就会报"无法打开要写入的文件"。因此这里连子进程一起清理。
!macro OttoStopRunningAppBody
  Push $0
  Push $1
  Push $2
  nsExec::ExecToStack 'taskkill /IM OTTO.exe /T'
  Pop $0
  Pop $1
  Sleep 600
  StrCpy $2 0
  ${Do}
    nsExec::ExecToStack 'taskkill /IM OTTO.exe /F /T'
    Pop $0
    Pop $1
    ; otter-client.exe 是 OTTO 专有名字,可以直接按名结束。
    nsExec::ExecToStack 'taskkill /IM otter-client.exe /F /T'
    Pop $0
    Pop $1
    ; mihomo.exe 可能与其它代理软件重名,只结束路径在安装目录内的实例。
    ${If} $INSTDIR != ""
      FileOpen $1 "$TEMP\OTTO-stop-install.ps1" w
      FileWrite $1 "Get-CimInstance Win32_Process | Where-Object ExecutablePath -like '$INSTDIR\*' | Invoke-CimMethod -MethodName Terminate -ErrorAction SilentlyContinue | Out-Null$\r$\n"
      FileClose $1
      DetailPrint "Stopping leftover processes in $INSTDIR"
      nsExec::ExecToStack 'powershell -NoProfile -ExecutionPolicy Bypass -File "$TEMP\OTTO-stop-install.ps1"'
      Pop $0
      Pop $1
    ${EndIf}
    Sleep 500
    IntOp $2 $2 + 1
  ${LoopWhile} $2 < 3
  Pop $2
  Pop $1
  Pop $0
!macroend

Function OttoStopRunningApp
  !insertmacro OttoStopRunningAppBody
FunctionEnd

; 卸载器只能调用 un. 前缀的函数，逻辑与安装侧共用同一个宏。
Function un.OttoStopRunningApp
  !insertmacro OttoStopRunningAppBody
FunctionEnd

; Tauri includes this file before it declares its variables/constants. Define
; functions in this supported, top-level hook so CmdLineInstallDir is available.
!macro NSIS_HOOK_PREFINISHPAGE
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
