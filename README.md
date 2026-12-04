# OTTO

基于 **mihomo** 内核的 Windows 桌面代理客户端。界面参考 [Bettbox](https://github.com/appshubcc/Bettbox) 的卡片式分栏布局(侧边图标栏 + 卡片流),内核用 mihomo,外壳与全部 UI 用 **Rust + Tauri v2 + React 18 + TypeScript** 实现。

![首页(浅色)](docs/home.png)

> **OTTO 1.6.8（Windows 安装器修复）**：修复选择“安装前卸载”时旧卸载器结束自身、遗留旧程序而报“无法卸载”的问题。旧卸载器从独立临时目录运行并同步等待，升级保留订阅和设置；后续卸载只清理本安装目录内的 OTTO 与内核进程。保留 1.6.7 的 TUN、节点选择和测速修复，Portable 继续使用 1.6.7。安卓同期修复：内核停止时延迟测试只跳过 Otter 节点而不再整批失败，启动内核时只启用一个 Otter 节点，并补上 Otter JNI 缺失的 isActive 校验。基于 mihomo v1.19.34，Windows 另带 Otter v0.2.6 桥接；macOS 当前仅支持 mihomo，Android 使用 mihomo 与 Otter JNI。验证范围见 [安装器验收记录](docs/VALIDATION-1.6.8.md) 与 [1.6.7 功能验收记录](docs/VALIDATION-1.6.7.md)。

## 下载安装

下载已发布版本请到 [Releases](https://github.com/famintt/OTTO/releases)。本地 Windows 构建包含 1.6.8 安装版与 1.6.7 Portable；本地产物和实际发布状态以发布记录为准：

| 平台 | 资产 | 说明 |
| --- | --- | --- |
| Windows 10/11 x64 安装版 | `OTTO_1.6.8_x64-setup.exe` | 全新安装默认 `D:\Program Files\OTTO`；已有安装保留原位置，安装前自动结束运行中的实例；TUN 需要管理员权限 |
| Windows 10/11 x64 Portable | `OTTO_1.6.7_x64-portable.zip` | 解压到可写目录，运行 `OTTO.exe`；自带两个内核，数据存放在程序旁 `data/` |
| macOS 11+ (Apple Silicon / Intel) | 历史 DMG / 对应架构自行构建 | 仅 mihomo；未做 Apple 公证；本次 Windows 验证不能替代 macOS 验收 |
| Android 8.0+ arm64 | `OTTO_1.6.8_android-arm64.apk`（另有 universal 包） | 已在 MuMu 模拟器验证安装、启动内核与 32 节点延迟测试；VPN 与真机仍需验收，Android 一次只启用一个 Otter 节点 |

安装器允许自定义路径。没有 D 盘时回退到当前用户可写的安装位置；`D:\Program Files` 受权限保护时请选择可写目录或以管理员身份安装。安装版继续使用 `%APPDATA%\OTTO`，升级保留订阅和设置。Portable 须完整解压，保留 `portable.flag`、两个核心和 `legal/`；首次使用不会自动复制安装版数据，迁移方法见下方「数据位置」。

macOS 系统代理走 `networksetup` 提权。系统代理接管会记录原值及本会话应用值，只有系统值仍匹配本会话时才尝试恢复；失败会保留恢复记录。

## 特性

- **内核托管**:自动生成 `config.yaml`、拉起/停止 mihomo、stdout/stderr 实时转发到「日志」页、版本探测、内存与流量采样、看门狗自动重启(5 次退避)、退出时回收子进程
- **首页仪表盘**:实时上/下行速度面积图(60 秒)、系统代理与 TUN 开关、出站模式(规则/全局/直连)、活跃连接数、流量环形统计、内核内存、启动时间、网络检测
- **代理页**：显示当前启用订阅的策略组和节点；内核停止时可预选节点或直接测试延迟，启动后自动应用选择；测速最多并发 16 个节点，结果按订阅与代理组隔离；节点去重命名与生成的内核配置保持一致
- **订阅页**：支持订阅 URL、单条分享链接、明文或 Base64 URI 列表、Clash YAML（`proxies:`）；支持多协议混合、持久化及手动更新。Clash 节点完整保留协议字段交给 mihomo；无法解析到可用节点的订阅会给出错误
- **Otter 协议桥接（Windows / Android；macOS 当前不支持）**:mihomo 本身不支持 otter 的私有握手,OTTO 托管官方 `otter-client.exe` 作二级内核,把它开出的本地 SOCKS5 并入「Otter」出站,与其它协议共用分组与分流规则。**otter 节点完全由订阅驱动**:订阅里夹带的 `otter://` 链接会在导入/启用配置时自动识别并拉起(Windows 一条链接一个实例；Android 当前只支持单 Otter 节点，多节点明确拒绝),切换到不含 otter 的配置会自动停掉;设置页只展示二级内核状态,不再需要手工粘贴链接
- **连接 / 规则 / 日志**:直接映射 mihomo 的 `/connections`、`/rules` 与日志流
- **系统集成**:系统代理(Windows:HKCU Internet Settings + `InternetSetOption` 广播;macOS:`networksetup` + osascript 提权;两边都备份原值可还原)、开机自启(Windows 注册表 Run / macOS LaunchAgent)、托盘图标与菜单(仅桌面)、关闭窗口收进托盘、TUN 虚拟网卡
- **主题**:浅色 / 深色两套设计变量,即时切换并持久化

## 支持的协议

**完整协议支持以随包 mihomo 的能力为准。** Clash 格式会保留每个出站的完整字段，支持 Shadowsocks、ShadowsocksR、VMess、VLESS / Reality、Trojan、Hysteria / Hysteria2、TUIC、Snell、AnyTLS、WireGuard、SSH、SOCKS、HTTP 等该内核支持的协议及传输选项。Otter 由独立核心桥接。

分享链接由 OTTO 单独解析，覆盖以下常见格式；其他协议或较新参数请优先使用服务商提供的 Clash 订阅：

| 协议 | 分享链接 / 导入方式 |
| --- | --- |
| Shadowsocks | `ss://`（SIP002 / Base64）或 Clash |
| VMess | `vmess://`（Base64 JSON）或 Clash |
| VLESS / Reality | `vless://` 或 Clash |
| Trojan | `trojan://` 或 Clash |
| Hysteria2 | `hysteria2://` / `hy2://` 或 Clash |
| TUIC | `tuic://` 或 Clash |
| Snell | `snell://` 或 Clash |
| AnyTLS | `anytls://` 或 Clash |
| Otter | `otter://`；Windows 子进程 / Android JNI → 本地 SOCKS5 → mihomo；macOS 暂不支持 |
| 其他 mihomo 协议 | Clash `proxies:`，保留原始节点字段 |

### 订阅格式

支持以下订阅形式。导入后启用对应配置，即可在代理组页面查看节点；不必先启动内核即可选择节点、测试延迟。Windows 停机测速使用独立内核，测试结束自动退出；Android 的 Otter 节点需要先启动主内核后测试。

| 形式 | 例子 | 处理方式 |
| --- | --- | --- |
| URI 列表（Base64 或明文） | `ss://…`、`vmess://…`、`hy2://…` 等逐行混合 | OTTO 解析常见协议并生成出站；不支持的格式请改用 Clash |
| Clash 配置（YAML） | 正文含 `proxies:` 列表，部分服务商使用 `?format=clash` | 节点及其协议参数完整交给 mihomo；协议覆盖范围最广 |

Clash 形式会连同节点自身的全部字段(ws-opts、reality-opts、obfs-opts、skip-cert-verify… )一起保留;重名节点自动加序号。整份配置被 base64 包一层也支持。

## 截图

| 代理组与节点 | 配置与订阅 |
| --- | --- |
| ![代理](docs/proxies.png) | ![订阅](docs/profiles.png) |

| 设置 | 深色主题 |
| --- | --- |
| ![设置](docs/settings.png) | ![深色](docs/home-dark.png) |

Android 历史 MuMu 模拟器截图（Android 15 / x86_64；钥匙图标只说明 VpnService 存在，不能证明实际流量转发成功）：

![Android](docs/android-emulator.png)

## 目录结构

```
OTTO/
├── src/                       # 前端(React + TS)
│   ├── pages/                 # 首页 / 代理 / 订阅 / 连接 / 规则 / 日志 / 设置
│   ├── components/ui.tsx      # Card / Toggle / Segmented / Sparkline / Ring / Icons
│   ├── ipc.ts                 # invoke 封装 + 类型 + 字节/时长格式化
│   └── styles/                # tokens.css(浅/深主题)+ app.css
├── src-tauri/                 # Rust 外壳
│   ├── src/main.rs            # 桌面入口(5 行):调用 lib.rs 的 run()
│   ├── src/lib.rs             # 命令注册、托盘、窗口行为、启动流程(mobile_entry_point)
│   ├── src/core.rs            # mihomo 生命周期、配置生成、external-controller 客户端、看门狗
│   ├── src/proxy.rs           # 常见 URI → mihomo outbound 映射 + 单元测试
│   ├── src/otter.rs           # otter 桥接:托管 otter-client.exe(import/run)+ SOCKS 就绪探测
│   ├── src/state.rs           # 设置/订阅/日志/运行时状态
│   ├── src/sysproxy.rs        # 系统代理(注册表 + wininet 广播)
│   └── src/autostart.rs       # 开机自启(注册表 Run)
├── core/mihomo.exe            # mihomo v1.19.34(打包时作为资源嵌入)
├── core/otter-client.exe      # 官方 otter-client v0.2.6(打包时作为资源嵌入)
├── scripts/                   # 打包/截图/调试辅助脚本
└── docs/实施方案.md            # 设计与里程碑
```

## 开发

```powershell
pnpm install
pnpm dev                 # 只跑前端,浏览器打开 http://127.0.0.1:5183
pnpm tauri dev           # 完整桌面应用(需要 Rust + MSVC + WebView2)
pnpm tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis
python scripts/build_windows_portable.py   # 由 release/OTTO.exe 组装 Portable ZIP
```

验证工具链：Rust 1.100.1、Node 20+、pnpm 9.15.9、Python 3.11+；Windows 完整应用还需要 MSVC Build Tools 与 WebView2。PR 检查通过独立 `core-tests` crate 测生产解析、生命周期、持久化与代理策略源码，无需下载或伪造生产核心。

```bash
npx --yes pnpm@9.15.9 install --frozen-lockfile
npx --yes pnpm@9.15.9 exec tsc --noEmit
npx --yes pnpm@9.15.9 test
npx --yes pnpm@9.15.9 build
cargo test --manifest-path core-tests/Cargo.toml --locked
python scripts/release_tools.py config
python -m unittest discover -s scripts -p test_release_tools.py -v
```

完整 Tauri 构建继续要求真实平台资源。资源缺失时应补齐经可信校验的核心，不能放空文件绕过。发布候选包和待补证条件见 [发布验收说明](docs/RELEASE.md)。

内核查找顺序:`<exe 目录>/mihomo.exe` → `<exe 目录>/core/mihomo.exe` → `<exe 目录>/resources/mihomo.exe` → `%APPDATA%\OTTO\work\mihomo.exe`。开发期把 `core/mihomo.exe` 复制到 `src-tauri/target/debug/` 即可被识别。

## Android

同一份前端 + 同一份 Rust 逻辑直接跑在手机上,两处平台差异:

1. **内核**:mihomo 交叉编译后以 `libmihomo.so` 的名字打进 APK 的 `jniLibs`
   —— Android 10+ 禁止执行应用私有目录里的文件,但**原生库目录仍然可执行**(Termux 同款做法),
   所以内核不需要改写成 Go 移动库。内核用 `-tags "with_gvisor cmfa"` 编译:
   默认 android 构建会尝试读 `/data/system/packages.xml` 拿应用列表(需要 root),cmfa 构建跳过该步骤。
2. **TUN**:由 `VpnService`(`scripts/android/OttoVpnService.kt`)建立,把 `ParcelFileDescriptor` 的 fd
   传给内核配置的 `tun.file-descriptor`,并把应用自身 uid 加入 `addDisallowedApplication`,
   避免内核/otter 的对外连接被自己的隧道吃掉。第一次开启会弹系统「VPN 连接请求」。
3. **otter**:Android 上不再起 `otter-client` 子进程,改用官方 JNI 库
   `libotter_android.so` + `io.otterproxy.android.OtterProxy`(vendor 在 `scripts/android/otter/`),
   由 `OttoOtter.kt` 在进程内启动,返回本地 SOCKS 端口交给内核当 socks5 出站。

```bash
# 依赖:JDK 17、Android SDK(platforms;android-37.0 / build-tools;37.0.0 / ndk;29.0.14206865)
npx tauri android init                                   # 生成 src-tauri/gen/android(gitignore)
python scripts/patch_android.py                          # 内核/otter 进 jniLibs + gradle/Manifest 补丁 + Kotlin
npx tauri android build --apk --debug --target x86_64    # 模拟器;真机改成 aarch64
```

`core/android/` 需要事先准备好(已 gitignore,由 `scripts/build_android_cores.sh` 从源码构建):
`mihomo-{amd64,arm64}` 与 `otter/{x86_64,arm64-v8a}/libotter_android.so`。
历史模拟器记录见 [实施方案](docs/实施方案.md) §17、§18；本次没有新增真机验证。Android 构建统一使用 `ANDROID_NDK_HOME`，兼容 `NDK_HOME` 但二者冲突时失败；源码提交由可信清单固定。

### 调试技巧

- 生产配置没有 CDP 参数，也不关闭 WebView2 安全功能。普通开发使用 `pnpm tauri dev` 的开发工具。
- 仅本机确需 CDP 时，显式执行 `pnpm tauri dev --config src-tauri/tauri.dev.conf.json`；这个独立配置才启用 9412，禁止用于发行构建。
- 本机 CDP 调试期间可用现有 `tauri_eval.mjs` / `tauri_shot.mjs`；生产验收应检查实际 WebView2 命令行和 9412 端口。

## 数据位置

| 内容 | 路径 |
| --- | --- |
| 设置、订阅与节点 | `%APPDATA%\OTTO\state.json`（schema 1，原子写入；旧两文件首次迁移后保留） |
| 生成的内核配置 | `%APPDATA%\OTTO\work\config.yaml` |
| 系统代理备份 | `%APPDATA%\OTTO\sysproxy-backup.json` |
| Portable 设置、订阅与节点 | `<OTTO.exe 所在目录>\data\state.json` |
| Portable 内核配置 / 代理备份 | 同一 `data/` 下的 `work/config.yaml` / `sysproxy-backup.json` |

数据目录优先级：显式 `OTTO_DATA_DIR` → 程序旁存在 `portable.flag` 时使用 `data/` → 平台常规数据目录。Portable 可随整个解压目录移动。安装版迁移到 Portable 时，先正常退出 OTTO，再将 `%APPDATA%\OTTO\state.json` 复制到 `data/`；旧版只有 `settings.json` / `profiles.json` 时可复制这两份让新版本迁移。不要迁移旧的系统代理备份或生成的工作配置。

控制端口(默认 9090)与混合端口(默认 7890)被占用时会自动向后顺延,并在日志里提示实际端口。external-controller 只监听 `127.0.0.1`,secret 每次内核运行会话随机生成，不写入公开设置响应。

## 已知限制

- **Otter 节点需要二级内核**:otter 是私有协议,mihomo 不直接支持。OTTO 靠安装包内的 `otter-client.exe` 桥接;若该文件缺失,`otter_start` 会返回「未找到 otter-client.exe」并在日志提示。otter 链接只从当前配置的订阅里读取(不再提供手填入口);Windows 每条链接一个进程，本地 SOCKS 端口从 17800 起自动顺延(最多顺延 400 个)；Android JNI 当前仅支持一个 Otter 节点，多节点会失败，待原生多句柄方案完成真实双出口验收。
- **TUN 需要管理员权限**:非管理员启动内核时 mihomo 无法创建虚拟网卡,日志会给出可读错误。建议以管理员身份运行,或先只开系统代理。
- 强杀进程(kill -9 / 任务管理器结束进程树失败)可能残留 mihomo 子进程;正常退出与托盘「退出」都会回收。若发现端口被占,先结束遗留的 `mihomo.exe`。
- **平台范围**：macOS 目前仅支持 mihomo，不包含 Otter 运行时；需要 Otter 的配置应明确失败。Android 的历史模拟器结果不能替代本次 ARM64 真机的授权拒绝、撤销、TUN 切换、断网与升级验收。iOS 只有骨架，不在本次可分发范围内。
- **macOS 未签名/未公证**(无 Apple 开发者账号):dmg 由 CI 以 ad-hoc 签名构建,首次打开需右键「打开」;TUN 需要 sudo 权限,mihomo 从管理员 shell 启动才能建虚拟网卡。

## 里程碑

| 阶段 | 内容 | 状态 |
| --- | --- | --- |
| M0 | Tauri + React 骨架、七页布局、设计变量 | ✅ |
| M1 | 内核托管、配置生成、日志流、看门狗 | ✅ |
| M2 | 常见 URI / 全量 Clash 出站、订阅导入更新、代理页选择与延迟 | ✅ |
| M3 | 首页可视化(速度曲线、环形、连接数、内存) | ✅ |
| M4 | 系统代理、TUN、开机自启、托盘、关闭收托盘 | ✅ |
| M5 | NSIS 候选包、PR 检查、发布门禁与文档 | 待安装包/法律资料补证 |
| M6 | 三端骨架:lib.rs 拆分、macOS 配置与 dmg CI、Android 工程与移动布局 | ✅ |
| M7 | Android：mihomo / VpnService / Otter JNI 接入 | 本次真机与固定证书升级验收待补证 |
| M8 | iOS 代码就绪(无 Apple 账号,仅编译通过) | ⏳ |

设计与决策细节见 [docs/实施方案.md](docs/实施方案.md)。

## 许可

历史文档声明过 MIT / GPL-3.0，但仓库尚缺足以完成本次分发审查的完整许可证、版权通知及对应源码交付材料。这里不推定新的授权，也不补写未经确认的权利人。维护者须根据实际分发版本完成 [资料清单](docs/release-materials/README.md)，并在 `.github/release-materials.json` 记录审查证据；未完成时发布门禁失败。
