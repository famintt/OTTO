# OTTO 1.6.3 验收记录

1.6.3 是在 1.6.2 之后针对真实 18 节点订阅暴露的两个问题做的修复。1.6.2 的安装修复（安装前关闭旧实例、清理 Portable 标记）继续保留。

## 问题与原因

1. **Otter 节点名被丢弃**：订阅把节点名放在 `otter://` 链接的 `#片段`（如 `#KR-DANDAN-www.apple.com`）。旧代码不读片段，预览与启动都生成 `Otter`、`Otter 2`…，代理页只能看到序号名。
2. **同批实例端口重复**：`core::pick_port` 只判断“此刻能否绑定”，一批实例连续取端口会全部拿到同一个 socks/admin 端口，后启动者以 `os error 10048` 退出，界面表现为大量 Otter 节点超时。`enable_admin = false` 不能阻止绑定本身。

## 修改

- `src-tauri/src/proxy.rs`：新增 `pub fn otter_display_name(link: &str, index: usize) -> String`，解码 `#片段` 的百分号转义、剔除控制字符、超过 64 字符截断；片段缺失或为空才回退 `Otter` / `Otter N`。`preview_otter` 与启动路径共用它。
- `src-tauri/src/otter.rs`：`node_name(link, i)` 委托 `proxy::otter_display_name`；新增 `struct PortAllocator`（`take(preferred, tries)` 先选空闲、再选本批未占用端口），`start_all_inner` 每批创建一个，socks 与 admin 端口都从它取；`neutralize_admin(config, admin_port)` 写入本批独占端口并保持 `enable_admin = false`。
- `core::port_free` 提升为 `pub(crate)`。
- 版本号 1.6.3：`package.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`src-tauri/tauri.conf.json`、`src/ipc.ts`、`src/pages/Settings.tsx`、`src/audit-regressions.test.tsx`。

## 验证

| 检查 | 结果 |
| --- | --- |
| 原生 Rust `cargo test --locked --lib`（`cargo clean -p otto` 之后） | 79 项通过，含 `proxy::tests::otter_node_names_come_from_the_uri_fragment`、`otter::tests::batch_port_allocator_never_repeats_a_port`、`otter::tests::otter_admin_port_is_disabled_and_rewritten`、8 项真实 mihomo 测速 |
| clippy `-D clippy::correctness -D clippy::suspicious` | 退出码 0，无 error；风格建议未清理 |
| 前端 vitest | 54 项通过（privacy 11 / controller 26 / audit 17） |
| Python 打包 `unittest discover` | 22 项通过，含真实 makensis 编译（不执行安装） |
| 安装包 | 真实 NSIS 编译产出 `OTTO_1.6.3_x64-setup.exe` |
| Portable 冒烟 | 临时路径含空格解压启动，版本 1.6.3.0，数据写入程序旁 `data/`，系统代理/TUN/自启均为 false，进程存活，安装版 AppData 未变 |
| 真实 18 节点订阅（离线脚本复现） | 修复前 18 个实例仅 9 个存活且端口全同；批次唯一端口后 18/18 存活、SOCKS 全部可连 |

## 局限

- 未执行真实安装/卸载/跨版本升级演练（1.6.2 已在本机做过一次实际修复安装，1.6.3 沿用同一安装器逻辑）。
- 未在真实订阅上做端到端网络验收：节点可用性取决于服务端，界面延迟值只反映本机到本地 SOCKS 的连通性。
- 未补充项目与 Otter 上游许可证、可复现构建与平台签名证据，候选包 gate 仍按未满足处理。
- macOS / Android 未重新验收；本轮只改 Windows 桌面 Otter 多实例路径与共用命名。

## 本机实测（2026-12-04）

- **升级安装**：在本机 1.6.2 安装版（`D:\Program Files\OTTO`，进程 PID 45552 正在运行）上直接运行 `OTTO_1.6.3_x64-setup.exe /S`。安装器新加的 `OttoStopRunningApp` 先礼貌关闭、超时才强制结束，安装完成后 `tasklist` 已无 OTTO 进程，未再出现「无法卸载!」。
- **安装结果**：注册表 `DisplayVersion = 1.6.3`，`InstallLocation` 仍为 `D:\Program Files\OTTO`，目录内 `portable.flag` 不存在（未被当成便携版），`OTTO.exe` 5,286,400 字节；`%APPDATA%\OTTO\state.json` 仍为 65,881 字节，订阅与设置完好。
- **随包客户端并发**：用安装目录里的 `otter-client.exe` 对订阅里真实的 18 条 `otter://` 链接做离线复现（导入 + 批次唯一端口 + 关闭 admin）：18 条全部导入成功、admin 端口 18/18 唯一、12 秒后 18/18 存活且 SOCKS 全部可连、无退出记录。
- **未覆盖**：节点名在界面上的最终显示需要启动内核后由配置渲染体现；本轮通过单元测试（`otter_node_names_come_from_the_uri_fragment`）与预览同一函数覆盖，未做真实点击验收。