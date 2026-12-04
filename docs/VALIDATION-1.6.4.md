# OTTO 1.6.4 验收记录

1.6.4 只修一件事：安装器的钩子文件此前从未被编入。这解释了用户侧的“覆盖安装报无法打开要写入的文件”“在已安装页点卸载报无法卸载！”。

## 根因

- `src-tauri/tauri.conf.json` 的 `bundle.windows.nsis` 没有声明 `installerHooks`。Tauri 只编译该键指向的脚本，因此 `src-tauri/windows/installer-hooks.nsh` 自 1.6.0 起就是死代码：默认安装目录 `D:\Program Files\OTTO`、`/D` 处理、跨目录迁移、安装前关闭实例、Portable 标记清理全部没有生效。
- 1.6.2/1.6.3 的 `/S` 安装“看起来成功”，是因为注册表里已有 `InstallLocation`，安装器沿用了原目录，没有走到删除同名 exe 的路径。
- 应用关闭窗口只是收进托盘（`src-tauri/src/lib.rs:608` `CloseRequested` → `api.prevent_close()` + `w.hide()`），所以仅用 WM_CLOSE 结束不掉进程，正在运行的 `OTTO.exe` 一直被占用。

## 修复

- `bundle.windows.nsis.installerHooks = "windows/installer-hooks.nsh"`。生成脚本第 40 行为 `!include "...\src-tauri\windows\installer-hooks.nsh"`，钩子真正参与编译。
- 钩子逻辑抽成 `!macro OttoStopRunningAppBody`：`taskkill /IM OTTO.exe /T` → 等 700 ms → 用 `FileOpen $INSTDIR\OTTO.exe` 独占打开判断是否仍被占用 → 仍占用则最多 10 次 `taskkill /IM OTTO.exe /F /T`。
- `Function OttoStopRunningApp`（安装/升级）与 `Function un.OttoStopRunningApp`（卸载）共用该宏；`NSIS_HOOK_PREUNINSTALL` 调用卸载侧函数。NSIS 限制：`Section "Uninstall"` 只能调用 `un.` 前缀函数。

## 验证

| 项目 | 结果 |
| --- | --- |
| 原生单元/集成测试（含 8 个真实 mihomo 延迟用例） | 79 passed，`Compiling otto v1.6.4` |
| 前端 vitest | 54 passed（privacy 11 / controller 26 / audit 17） |
| Python 打包与钩子测试 | 22 passed，其中 13 项在 `test_windows_portable.py` |
| 钩子接线测试 | `InstallerHookTests.test_bundle_config_actually_wires_the_hooks` |
| 卸载器真实编译 | `test_uninstall_hook_compiles_into_an_uninstaller` 用真实 makensis 编译含 `NSIS_HOOK_PREUNINSTALL` 的卸载器（不运行安装器） |
| clippy（correctness + suspicious） | 退出码 0，0 个 error |
| 安装器 | 真实 NSIS 编译 `OTTO_1.6.4_x64-setup.exe`（21,461,142 字节） |
| Portable 冒烟 | 含空格路径解压启动，版本 1.6.4.0，`data/state.json` 新建、无订阅、sys_proxy/tun/autostart 关闭、安装版数据未变 |

### 实机安装/卸载（关键回归）

用 `release-candidate/tools/verify-installer-upgrade.ps1` 在用户机器上按“应用正在运行”的真实条件跑静默流程：

| 步骤 | 1.6.4 结果 | 1.6.3 现象 |
| --- | --- | --- |
| 应用运行中覆盖安装 `setup.exe /S` | 退出码 0，安装器已结束旧实例，`OTTO.exe` 版本 1.6.4 | 无法打开要写入的文件 |
| 应用运行中执行 `uninstall.exe /S` | 退出码 0，`OTTO.exe` 已删除 | 无法卸载！ |
| 重新安装 | 退出码 0，版本 1.6.4，注册表 DisplayVersion 1.6.4，`data/` 保留 | — |
| 用户数据 | `%APPDATA%\OTTO\state.json` 65,881 字节，前后一致 | — |

安装器只删除自身文件，卸载后 `D:\Program Files\OTTO` 目录本身可能残留（Portable 版本的 `data/`、`legal/` 等非安装器文件），这是既有行为，1.6.4 未改变。

## 产物（release-candidate/windows-1.6.4/）

| 文件 | 字节 | SHA-256 |
| --- | --- | --- |
| `OTTO_1.6.4_x64-setup.exe` | 21,461,142 | `67d25d62ee5ebfdfd4e338eef3461d3f9055232c8fc2d67f3a98bdac5b75c5a4` |
| `OTTO_1.6.4_x64-portable.zip` | 28,916,478 | `cc80f18faa38e1c4a9a17fdcce188371b078d56993b05b4fc49caf6bed4f873c` |

## 范围与局限

- 未在自动化里模拟用户点击安装向导按钮：本次用静默 `/S` 走的是同一套钩子函数（`OttoInitializeInstallDir` 在 GUIINIT 与 PREINSTALL 都会调用停止逻辑），但交互式向导的按钮文案未逐个复核。
- 没有连接真实订阅节点、没有开启系统代理或 TUN，也没有验证 GUI 交互。
- 项目与 Otter 的项目级许可证文件仍缺失，material gate 仍按“待复核”失败，本版本按本地候选发布，未标记为已复核。