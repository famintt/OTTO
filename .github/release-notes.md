## OTTO {{TAG}}

基于 **mihomo** 内核的多平台代理客户端(Rust + Tauri 2 + React 18)。支持的协议：`vless` / `tuic` / `snell` / `anytls`，以及 `otter`（经官方 otter-client 二级内核桥接，订阅里夹带的 `otter://` 会被自动识别）。

**1.5.0 重点：支持 Clash 格式订阅（`?format=clash`），机场给的 `proxies:` 列表原样交给内核。**

### Windows（本页资产）

- 安装包：`{{SETUP}}`（{{SIZE}} MiB）
- SHA256：`{{SHA}}`
- 安装包内置 mihomo v1.19.34 与 otter-client v0.2.6，无需另装内核

### macOS（同一 Release 的 dmg，CI 单独构建）

| 资产 | 适用机型 |
| --- | --- |
| `OTTO_{{TAG}}_aarch64.dmg` | Apple Silicon（M1/M2/M3/M4…） |
| `OTTO_{{TAG}}_x64.dmg` | Intel Mac |

- **未签名、未公证**（无 Apple 开发者账号，CI 只做 ad-hoc 签名）：首次打开请右键 →「打开」，或执行
  `xattr -dr com.apple.quarantine /Applications/OTTO.app`
- 要求 macOS 11+；设置里打开「系统代理」会弹一次管理员密码框（走 `networksetup`），原值会备份并可还原
- TUN 虚拟网卡需要 root：用管理员 shell 启动或在终端 `sudo /Applications/OTTO.app/Contents/MacOS/OTTO`

### Android（arm64，同一 Release 的 APK）

| 资产 | 适用机型 |
| --- | --- |
| `OTTO_{{TAG}}_arm64.apk` | arm64 真机（Android 8.0 / minSdk 26 以上） |

- mihomo 以 `libmihomo.so` 打进 APK（Android 10+ 只允许从原生库目录执行二进制，Termux 同款做法），**内核不在应用私有目录、也不需要 root**
- 首次点「启动内核」会弹系统 VPN 授权；允许后由 `VpnService` 建隧道并把 fd 交给内核 → 全部 App 流量走代理
- otter 节点在手机上用官方 **JNI 库**（`libotter_android.so`）在进程内启动，不再需要 `otter-client` 子进程
- APK 用 CI 生成的临时密钥签名（未上架应用商店，安装时需允许未知来源）

### 安装（Windows）

1. 下载 `{{SETUP}}` 并运行（需要 WebView2，Win11 自带）
2. 打开「订阅」页，粘贴订阅链接或节点链接导入
3. 点右上角「启动内核」；需要接管全部流量时在「设置」里打开 TUN（建议以管理员身份运行）
4. otter 节点：订阅里带 `otter://` 链接就会自动出现在「代理」页（名字 `Otter` / `Otter 2` …），无需任何手工设置

### 1.5.0 变更

- **Clash 格式订阅**：订阅链接返回 `proxies:` 列表时（机场常见的 `?format=clash`），OTTO 直接把每条 proxy 原样并进生成的 `config.yaml`，因此 vmess / hysteria2 / ss / trojan / snell v5-v6 等 OTTO 自己没有解析器的协议也能正常用；节点字段（ws-opts、reality-opts、obfs-opts、skip-cert-verify …）全部保留，重名自动加序号，整份配置被 base64 包一层也支持
- **导入错误更可诊断**：解析不到节点时不再一律「没有可识别的节点」，而是区分「这是 sing-box 格式，请加 `?format=clash`」「返回的是 JSON」等情况
- 订阅页提示文案补充 Clash 形式；`Profile` 增加 `clash_yaml` 保存原文，内核重启/切换配置时重新解析

### 1.4.0 变更

- **Android 内核落地**：mihomo 交叉编译（`-tags "with_gvisor cmfa"`，跳过需要 root 的 packages.xml 读取）后以 `libmihomo.so` 放进 APK 的 jniLibs，由 Rust 直接 exec 并照旧用 external-controller 管理
- **VpnService 接管全部流量**：`OttoVpnService` 建立 `tun0`（198.18.0.1/30、MTU 9000）后把 fd 传给内核的 `tun.file-descriptor`；应用自身 uid 走 `addDisallowedApplication` 避免回环
- **otter 走官方 JNI 库**：新增 `otter_android.rs` 与 `OttoOtter.kt`，进程内启 SOCKS5 并作为 `socks5` 出站注入内核配置
- **修复**：tun fd 泄漏（`detachFd` → 保留 `ParcelFileDescriptor`）、fd 的 `FD_CLOEXEC`、otter 首次启动的 socks 探活
- 新增 `scripts/build_android_cores.sh`（从源码构建 Android 内核与 otter JNI 库）与 `scripts/patch_android.py`（每次 `tauri android init` 后打补丁：jniLibs / gradle / Manifest / Kotlin / R8 keep 规则）

### 1.3.0 变更

- **桌面零回归重构**：窗口/命令/托盘逻辑从 `main.rs` 移到 `lib.rs`（`otto_lib`，crate-type 含 `staticlib`/`cdylib`），为移动端入口铺路；跨平台数据目录（Windows `%APPDATA%\OTTO`、macOS `~/Library/Application Support/com.famintt.otto`）
- **macOS 适配**：`networksetup` 接管/还原系统代理（提权走 osascript，原值备份）、LaunchAgent 开机自启、内核从 `OTTO.app/Contents/Resources/mihomo` 加载、新增 `release-macos.yml` 双架构 dmg CI
- **Android 骨架**：`tauri android init` + 移动端底部标签栏布局 + 手机尺寸截图脚本
- 系统要求：Windows 10/11 x64；macOS 11+（arm64 / x64）
