## OTTO 1.6.3

修复 Otter 节点显示与多实例端口冲突：

- **Otter 节点名取自订阅**：`otter://` 链接的 `#片段` 就是节点名，旧版丢弃它导致列表里全是 `Otter / Otter 2 / …`。现在预览和启动都使用订阅给出的名字（解码百分号转义、去掉控制字符、超长截断），没有名字时才回退序号名。
- **同批实例端口不再重复**：`pick_port` 只看当下是否空闲，一批 18 个实例会拿到同一个 socks/admin 端口，除第一个外全部以 10048 退出，表现为大面积「超时」。1.6.3 用批次级 `PortAllocator` 分配唯一端口，并保留关闭 admin 的兜底。
- 仍包含 1.6.2 的安装/升级前自动关闭旧实例、清理 Portable 残留标记，以及 1.6.1 的停机延迟测试与 1.6.0 的订阅解析、节点选择修复。

Windows 下载：`OTTO_1.6.3_x64-setup.exe`、`OTTO_1.6.3_x64-portable.zip`，校验值见 `SHA256SUMS.txt`。

验证：原生 Rust 78 项（含真实 mihomo 测速、Otter admin 端口、批次端口唯一）、前端 54 项、Python 打包 22 项、clippy 正确性门禁、真实 NSIS 编译与 Portable 冒烟启动；未执行真实安装/卸载演练与真实订阅端到端。
## OTTO 1.6.2

修复真实环境暴露的两个问题：

- **Otter 节点延迟测试失败**：`otter-client import` 会把 `admin_listen` 写成固定默认端口 `127.0.0.1:38881`，多节点同时启动时只有第一个能绑定，其余以 10048（地址已占用）退出，界面显示 `Otter N 启动后立即退出(退出码 1)`。1.6.2 在 import 后关闭 admin 并写入独占端口（OTTO 不使用 admin 接口），启动失败时错误信息附带子进程最后一行输出。
- **安装/升级时报“无法卸载!”**：旧版卸载器删不掉正在运行的 `OTTO.exe`。1.6.2 在安装前先礼貌关闭（10 秒后强制）运行中的实例，并清理目标目录残留的 `portable.flag` / `portable-build.json` / `Portable-Readme.txt`，避免安装版被当作便携版往程序目录写数据（`data/` 目录不动）。

Windows 下载：`OTTO_1.6.2_x64-setup.exe`、`OTTO_1.6.2_x64-portable.zip`，校验值见 `SHA256SUMS.txt`。

验证范围与局限见 `docs/VALIDATION-1.6.2.md`：原生 Rust（含真实 mihomo 测速回归与 Otter admin 端口回归）、前端、Python 打包（含真实 NSIS 编译）、Android 合约、clippy 门禁；未执行真实安装/升级/卸载演练与真实订阅端到端。
