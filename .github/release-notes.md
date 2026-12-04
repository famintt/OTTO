## OTTO 1.6.2

修复真实环境暴露的两个问题：

- **Otter 节点延迟测试失败**：`otter-client import` 会把 `admin_listen` 写成固定默认端口 `127.0.0.1:38881`，多节点同时启动时只有第一个能绑定，其余以 10048（地址已占用）退出，界面显示 `Otter N 启动后立即退出(退出码 1)`。1.6.2 在 import 后关闭 admin 并写入独占端口（OTTO 不使用 admin 接口），启动失败时错误信息附带子进程最后一行输出。
- **安装/升级时报“无法卸载!”**：旧版卸载器删不掉正在运行的 `OTTO.exe`。1.6.2 在安装前先礼貌关闭（10 秒后强制）运行中的实例，并清理目标目录残留的 `portable.flag` / `portable-build.json` / `Portable-Readme.txt`，避免安装版被当作便携版往程序目录写数据（`data/` 目录不动）。

Windows 下载：`OTTO_1.6.2_x64-setup.exe`、`OTTO_1.6.2_x64-portable.zip`，校验值见 `SHA256SUMS.txt`。

验证范围与局限见 `docs/VALIDATION-1.6.2.md`：原生 Rust（含真实 mihomo 测速回归与 Otter admin 端口回归）、前端、Python 打包（含真实 NSIS 编译）、Android 合约、clippy 门禁；未执行真实安装/升级/卸载演练与真实订阅端到端。
