# OTTO 1.6.9 Windows 完整安装器验收

验收日期：2026-12-04（Asia/Shanghai）。本轮直接运行最终完整 NSIS 安装包，在本机真实安装目录完成五条 GUI 流程，全部正常退出（exit 0）。最终已安装版本为 **1.6.9**。

## 本次补齐的修复

1. [安装模板](../src-tauri/windows/installer.nsi)将 currentUser 安装器及其卸载器的执行级别设为 highest，使管理员账户能够处理管理员模式/TUN 实例及受保护的安装目录；注册登记和配置仍在当前用户范围。
2. [卸载兼容函数](../src-tauri/windows/installer-hooks.nsh)在调用旧卸载器前，再次按注册表记录的旧安装目录关闭本安装的应用/核心进程，覆盖初始化后重新启动实例及更改目标目录的情况。旧卸载器继续复制到独立临时目录，通过最后一个原始参数 `_?=旧目录` 同步执行，并使用 `/S /UPDATE` 保留数据。
3. [重装页面](../src-tauri/windows/reinstall.nsh)保留退出码与旧主程序残留检查，失败时记录具体状态和日志位置。阶段日志追加写入，不覆盖前面的阶段。

参考了 [Clash Verge Rev 的完整 NSIS 流程](https://github.com/clash-verge-rev/clash-verge-rev/blob/06329c33373a54f857a2e803c32934d0e88ad3b9/src-tauri/packages/windows/installer.nsi#L346)：先检查运行实例，再同步运行注册目录中的卸载器，并同时检查退出码和旧程序残留。参考版本为 `06329c33373a54f857a2e803c32934d0e88ad3b9`，使用常规 Git 克隆读取。

## 真实安装环境的验证

真实目录：`D:\Program Files\OTTO`。所有安装操作均通过最终发布候选包的 GUI 进行，没有使用静默安装替代这些页面。

| 流程 | 实际操作与核验 | 结果与逐页记录 |
| --- | --- | --- |
| 1.6.8 → 1.6.9 | 选择“安装前卸载”，保留注册目录，完成安装并关闭向导；读取登记版本和配置校验值 | 通过，[38 条事件](../release-candidate/gui-169-upgrade.jsonl) |
| 原版 1.6.6 → 1.6.9 | 使用原始完整 1.6.6 包建立真实旧版，核对主程序和卸载器哈希；让旧目录内的管理员权限 mihomo 保持运行，再选择“安装前卸载”完成升级 | 通过，[41 条事件](../release-candidate/gui-166-to169.jsonl)、[升级前证据](../release-candidate/gui-166-pre-upgrade-evidence.json) |
| 1.6.9 自身卸载 | 让新安装目录内的管理员权限 mihomo 保持运行；“删除应用数据”保持未勾选，完成卸载并关闭向导；确认主程序和卸载登记已移除 | 通过，[16 条事件](../release-candidate/gui-169-uninstall-verified.jsonl) |
| 卸载后的全新安装 | 确认主程序及卸载登记不存在后，完整走过欢迎、目录、安装、完成页面 | 通过，[34 条事件](../release-candidate/gui-169-fresh-install.jsonl) |
| 1.6.9 同版本重装 | 选择“添加/重新安装”分支并完成；该分支按 Tauri 既有语义直接覆盖，不计为卸载前重装 | 通过，[38 条事件](../release-candidate/gui-169-same-version.jsonl) |

最终主程序的 SHA256 为 `abf6453a196de5a2224d522a24dc442be04ed03c0a46aa6acc60d5c48ea3044d`。原版 1.6.6 基线主程序为 `0343448d43674568970a2a2aa905a92452d0d7fe7835ba316d9c4d76c344345c`，旧卸载器为 `8d8ddc3e9d817b43622afb5849d45f8792545f385d4e45542d1605cdb3f76cd6`。

升级、卸载和重装前后，用户配置均为 734927 字节，SHA256 始终为 `451d14f3ee2c192e9d9c1a2de64bfee103bd6183ca37f19c5a095591861b6987`。数据备份已保留在 [升级前备份](../release-candidate/pre-169-20261204-state.json)，报告不包含订阅或密钥内容。

目录外另启动一个管理员权限 mihomo（PID 28720）作保护检查；原版升级和新版卸载后均仍存活，验证结束后由所属后台任务明确停止。目录内两个真实核心均由对应安装/卸载流程结束。占用检查所用核心配置禁用代理监听、DNS 和 TUN，没有通过这组进程测试接管系统路由。

## 截图及驱动

- [原版 1.6.6 的“安装前卸载”选择](../release-candidate/gui-166-to169-002-existing-install-1.png)
- [原版 1.6.6 升级后的完成页](../release-candidate/gui-166-to169-006-finish-1.png)
- [新版自身卸载完成页](../release-candidate/gui-169-uninstall-verified-003-uninstall-complete-1.png)

[完整 GUI 驱动](../scripts/test_installer_full_gui.py)逐页检查目标 PID 的可见、可用控件和选项状态，保持“运行 OTTO”及“删除应用数据”未勾选，并等待实际进程退出。截图使用 Pillow 12.3.0 的目标 HWND 捕获，后台窗口也能单独记录。导航调用标准按钮通知，修复了旧驱动受前台焦点影响和关闭窗口竞态产生的误报。准备旧版基线时的旧驱动完成页超时及早期卸载关闭竞态不计入上述通过数；随后用修正后的驱动重新完成对应流程。

## 构建与回归

- 完整 Windows Tauri/NSIS 构建成功，实际生成的模板包含版本 1.6.9、项目安装钩子、项目重装页面及 currentUser 的 highest 执行级别。
- [打包检查](../scripts/test_windows_portable.py)与[NSIS 隔离运行回归](../scripts/test_windows_installer_runtime.py)共 **25/25 通过**（14 + 11）。运行命令：在 `scripts` 目录执行 `python -m unittest test_windows_portable test_windows_installer_runtime`。
- GUI 驱动的帮助及导入检查通过；最终五条实机 GUI 流程使用同一个安装包。

本轮覆盖本机 Windows x64、已具备管理员权限的启动环境；安全桌面上的 UAC 确认没有自动化覆盖。此记录用于安装器验收，其他平台及真实 VPN 流量需使用相应的功能验收记录。

## 交付

- [Windows x64 完整安装包](../release-candidate/OTTO_1.6.9_x64-setup.exe)：21479028 字节。
- [SHA256 校验清单](../release-candidate/OTTO_1.6.9_SHA256SUMS.txt)。
- 安装包 SHA256：`6ed0536ff91e47129b608f532e14d891c4502f7273a746a0a21d93e8e8b76c1d`。
- [机器可读验收摘要](../release-candidate/gui-169-verification-summary.json)。
