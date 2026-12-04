# OTTO 1.6.4

安装包修复版：让安装器真正关闭运行中的实例，覆盖安装与卸载不再报错。

## 修复

- 安装器钩子从未被编入（1.6.0–1.6.3）：`bundle.windows.nsis.installerHooks` 缺失，导致“安装前关闭实例、安装目录默认值、`/D` 处理、跨目录迁移、Portable 标记清理”全部未生效。现已接线。
- 覆盖安装报 `无法打开要写入的文件: D:\Program Files\OTTO\OTTO.exe`：安装前先 `taskkill /IM OTTO.exe /T` 礼貌关闭，再以独占打开判断占用，必要时最多 10 次 `/F /T` 强杀进程树。
- 卸载报 `无法卸载！`：`NSIS_HOOK_PREUNINSTALL` 调用卸载侧的 `un.OttoStopRunningApp`，先释放 `OTTO.exe` 再删除文件。
- 保留 1.6.3 的 Otter 节点名取订阅片段、同批实例端口唯一，以及 1.6.2 的 Portable 标记清理（安装版不再被残留 `portable.flag` 变成便携模式）。

## 下载

- `OTTO_1.6.4_x64-setup.exe` — Windows 10/11 x64 安装版，全新安装默认 `D:\Program Files\OTTO`，已有安装保留原位置升级。
- `OTTO_1.6.4_x64-portable.zip` — Windows 10/11 x64 便携版，解压到可写目录运行 `OTTO.exe`，数据存放在程序旁 `data/`。
- `SHA256SUMS.txt` — 校验和。

## 验收
