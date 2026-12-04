# OTTO 1.6.5 验证记录

日期：2026-12-04　平台：Windows 10.0.26300 x64（WebView2 158）

## 问题

1. 覆盖安装：NSIS 报 `无法打开要写入的文件: \OTTO.exe`。1.6.4 已把 `installerHooks` 编入安装器，但停止逻辑以 `$INSTDIR` 存在为前提；安装目录为空时既不停止旧实例，也让 `SetOutPath $INSTDIR` 没有目标。
2. 卸载：在“已安装”页选择“卸载 OTTO”报 `无法卸载！`。旧实例被托盘隐藏后不响应 WM_CLOSE，`OTTO.exe` 被占用，卸载器删不掉文件。
3. Otter 节点名显示成 `KR-DANDAN-www.apple.com`：订阅 URI 的 `#片段` 末尾是该节点的 TLS server_name，不是节点名。

## 修复

- `src-tauri/windows/installer-hooks.nsh`：`OttoStopRunningAppBody` 先 `taskkill /IM OTTO.exe /T`，800ms 后最多 5 次 `taskkill /IM OTTO.exe /F /T`，不再依赖 `$INSTDIR`；`NSIS_HOOK_PREINSTALL` 在 `SetOutPath` 之后把空 `$INSTDIR` 兜底为 `D:\Program Files\OTTO`（D: 不可用时 `$LOCALAPPDATA\OTTO`），并再停止一次、执行跨目录迁移；新增 `OttoLogStage` 把 `stage`、`$INSTDIR`、`$OttoPreviousDir`、`$CmdLineInstallDir`、初始化标志写入 `%TEMP%\OTTO-install.log`。
- `src-tauri/src/proxy.rs`：`otter_display_name` 去掉末尾 SNI 段并追加 `-otter`（`strip_sni_suffix`），已带后缀时保持原样，长度上限 64。

## 自动化验证

| 项目 | 结果 |
| --- | --- |
| 原生测试 `cargo test --lib`（`cargo clean -p otto` 后） | 79 通过（含 8 项真实 mihomo 延迟并发测试，峰值并发 16） |
| 前端 `pnpm test` | 54 通过（隐私 11 / 控制器 26 / 审计 17） |
| 打包脚本 `python -W error -m unittest discover -s scripts` | 22 通过，含真实 makensis 编译带 PREUNINSTALL 的卸载器，以及 `installerHooks` 接线断言 |
| `cargo clippy -D clippy::correctness -D clippy::suspicious` | 退出码 0，无 correctness/suspicious 告警 |
| Portable 冒烟 | 通过：版本 1.6.5.0、含空格路径、数据写在程序旁、默认不启用系统代理/TUN/自启、已安装 AppData 未变 |

## 实机复现

- 前置：1.6.4 已安装（注册表 `DisplayVersion=1.6.4`，`InstallLocation=D:\Program Files\OTTO`），`OTTO.exe` 正在运行。
- 用 1.6.5 安装器走交互流程（Enter → “已安装”页默认“安装前卸载” → Enter），退出码 0；安装后 `OTTO.exe` 与注册表均为 1.6.5。
- `%TEMP%\OTTO-install.log` 记录：`dir=[D:\Program Files\OTTO] prev=[D:\Program Files\OTTO] init=[1]`，说明钩子看到了非空安装目录。

## 局限

- 没有在用户机上复现“`$INSTDIR` 为空”的原始状态；兜底逻辑由代码路径与日志复核，而不是在一次真实现场中触发。
- 未验证杀软拦截、非管理员安装、以及 1.5.0 注册表残留的机器。
- 许可与源码交付缺口仍按 `docs/release-materials/REVIEW-GAPS.md` 与 `.github/release-materials.json` 记录，未在本版本关闭。