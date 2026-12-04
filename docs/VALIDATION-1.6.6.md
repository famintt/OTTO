# OTTO 1.6.6 验证记录

日期：2026-12-04　范围：Windows x64（NSIS 安装器 + Portable 压缩包）

## 一、用户报告的问题

1. 从 1.6.5 升级时，安装器在“正在安装”页弹出 `无法打开要写入的文件: "D:\Program Files\OTTO\OTTO.exe"`（也出现 `otter-client.exe`）。
2. 在“已安装 OTTO”页选择“卸载 OTTO”，提示 `无法卸载!`，只能放弃升级。

## 二、根因

1. **孤儿子进程锁住 exe**：安装器只结束 `OTTO.exe`（`taskkill /IM OTTO.exe /F /T`）。OTTO 运行时会拉起 `mihomo.exe` 与 `otter-client.exe` 子进程，主进程被强杀后子进程仍在运行，并锁住安装目录里的同名可执行文件，安装器覆盖写入即失败。实机复现时安装目录下有 **13 个无父进程的 otter-client.exe**。
2. **陈旧卸载登记**：上一次中断的安装没有写回 `uninstall.exe`，但注册表仍保留旧安装位置，“已安装”页的卸载按钮只能调用不存在的卸载器。
3. **32 位 PowerShell 读不到进程路径**：1.6.6 首个钩子版本用 `Get-Process` 取 `Path` 过滤，而 NSIS 通过 `nsExec` 调起的是 32 位 PowerShell；WOW64 下 `Path` 为空，过滤不中，进程杀不掉。

## 三、修复

- `src-tauri/windows/installer-hooks.nsh`
  - `OttoStopRunningAppBody`：先 `taskkill /IM OTTO.exe /F /T`，再 `taskkill /IM otter-client.exe /F /T`，最后用 `Get-CimInstance Win32_Process | Where-Object ExecutablePath -like "$INSTDIR\*" | Invoke-CimMethod -MethodName Terminate` 结束安装目录下任何残留进程（CIM 由 WMI 服务在进程外读取路径，32 位 PowerShell 同样有效），整段循环 3 轮。
  - `OttoInitializeInstallDir`：若注册的安装目录里没有 `uninstall.exe`，删除 HKCU 卸载登记，交互安装不再进入注定失败的“已安装”维护页。
  - 交互安装（GUIINIT / PREFINISHPAGE）与静默安装（PREINSTALL）都会执行结束逻辑。
- 其他协议/功能代码在 1.6.6 中未改动，与 1.6.5 一致（Otter 节点命名、批量端口分配、订阅节点延迟测试）。

## 四、验证

| 项目 | 结果 |
| --- | --- |
| Rust 原生测试（cargo test --lib，cargo clean -p otto 后） | 79 通过 |
| 前端 vitest | 54 通过 |
| Python 打包/发布套件 | 22 通过（含真实 makensis 编译钩子，不执行安装） |
| NSIS 钩子测试 | 14 通过（含卸载器编译、结束子进程断言） |
| 纯 Rust 内核套件（core-tests） | 65 通过 |
| clippy -D correctness -D suspicious | 退出码 0，0 error |
| Portable 冒烟 | 1.6.6.0，含空格路径，profiles 为空，sys_proxy/tun/autostart 关闭，进程存活，已安装 AppData 未变 |
| 实机场景 A：删除 uninstall.exe + 锁定 mihomo.exe 后静默安装 | 退出码 0，锁定进程被结束，OTTO.exe 1.6.6，uninstall.exe 重建，注册表 1.6.6 |
| 实机场景 B：3 个真实 otter 链接以安装目录 exe 常驻并锁定（用户失败场景） | 安装前 3 个 → 退出码 0 → 安装后 0 个；版本 1.6.6，uninstall=True，注册表 1.6.6 |
| 实机场景 C：注册表指向失效安装时的交互安装 | 跳过“已安装”维护页（欢迎 → 正在安装 → 完成），退出码 0，无“无法卸载!” |

## 五、产物（本目录）

| 文件 | 字节 | SHA-256 |
| --- | --- | --- |
| OTTO_1.6.6_x64-setup.exe | 21463674 | cded2b6f46d3b9624c93bb025c4e1adb30d2fd480ea90591e1e95dbb3aaf380b |
| OTTO_1.6.6_x64-portable.zip | 28917496 | d134157f3ce30e3585b314950b5afcf94ede8f2eb2d88a203d9df94ae5be56b5 |

Portable 内可执行文件：OTTO.exe `4deefdbc60f0059ed1445414b01ed49681db57c2f7dc0143cba2af90831b6603`，mihomo.exe `5a0231811a80b27477ebdee15684b41946d01afbd2114534e9a4b256125ca147`，otter-client.exe `fd2a0cc468440f97ee29a81bfaf6688412dae98bf00294a91d870f5074c60f82`。

## 六、限制

- 未在真实网络下启动代理验证 18 个 Otter 节点全部连通；离线验证了导入、启动、端口唯一与常驻。
- `%TEMP%\OTTO-install.log` 仍只写入一行（`OttoLogStage` 打印 `$9` 而调用方设置 `$R9`），诊断日志未修完，修复以进程与注册表证据为准。
- 未发布到 GitHub Release；许可证与可复现性缺口仍按 `docs/release-materials/REVIEW-GAPS.md` 记录，未被标记为已复核。
