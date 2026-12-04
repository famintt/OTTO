# OTTO 1.6.0 Windows 验证记录

日期：2026-12-04。范围：基于 OTTO 1.5.0 和提供的审计改进，验证 1.6.0 Windows 安装器、Portable、订阅节点选择与生产配置。本记录区分自动化验证、本机启动验证和正式发布条件。

## 已完成的检查

| 检查 | 结果 | 覆盖范围 |
| --- | --- | --- |
| Windows 原生 Rust `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib` | 68/68 通过 | 协议解析、生命周期、持久化、系统代理恢复策略、Portable 标记及空格路径 |
| 前端 `pnpm test` | 40/40 通过 | 订阅显示、隐私、控制器失败、停机预选及交互状态 |
| Python `python -W error -m unittest discover -s scripts -p test_*.py -v` | 22/22 通过 | 校验失败不覆盖内核、ZIP 路径与架构、资源完整性、NSIS hooks 实际编译 |
| Android 桥合约 `cargo test --manifest-path scripts/android/Cargo.toml --locked --target-dir src-tauri/target/android-contracts` | 3/3 通过 | 桌面状态与 Kotlin/JNI 撤销、generation 合约；不代表 Android 实机通过 |
| `bash -n` 与 `shellcheck` | 通过 | Debian WSL 中检查两个 Android 构建/签名脚本 |
| `python scripts/release_tools.py config` | 通过 | Windows/macOS/Android 生产 CSP、IPC 及调试参数检查 |
| `python scripts/release_tools.py sources` | 通过 | 精确上游 commit 与来源记录；不等同于法律审查或可重现构建 |
| 纯 Rust clippy（correctness / suspicious） | 通过 | `cargo clippy --manifest-path core-tests/Cargo.toml --locked --all-targets -- -D clippy::correctness -D clippy::suspicious`；仍有非阻断的风格建议 |

精确编辑可能保留文件时间戳，因此最终原生检查前执行 `cargo clean --manifest-path src-tauri/Cargo.toml -p otto`，确认日志重新编译 `otto v1.6.0`。未把旧增量缓存的测试结果当作最终源码验证。

## 构建与 Portable 启动

- 最终 Windows 构建通过：`pnpm tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis -- --locked`，包含最终前端 `tsc --noEmit` 与 Vite 构建；NSIS 实际产物约 20.45 MiB。
- 纯 Rust 核心包装测试 65/65 通过；仅格式化 `core-tests/lib.rs`，随后 `rustfmt --check --config skip_children=true core-tests/lib.rs` 通过，未递归修改生产源。
- Portable 构建通过，ZIP 28,896,387 字节；结构/CRC、三个 EXE 的输入哈希、版本资源 1.6.0.0 均通过。
- 真实 Portable 启动通过：含空格的解压路径、不同当前工作目录、程序旁创建 `data/state.json`、空白订阅、系统代理/TUN/自启动默认关闭、启动后持续运行；终止测试自身进程树后，安装版状态文件哈希保持不变。
- 下载目录：`release-candidate/windows-portable/`；包含安装器、Portable ZIP、`SHA256SUMS.txt` 和 `portable-smoke.json`。

| 产物 | SHA-256 |
| --- | --- |
| `OTTO_1.6.0_x64-setup.exe` | `feb04f37b1eaec75b9263d7aec6a214b7e2f15529e2b64d92d77b3a179040f4e` |
| `OTTO_1.6.0_x64-portable.zip` | `f133293515ae34b4d51f1c73277576fbc03560d98910c14ecc366127a4bcb504` |

Portable 启动检查使用 `scripts/smoke_windows_portable.py`：解压到含空格的临时路径，从不同的当前目录启动真实 EXE，检查 1.6.0.0 版本资源、三个 EXE 与构建输入的 SHA-256、空白 data 目录、本地 state.json、默认关闭系统代理/TUN/自启动，以及安装版状态文件未变化。只终止测试自己创建的进程树，不导入或连接用户订阅。

## 行为范围

- 全新 Windows 安装且存在 D 盘时默认 `D:\Program Files\OTTO`；保留显式 `/D=` 与已注册旧版目录，缺少 D 盘时使用 Tauri 的用户目录回退。安装仍为 currentUser，已有版本原位升级不跨注册表 hive。
- 有 `portable.flag` 的完整解压目录使用 EXE 旁 `data`；显式 `OTTO_DATA_DIR` 优先。安装版仍使用原 AppData 数据。迁移只复制 state.json，旧版仅有 settings.json/profiles.json 时只复制这两份，避免迁入旧系统代理恢复记录。
- 已启用订阅的停机节点预览与启动配置共用命名，处理 URI、Clash、Otter 之间的重名与保留名。预选按订阅持久保存，启动后沿用；自动测速组不接受手动切换。
- SS、VMess、Hysteria2/hy2 与已有 URI 支持一起测试。Clash 内联 proxies 保留协议扩展字段交由随包内核验证。仅 proxy-providers 的配置给出需内联 proxies 的明确提示，未实现 provider 下载，也未把它报告为空订阅。

## 尚未覆盖与正式发布条件

- 未执行真实安装、跨目录升级、卸载或改动系统代理；NSIS 编译通过不能代替这些实机验收。
- 未连接用户的真实订阅/节点做端到端连通验证，未验证 macOS/Android 安装或设备。
- `python scripts/release_tools.py materials windows --candidate` 仍拒绝通过：项目与 Otter 的项目级许可证缺失，三个组件的交付审查仍待完成；未伪造许可证、独立摘要或审批记录。具体材料与对应源码缺项见 `release-materials/REVIEW-GAPS.md`。
- 本机交付按候选包标识；不将本机构建描述为 GitHub Release 已发布。
