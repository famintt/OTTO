# OTTO 1.6.2 Windows 验证记录

日期：2026-12-04。基于 `OTTO_v1.6.1`（`1a03a01d4a998c225ea2b51e8551c4058d179f36`）修复两处实机故障：Otter 节点延迟测试失败，以及安装程序在旧版程序运行时无法卸载/覆盖安装。

## 问题与修复

### 1. Otter 节点延迟测试提示“启动后立即退出”

- 根因：`otter-client import` 为每个配置固定写入 `admin_listen = "127.0.0.1:38881"`，与 `--socks` 无关。18 个 Otter 实例并发启动时占用同一端口，全部以 `WSAEADDRINUSE`（`os error 10048`）退出，退出码 1，界面显示“Otter 2 启动后立即退出(退出码 ExitStatus(ExitStatus(1)))”。
- 修复：导入成功后由 `neutralize_admin` 立即改写配置为 `enable_admin = false`，并把 `admin_listen` 换成随机空闲端口（`pick_port(18300, 400)`）。同时 Otter 子进程输出保留最后 40 行，启动失败提示追加最后一行真实错误。
- 实验证据：18 实例基线全部退码 1 且 admin 端口全部为 38881；关闭 admin 或端口唯一后，18 实例并发 0 次提前退出。

### 2. 安装程序提示“无法卸载！”

- 根因：旧版程序（本次实机为 1.5.0 注册项 + 叠加解压的便携版目录）仍在运行，`OTTO.exe` 被占用，NSIS 卸载器无法删除文件；同时便携版的 `portable.flag` 会让新安装目录被误识别为便携模式。
- 修复：NSIS 钩子新增 `OttoStopRunningApp`，在安装初始化（界面模式）与 `PREINSTALL`（静默模式）阶段先用 `taskkill /IM OTTO.exe` 让程序正常关闭并停止 mihomo/Otter 子进程，20×500ms 轮询后仍存活则 `/F /T`；安装前若检测到 `portable.flag` 则删除 `portable.flag`、`portable-build.json`、`Portable-Readme.txt`（保留 data/ 与 legal/）。

## 已验证

| 检查 | 结果 | 范围 |
| --- | --- | --- |
| Windows 原生 `cargo test --locked --lib`（干净重建 `otto v1.6.2`） | 77/77 通过（7.03s） | 含新增 `otter_admin_port_is_disabled_and_rewritten` 与 8 项真实 mihomo 延迟回归 |
| 前端回归与 TypeScript | 54/54 通过；tsc 通过 | 隐私 11、控制器 26、审计 17 |
| Python 打包回归 | 22/22 通过 | 含 `test_hooks_compile_with_real_nsis_without_running_installer`，新 NSIS 钩子可由真实 makensis 编译 |
| clippy correctness/suspicious 门禁 | 退出码 0，0 条 error | 风格告警保留，不影响正确性 |
| 生产配置 / 源码门禁 | 通过 | 三平台 CSP、IPC、调试参数与上游来源锁定未变 |
| 便携包真实启动 | 通过 | 见下表 |

便携包冒烟（`scripts/smoke_windows_portable.py`）：版本 1.6.2.0、含空格路径解压启动、首次运行生成空订阅本地 data/state.json、系统代理/TUN/开机自启均关闭、进程存活、已安装用户数据哈希未变、仅结束自身进程树。包内 `OTTO.exe` = `7e9db0fb3539be4f8726d64642a68aaf551801ce8dffd700145772e5712cdea2`，`mihomo.exe`、`otter-client.exe` 与 1.6.1 相同（`5a0231…`/`fd2a0c…`）。

## 产物

| 产物 | 字节数 | SHA-256 |
| --- | --- | --- |
| OTTO_1.6.2_x64-setup.exe | 21459863 | 837c3450ad3ce7057cf96b2511928c1b9b3bfe1c8f193a5cec15e00bfb640e06 |
| OTTO_1.6.2_x64-portable.zip | 28915346 | 2a9d315a827c02c0d0429f07c82e1d4c89b2ddd5498a0ce85ab0c93c89e1e542 |

构建：`pnpm tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis -- --locked`（release 编译 1m55s），便携包由 `scripts/build_windows_portable.py --output-dir release-candidate/windows-1.6.2` 生成。

## 用户机器实机修复记录

- 修复前状态：`HKCU\…\Uninstall\OTTO` 记录 1.5.0，`InstallLocation=D:\Program Files\OTTO`；该目录是“便携版解压叠加到旧安装”的混合目录（含 portable.flag、便携版 OTTO.exe 与 1.5.0 的 uninstall.exe）；程序 PID 41748 正在运行，因此旧卸载器删不掉 `OTTO.exe`。
- 处理：备份 `%APPDATA%\OTTO\settings.json`、`profiles.json` 与 `D:\Program Files\OTTO\data\state.json`（18 节点 + 18 条 Otter 链接）到 `release-candidate/user-data-backup/`；关闭运行中的 OTTO 及同目录 mihomo/Otter 子进程；静默安装 1.6.2（`/S`）；恢复 `state.json`（schema 1）并把 1.5.0 的 `settings.json`/`profiles.json` 改名为 `*.1.5.0-backup`。
- 结果：注册项 `DisplayVersion=1.6.2`，`OTTO.exe` 文件版本 1.6.2、5283328 字节，`portable.flag` 已清除，`mihomo.exe`/`otter-client.exe`/`uninstall.exe` 就位，无残留进程。
- 该记录是一次性本机修复，不代表在干净机器上自动化验证了安装、覆盖升级与卸载全流程。

## 实际验收范围与限制

- Otter 多实例修复由合成 18 客户端实验与单元测试证明配置改写生效；本轮未在用户真实订阅上执行端到端延迟测试，需用户在 1.6.2 界面确认。
- 安装器实机验证仅覆盖“旧版运行中 → 静默安装覆盖”这一条路径；未在干净系统验证全新安装、交互式卸载与降级限制。
- 本轮不构建或声称验证 macOS/Android 安装包；Android 的 Otter JNI 仍为全局单句柄，需先启动主内核再测速。
- 项目/Otter 项目级许可与完整对应源码复现证据仍按 `release-materials/REVIEW-GAPS.md` 记录为缺项，未伪造审核结果；GitHub 公开发布状态另行记录，不把本地候选包描述为已上传。
