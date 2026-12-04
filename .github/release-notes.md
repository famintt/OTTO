## OTTO {{TAG}}

OTTO 1.6.1 修复 1.6.0 的订阅节点延迟测试问题，并保留 1.6.0 的安装路径、Portable、订阅与审计改进。

- 修复代理页和首页在内核停止时不能测试节点延迟的问题：使用临时独立内核，完成、取消或关闭请求后回收，不启用系统代理、TUN、DNS 接管或本地代理监听。
- 测速最多并发 16 个叶节点；部分节点失败保留成功结果，全部失败给出明确提示。切换订阅、更新设置或内核会话变化时取消旧测试，防止结果串组或显示旧值。
- 首页支持沿自动选择组定位叶节点，显示实际测试对象；错误信息继续脱敏。Android 的 Otter 节点需先启动主内核。
- Windows 全新安装默认目录改为 `D:\Program Files\OTTO`；已有安装保留原位置，可原位升级。
- 新增 Windows x64 Portable ZIP：解压即用，包含 mihomo 和 Otter，设置与订阅保存到程序旁 `data/`。
- 修复常见 URI 订阅节点被跳过的问题，新增 Shadowsocks、VMess、Hysteria2 / HY2 分享链接支持，保留原有协议。
- 修复代理组在内核停止时无节点、无法选择的问题；支持离线预选，启动后应用并持久保存。统一节点去重命名，导入失败给出明确错误。
- 文档明确：Clash `proxies:` 完整保留节点字段，支持随包 mihomo 已实现的全部出站协议，另有 Windows / Android Otter 桥接。
- 纳入解析/下载边界、原子状态保存、内核会话与重启、生产 WebView 安全配置和系统代理恢复等审计改进。

Windows 产物：`OTTO_1.6.1_x64-setup.exe`、`OTTO_1.6.1_x64-portable.zip`，随附 SHA256 与法律/源码材料。具体校验值与验收范围以本次 `docs/VALIDATION-1.6.1.md` 和实际分发目录为准。

macOS 当前仅支持 mihomo、不支持 Otter；Android 当前仅支持单个 Otter 节点。本次 Windows 构建不代表新增 macOS / Android 安装包已通过验收。

构建与发布流程见 `docs/RELEASE.md`。受控 CI 继续要求真实上游校验、法律/源码资料及平台验收证据；本地候选与 GitHub 已发布状态分别记录。工作流不调用 GitHub API，在线发布通过普通网页完成。
