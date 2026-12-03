## OTTO {{TAG}}

基于 **mihomo** 内核的多平台代理客户端(Rust + Tauri 2 + React 18)。支持的协议：`vless` / `tuic` / `snell` / `anytls`，以及 `otter`（经官方 otter-client 二级内核桥接，订阅里夹带的 `otter://` 会被自动识别）。

**1.3.0 重点：走向多平台。**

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

### Android（预览，未随本页发布）

M6.0 骨架已合并：Tauri 2 Android 工程可构建、界面按手机重排为底部标签栏。**内核尚未以库方式嵌入**（Android 10+ 禁止执行应用私有目录下的可执行文件），mihomo 的嵌入版与 otter 的 JNI 库接入正在进行，完成后会单独发 APK。

### 安装（Windows）

1. 下载 `{{SETUP}}` 并运行（需要 WebView2，Win11 自带）
2. 打开「订阅」页，粘贴订阅链接或节点链接导入
3. 点右上角「启动内核」；需要接管全部流量时在「设置」里打开 TUN（建议以管理员身份运行）
4. otter 节点：订阅里带 `otter://` 链接就会自动出现在「代理」页（名字 `Otter` / `Otter 2` …），无需任何手工设置

### 1.3.0 变更

- **桌面零回归重构**：窗口/命令/托盘逻辑从 `main.rs` 移到 `lib.rs`（`otto_lib`，crate-type 含 `staticlib`/`cdylib`），为移动端入口铺路；跨平台数据目录（Windows `%APPDATA%\OTTO`、macOS `~/Library/Application Support/com.famintt.otto`）
- **macOS 适配**：`networksetup` 接管/还原系统代理（提权走 osascript，原值备份）、LaunchAgent 开机自启、内核从 `OTTO.app/Contents/Resources/mihomo` 加载、新增 `release-macos.yml` 双架构 dmg CI
- **Android 骨架**：`tauri android init` + 移动端底部标签栏布局 + 手机尺寸截图脚本
- 系统要求：Windows 10/11 x64；macOS 11+（arm64 / x64）
