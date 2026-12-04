# OTTO 1.6.5

安装器兜底修复版：安装目录为空时不再报“无法打开要写入的文件”，安装前无条件结束运行中的实例。

## 修复

- 覆盖安装报 `无法打开要写入的文件: \OTTO.exe`：1.6.4 虽然把钩子编进了安装器，但停止逻辑依赖 `$INSTDIR` 是否存在，安装目录为空时既不停止也不兜底。1.6.5 改为先 `taskkill /IM OTTO.exe /T`，800ms 后最多 5 次 `/F /T` 无条件强杀进程树，与 `$INSTDIR` 无关。
- 安装目录兜底：`NSIS_HOOK_PREINSTALL` 发现 `$INSTDIR` 为空时，自动改为 `D:\Program Files\OTTO`（D: 不可用时 `$LOCALAPPDATA\OTTO`），再执行停止与跨目录迁移。
- 可诊断：安装过程把 `stage`、安装目录、上次目录、命令行参数写入 `%TEMP%\OTTO-install.log`；用户机上失败可直接复核取值。
- Otter 节点名：订阅片段 `KR-DANDAN-www.apple.com` 里的 `-www.apple.com` 是 TLS server_name，不是节点名；1.6.5 起显示为 `KR-DANDAN-otter`。
- 保留 1.6.4 的安装器钩子接线、1.6.3 的端口唯一分配与订阅名解析、1.6.2 的 Portable 标记清理。

## 下载

- `OTTO_1.6.5_x64-setup.exe` — Windows 10/11 x64 安装版，全新安装默认 `D:\Program Files\OTTO`，已有安装保留原位置升级；安装前自动结束运行中的实例。
- `OTTO_1.6.5_x64-portable.zip` — Windows 10/11 x64 便携版，解压到可写目录运行 `OTTO.exe`，数据存放在程序旁 `data/`。
- `OTTO_1.6.5-source.zip` — 与标签一致的源码快照，配合 `source-to-package.json` 使用。
- `SHA256SUMS.txt` — 校验和。

## 验收

- 原生测试 79 项（含 8 项真实 mihomo 延迟并发测试）、前端 54 项、打包脚本 22 项（含真实 makensis 编译钩子）全部通过；clippy correctness/suspicious 无告警。
- Portable 包在含空格路径下启动验证通过：版本 1.6.5.0、数据写在程序旁、默认不启用系统代理/TUN/自启、已安装的 AppData 未被改动。
- 实机复现：1.6.4 已安装且实例运行中，用 1.6.5 安装器走“安装前卸载”流程，退出码 0，程序与注册表均为 1.6.5。
- 未在此机器验证的真实升级场景：用户机上的原 1.5.0 注册表残留、非管理员安装、以及杀软拦截。