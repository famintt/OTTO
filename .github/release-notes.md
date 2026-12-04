# OTTO 1.6.6

安装器覆盖安装修复版：不再出现「无法打开要写入的文件」，也不再被「无法卸载」卡住。

## 修复

- **「无法打开要写入的文件」**：根因不是安装目录为空，而是残留进程锁住了要覆盖的 exe。应用被强制结束后（安装器自己也会强杀它），它拉起的 otter-client.exe、mihomo.exe 会变成孤儿进程继续运行。1.6.6 在写文件前依次：礼貌结束 OTTO.exe → 强制结束 OTTO.exe 进程树 → 按名结束 OTTO 专有的 otter-client.exe → 用 powershell 的 WMI 查询按可执行文件路径结束安装目录内所有残留进程（32 位 PowerShell 读不到 Get-Process 的 Path，因此必须走 CIM），重复三轮。
- **「无法卸载」**：上次安装被这样打断时目录里没有 uninstall.exe，注册表却仍写着「已安装」，「已安装」页选卸载必然失败。1.6.6 发现登记目录缺少 uninstall.exe 时删除该卸载登记，安装器跳过该页直接就地覆盖安装（安装目录仍按注册表记录，不回退默认路径）。
- 不按名强杀 mihomo.exe：它可能与其它代理软件重名，只结束路径位于安装目录内的实例，避免误杀。
- 保留 1.6.5 的空目录兜底、%TEMP%\OTTO-install.log 诊断日志、-otter 节点命名，以及 1.6.3 的端口唯一分配与 1.6.4 的钩子接线。

## 平台与 Otter 协议支持

| 平台 | 本次发布 | Otter 协议 |
| --- | --- | --- |
| Windows 10/11 x64 | 安装版 + 便携版（已实机验证） | 支持多节点：随包 `otter-client.exe` 子进程开出本地 SOCKS5，再并入 mihomo 代理组 |
| Android 8.0+ arm64 | 未附 APK，仅源码可构建；未做真机验收 | 支持，但**仅单个 Otter 节点**；用官方 JNI `libotter_android.so` 在进程内启动，测延迟前需先启动主内核 |
| macOS 11+ | 未附产物（CI 可构建，无 Otter 资源） | **不支持**：只有 mihomo，含 Otter 的配置会明确报错而不是静默失败 |
| iOS | 仅代码骨架，无产物 | 不支持 |

> 也就是说，Otter 协议目前只在 Windows 上完整可用，Android 受限（单节点、未真机验证），macOS / iOS 不支持。

## 下载

- OTTO_1.6.6_x64-setup.exe — Windows 10/11 x64 安装版，全新安装默认 D:\Program Files\OTTO，已有安装保留原位置升级；安装前结束运行中的实例与其残留子进程。
- OTTO_1.6.6_x64-portable.zip — Windows 10/11 x64 便携版，解压到可写目录运行 OTTO.exe，数据存放在程序旁 data/。
- OTTO_1.6.6-source.zip — 与标签一致的源码快照，配合 source-to-package.json 使用。
- SHA256SUMS.txt — 校验和。

## 验收

- 原生测试 79 项（含 8 项真实 mihomo 延迟并发测试）、前端 54 项、打包脚本 22 项、安装器钩子 14 项（含真实 makensis 编译安装与卸载脚本）全部通过；clippy correctness/suspicious 无告警。
- 实机复现：安装目录里保留一个正在运行的 mihomo.exe 并删除 uninstall.exe（模拟上次安装中断），再运行 1.6.6 静默安装，退出码 0，程序与注册表均为 1.6.6，uninstall.exe 重新生成，锁文件的进程被安装器结束。
- Portable 包在含空格路径下启动验证通过：版本 1.6.6.0、数据写在程序旁、默认不启用系统代理/TUN/自启、已安装的 AppData 未被改动。
- 未在此机器验证：杀软拦截、非管理员安装、以及用户机上真实 1.5.0 残留注册表的迁移。

## 数据

升级不会动 %APPDATA%\OTTO\state.json（或 Portable 的 data\state.json）；安装目录里的 data/、legal/ 不会被删除。
