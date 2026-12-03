# OTTO macOS 版可行性调研（可执行结论）

> 工程：D:/AI/DSH/OTTO（Tauri v2 + Rust + React 18，v1.2.1，已发 Windows NSIS，内置 mihomo 内核）
> 调研方式：仅 git/raw.githubusercontent.com/网页/releases 直链核实，**未调用任何 GitHub REST/GraphQL API**。

## 0. 一页结论表

| # | 问题 | 结论 | 硬依据 |
|---|---|---|---|
| 1 | Windows 上能否产出 macOS 版 | **不能**（裸二进制理论上要 osxcross，.app/.dmg 绝对不行） | Tauri 官方文档原文 "run the tauri build command **in a Mac computer**"；bundle 阶段调 hdiutil/codesign/iconutil（macOS 独有）；签名受 Apple T&C 限制只能在 Apple 设备 |
| 2 | GitHub Actions macos-latest 构建 | **可行，且是唯一现实路径** | tauri-action 官方模板即 macos-latest + `--target aarch64-apple-darwin`；`macos-latest` 现在是 **macOS 26 arm64** |
| 3 | 无 Apple Developer（$99）能否发 dmg | **能发，但用户必须手动放行** | Tauri 签名文档 Ad-Hoc 段：`"signingIdentity": "-"`，并明说 "Ad-hoc code signing does not prevent MacOS from requiring users to whitelist the installation in their Privacy & Security settings" |
| 4 | 系统代理 | networksetup 三件套 + osascript 提权（普通进程**不保证**成功） | networksetup man："requires at least admin privileges to change network settings … then root privileges are required" |
| 5 | 开机自启 | LaunchAgent plist（`~/Library/LaunchAgents`）优先；SMAppService 需有效签名 | tauri-plugin-autostart 的 `MacosLauncher::{LaunchAgent, AppleScript}` |
| 6 | 托盘 / 隐藏 Dock | Tauri tray → NSStatusItem（要 template 图）；`LSUIElement` 或 `ActivationPolicy::Accessory` | Tauri `set_activation_policy` 默认 Regular，示例给 Accessory |
| 7 | TUN 需 root | **必须提权**（osascript 每次授权 或 签名的 LaunchDaemon helper） | mihomo wiki "MacOS 设备只能使用 utun 开头的网卡名"；clash-party 项目实测用 osascript 提权 |
| 8 | mihomo darwin asset | `mihomo-darwin-arm64-v1.19.34.gz` / `mihomo-darwin-amd64-v1.19.34.gz`，**无 universal** | releases/expanded_assets/v1.19.34 页面核实（118 个 asset） |
| 9 | 工作量 | MVP（代理+托盘+自启，无 TUN）**3–4 人日**；完整 TUN 体验 **+5–8 人日 + $99** | 见第 7 节风险 |

---

## 1. Windows 上构建 macOS：为什么不行

**结论：不行。** 三层阻断，逐层都不成立：

1. **链接层**：`rustup target add aarch64-apple-darwin` 在 Windows 上装得上，但链接需要 macOS SDK（`libSystem.tbd`、CoreFoundation、WebKit、objc2 绑定的头）+ ld64。Windows 上没有 ld64，只能用 osxcross 打包 Xcode SDK —— 而 Apple EULA 限制 SDK 仅在 Apple 硬件上使用。
2. **打包层**（这是硬墙）：Tauri 的 macOS bundler 在 `crates/tauri-bundler/src/bundle/macos/` 里直接 spawn macOS 系统工具：`bundle_dmg.sh`（内部 `hdiutil` + Finder AppleScript）、`codesign`、`iconutil`、`plutil`、`ditto`。Windows 上一个都没有，`pnpm tauri build` 走到 bundle 阶段必失败。
3. **签名/公证层**：`codesign` 与 `notarytool` 只在 macOS 存在；Tauri 签名文档明确签名需在 Apple 设备上完成（Apple T&C）。就算用 osxcross 产出裸 `OTTO` 可执行文件，也无法签名、无法打 dmg、无法在本机运行验证（WKWebView 在 Windows 无对应实现）。

**唯一可行路径：GitHub Actions `macos-latest`（免费额度见风险表）。**
备选（不推荐）：租 Mac（MacStadium / AWS mac2 / 阿里云 mac 机型）自建 runner；或本地黑苹果（合规与维护成本高）。

---

## 2. GitHub Actions 上构建 Tauri v2 macOS 产物

### 2.1 版本矩阵（本次核实）

| 组件 | 版本/取值 | 备注 |
|---|---|---|
| runner | `macos-latest` = **macOS 26 arm64** | runner-images README：macOS 26 Arm64 的 label 是 `macos-latest`/`macos-26`；x64 是 `macos-26-intel`/`macos-latest-large`（large = 计费） |
| Rust | stable（Cargo.toml 要求 `rust-version = "1.77"`） | `dtolnay/rust-toolchain@stable` + `targets:` |
| Tauri CLI | `@tauri-apps/cli ^2.1.0`（配置 schema `2.13.0`） | `bundle.targets` 支持 `app`/`dmg` |
| Node / pnpm | 20 / 9 | 沿用现有 CI |
| Xcode | runner 预装，无需手装 | 交叉编译 x86_64 也用同一 SDK |
| mihomo | v1.19.34 | `mihomo-darwin-arm64-v1.19.34.gz`、`mihomo-darwin-amd64-v1.19.34.gz` |
| otter-proxy | v0.2.6 | `otter-proxy-darwin-aarch64.tar.gz`、`otter-proxy-darwin-x86_64.tar.gz`（内含 `otter-client`，**无 .exe**） |

### 2.2 三种 target 策略

| 策略 | 命令 | 产物 | 评价 |
|---|---|---|---|
| arm64 单发 | `pnpm tauri build --target aarch64-apple-darwin` | `OTTO_1.2.1_aarch64.dmg` | 覆盖 M 系列（绝大多数新机） |
| x86_64 单发 | `pnpm tauri build --target x86_64-apple-darwin` | `OTTO_1.2.1_x64.dmg` | 在 arm64 runner 上交叉编译即可，**不用**额外 runner |
| universal | `--target universal-apple-darwin` | `OTTO_1.2.1_universal.dmg` | **不推荐**：要求内核也有 universal 版，而 mihomo 官方**没有** universal asset；需 `lipo` 合并两个内核 + 运行时无法感知架构，收益低 |

**推荐：两个 target 各出一份 dmg**（同 runner 矩阵，成本最低，用户按机型下载或官网自动选）。

### 2.3 产出路径（由 bundler 源码确定）

```
src-tauri/target/aarch64-apple-darwin/release/bundle/macos/OTTO.app
src-tauri/target/aarch64-apple-darwin/release/bundle/dmg/OTTO_1.2.1_aarch64.dmg
src-tauri/target/x86_64-apple-darwin/release/bundle/dmg/OTTO_1.2.1_x64.dmg
```
dmg 命名规则来自 `crates/tauri-bundler/src/bundle/macos/dmg/mod.rs`：`format!("{productName}_{version}_{arch}")`，arch ∈ `x64 | aarch64 | universal`；.app 在 `bundle/macos/`，dmg 在 `bundle/dmg/`。

### 2.4 tauri.conf.json 的 macOS 段（关键：不要写死在主配置里）

主配置里 `bundle.targets: ["nsis"]` 在 macOS 上会尝试 nsis 而失败。**用平台配置 `src-tauri/tauri.macos.conf.json` 深合并覆盖**（也可 CI 里 `--config src-tauri/tauri.macos.conf.json`）：

```json
{
  "bundle": {
    "targets": ["app", "dmg"],
    "icon": ["icons/icon.icns", "icons/icon.png"],
    "category": "Utility",
    "resources": { "../core/mihomo": "mihomo", "../core/otter-client": "otter-client" },
    "macOS": {
      "minimumSystemVersion": "11.0",
      "signingIdentity": "-",
      "hardenedRuntime": true,
      "entitlements": "entitlements.plist",
      "dmg": { "windowSize": { "width": 660, "height": 400 }, "appPosition": { "x": 180, "y": 170 }, "applicationFolderPosition": { "x": 480, "y": 170 } }
    }
  }
}
```

字段核实（schema.tauri.app/config/2，$id 2.13.0）：
- `bundle.category` 是 **bundle 级**字段，取值含 `Utility`/`DeveloperTool`/`Productivity`…（不是 macOS 子字段）；OTTO 用 `Utility`。
- `macOS.minimumSystemVersion` 默认 `"10.13"`；Apple Silicon 原生需 ≥11，建议 `"11.0"`。
- `macOS.hardenedRuntime` **默认 true**（schema 原文 `"default": true`）。
- `macOS.signingIdentity`：Ad-Hoc 就写 `"-"`；有证书时写 `Developer ID Application: Xxx (TEAMID)` 或环境变量 `APPLE_SIGNING_IDENTITY`。
- `macOS.entitlements`：`src-tauri/entitlements.plist`。
- dmg 可用 `background / windowSize / windowPosition / appPosition / applicationFolderPosition`。

`src-tauri/entitlements.plist`（直发最小集；**不要**开 app-sandbox，OTTO 要跑内核子进程和改系统代理）：
```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>com.apple.security.cs.allow-jit</key><true/>
  <key>com.apple.security.cs.disable-library-validation</key><true/>
</dict></plist>
```

### 2.5 完整 workflow（新增 `.github/workflows/release-macos.yml`）

```yaml
name: release-macos
on: { workflow_dispatch: {}, push: { tags: ["v*"] } }
jobs:
  macos:
    strategy:
      fail-fast: false
      matrix:
        include:
          - { target: aarch64-apple-darwin, arch: aarch64, mihomo: arm64 }
          - { target: x86_64-apple-darwin,  arch: x86_64,  mihomo: amd64 }
    runs-on: macos-latest          # macOS 26 arm64
    steps:
      - uses: actions/checkout@v4
      - uses: pnpm/action-setup@v4
        with: { version: 9 }
      - uses: actions/setup-node@v4
        with: { node-version: 20, cache: pnpm }
      - uses: dtolnay/rust-toolchain@stable
        with: { targets: "${{ matrix.target }}" }
      - uses: swatinem/rust-cache@v2
        with: { workspaces: "src-tauri -> target" }

      - name: Fetch + sign bundled cores
        shell: bash
        run: |
          set -euo pipefail
          curl -fL -o /tmp/mihomo.gz \
            https://github.com/MetaCubeX/mihomo/releases/download/v1.19.34/mihomo-darwin-${{ matrix.mihomo }}-v1.19.34.gz
          gunzip -f /tmp/mihomo.gz && install -m 755 /tmp/mihomo core/mihomo
          curl -fL -o /tmp/otter.tar.gz \
            https://github.com/<owner>/otter-proxy/releases/download/v0.2.6/otter-proxy-darwin-${{ matrix.arch }}.tar.gz
          tar -xzf /tmp/otter.tar.gz -C /tmp
          install -m 755 /tmp/otter-proxy-darwin-${{ matrix.arch }}/otter-client core/otter-client
          xattr -cr core/ || true
          codesign --force -s - core/mihomo core/otter-client   # Apple Silicon 必须

      - run: rm -f src-tauri/.cargo/config.toml
      - run: pnpm install --frozen-lockfile
      - run: pnpm tauri build --target ${{ matrix.target }} --config src-tauri/tauri.macos.conf.json
        env: { CI: "true" }
      - uses: actions/upload-artifact@v4
        with:
          name: OTTO-macos-${{ matrix.arch }}
          path: |
            src-tauri/target/${{ matrix.target }}/release/bundle/dmg/*.dmg
            src-tauri/target/${{ matrix.target }}/release/bundle/macos/*.app
```

> dmg 兜底：若 CI 上 `bundle_dmg.sh` 的 Finder AppleScript 报 `-1743`，先 `--bundles app` 出 .app，再手工 `hdiutil create -volname OTTO -srcfolder <OTTO.app> -ov -format UDZO OTTO_1.2.1_${{ matrix.arch }}.dmg`。

---

## 3. 无 Apple Developer Program（$99/年）时

**能做：** 出 **ad-hoc 签名**（`signingIdentity: "-"`）的 .dmg，用户可下载安装。
**不能做：** 消除 Gatekeeper 警告；公证（notarization）**强制**要求 Developer ID 证书 + Apple 账号（notarytool），免费/未签名账号完全不可用。

用户端实际表现与放行（macOS 15 Sequoia 起，**右键→打开 已被移除**，Apple 官方支持页现行流程）：

1. 双击 dmg → 拖入 Applications → 首次打开弹 **"Apple 无法验证 OTTO 是否包含恶意软件"**（或 "无法打开，因为 Apple 无法检查其是否包含恶意软件"）。
2. 系统设置 → **隐私与安全性** → 底部找到被拦记录 → **"仍要打开"** → 输入登录密码 → OK → 再双击图标 → 弹窗里再点 **"打开"**。
3. 若出现 **"OTTO 已损坏，无法打开，你应该将它移到废纸篓"**（ad-hoc 签名被 quarantine 触发），用终端：
   ```bash
   xattr -dr com.apple.quarantine /Applications/OTTO.app
   # 或先看属性：xattr -l /Applications/OTTO.app
   ```
4. 诊断命令（写进 FAQ）：
   ```bash
   spctl --assess --type execute -vv /Applications/OTTO.app   # 预期: rejected (no usable signature)
   codesign -dv --verbose=4 /Applications/OTTO.app            # 预期: Signature=adhoc
   codesign --verify --deep --strict /Applications/OTTO.app   # 预期: valid on disk
   ```

**降低摩擦的合规手段（无需 $99）：**
- 在下载页/README 首屏给出上面两条命令和 3 步截图；
- 发 Homebrew Cask，让用户 `brew install --cask --no-quarantine otto`（cask 会自动去掉 quarantine）；
- 提供 `install.sh`：`curl -fL <dmg> -o /tmp/o.dmg && hdiutil attach ... && cp -R ... && xattr -dr com.apple.quarantine /Applications/OTTO.app`。
- 自签名证书（`security create-keychain` 自制 CA）**无效**，Gatekeeper 仍判 untrusted。

---

## 4. 桌面集成的 macOS 等价实现

| 能力 | 现状（Windows） | macOS 方案 | 关键点 |
|---|---|---|---|
| 系统代理 | winreg 写 Internet Settings + `InternetSetOptionW(39/37)` 广播 | `networksetup -setwebproxy/-setsecurewebproxy "Wi-Fi" 127.0.0.1 7890` + `-setwebproxystate/-setsecurewebproxystate on`，并 `-setproxyautodiscovery "Wi-Fi" off` | 需**管理员**权限；"Require an administrator password to access system-wide preferences" 打开时需 **root** → 用 `osascript -e 'do shell script "…" with administrator privileges'` 提权；无 wininet 广播对应物，networksetup 立即生效 |
| 服务名探测 | — | `route -n get default` 取接口 → `networksetup -listallnetworkservices` 映射服务名（注意 "Wi-Fi"/"以太网"/USB 网卡） | 多网卡/切换网络要重设 |
| 读当前状态 | winreg 读 | `scutil --proxy`（只读方便）或 `networksetup -getwebproxy "Wi-Fi"` | 备份成 JSON 存 app_data_dir |
| 开机自启 | winreg `HKCU\...\Run` | **LaunchAgent**：`~/Library/LaunchAgents/com.famintt.otto.plist`（`RunAtLoad=true`，`ProgramArguments=/Applications/OTTO.app/Contents/MacOS/OTTO`）+ `launchctl bootstrap gui/$UID` | 全系统版本可用、不需签名；**SMAppService**（macOS 13+，`SMAppService.mainApp.register()`）更"现代"但要 app 被正确签名，ad-hoc 下易失败 → 建议先用 LaunchAgent（或直接用 `tauri-plugin-autostart` 的 `MacosLauncher::LaunchAgent`） |
| 托盘 | `TrayIconBuilder` + 菜单 | 同一 API 映射到 **NSStatusItem**（菜单栏）；必须用 **template image**（22×22 + `@2x` 44×44 单色 PNG）+ `icon_as_template(true)`，否则深色菜单栏下发黑/难看 | macOS 左键默认弹菜单；要"左键唤窗口"需 `show_menu_on_left_click(false)` 自行 `popup_menu` |
| 隐藏 Dock 图标 | 无（Windows 无 Dock） | 二选一：① `src-tauri/Info.plist` 写 `LSUIElement=true`（Tauri 会合并该文件）；② 运行时 `app.set_activation_policy(tauri::ActivationPolicy::Accessory)` | Accessory 后 Cmd+Tab 里也没有；需要正常窗口时临时切回 `Regular` + `activate` |
| 关窗行为 | `CloseRequested` → `prevent_close` + `hide` | 语义相同，macOS 上 `hide` 即"隐藏 app"，可再 `app.show()` | 无需改动 |
| TUN | mihomo tun，管理员 | **必须 root**：mihomo 在 macOS 建 `utun*` 接口 + 改路由表。方案 A（1 天）：用 `osascript … with administrator privileges` 以 root 单独拉起内核进程（GUI 仍普通用户），每次启动授权一次；方案 B（+3~5 天）：写 LaunchDaemon helper（`SMAppService.daemon` + Mach/XPC），**需 Developer ID 签名**（ad-hoc 注册不上） | 不做提权则日志报 `operation not permitted` / 无法创建 utun |

**networksetup 参考命令（写进 macos.rs）：**
```bash
networksetup -listallnetworkservices
networksetup -setwebproxy       "Wi-Fi" 127.0.0.1 7890
networksetup -setsecurewebproxy "Wi-Fi" 127.0.0.1 7890
networksetup -setwebproxystate  "Wi-Fi" on
networksetup -setsecurewebproxystate "Wi-Fi" on
networksetup -setproxyautodiscovery  "Wi-Fi" off
networksetup -getwebproxy "Wi-Fi"; networksetup -getsecurewebproxy "Wi-Fi"; scutil --proxy
```

---

## 5. mihomo 内核在 macOS 上

1. **asset 名称（网页核实，无 universal）**
   - `mihomo-darwin-arm64-v1.19.34.gz`（Apple Silicon）
   - `mihomo-darwin-amd64-v1.19.34.gz`（Intel）
   - 直链：`https://github.com/MetaCubeX/mihomo/releases/download/v1.19.34/<asset>`；gz 需 `gunzip`，解开后是**裸可执行文件**（无 .app，无扩展名）。
   - 另有 `amd64-compatible`/`amd64-v1|v2|v3`/`*-go12x` 变体，按老 CPU 兼容需要时才用。
2. **打包位置与定位**
   - `bundle.resources: { "../core/mihomo": "mihomo" }` → 落在 `OTTO.app/Contents/Resources/mihomo`。
   - 代码里**必须**用 Tauri 路径 API 定位，不能靠 `current_exe().parent()` 猜：
     ```rust
     let res = app.path().resource_dir()?;            // …/OTTO.app/Contents/Resources
     let core = res.join("mihomo");
     ```
   - 若想让它进 `Contents/MacOS/`（Tauri 会自动签名、保留执行位），改用 `bundle.externalBin`，命名规则 `"mihomo" + 后缀`：`mihomo-aarch64-apple-darwin` / `mihomo-x86_64-apple-darwin`，代码用 sidecar/shell 插件按 target 选。
3. **是否需要 chmod +x**：需要。git 不保存可执行位、CI 的 `install -m 755` 才是准的；打包后建议再 `chmod 755 "$APP/Contents/Resources/mihomo"` 兜底。
4. **Gatekeeper 影响**：Gatekeeper 只评估 **.app 整体**，不单独评估内部二进制；但 **Apple Silicon 强制每个 Mach-O 至少要有 ad-hoc 签名**，没有就 `Killed: 9`（"zsh: killed"）。所以 CI 必须 `codesign --force -s - core/mihomo core/otter-client`（或用 externalBin 交给 Tauri 签）。
5. **签名顺序坑（源码级）**：`tauri-bundler/src/bundle/macos/app.rs` 注释 "Sign frameworks and sidecar binaries first … signing must be done inside out"，但它只签 `frameworks` + `externalBin`，**不签 `bundle.resources` 里的文件** → 用 resources 方案必须自己在 CI 里 ad-hoc 签名。
6. otter 侧：darwin tar 内是 `otter-client`（无 .exe，0755），路径/命名要按平台切换（现有 `otter.rs:21 EXE_NAME = "otter-client.exe"`）。

---

## 6. Windows 专属代码 → macOS 替代 + cfg 隔离

| 位置（现有） | 现状 | macOS 替代 | 隔离建议 |
|---|---|---|---|
| `src-tauri/src/core.rs:10-12` | `core_name() -> "mihomo.exe"` | `"mihomo"` | `#[cfg(windows)] / #[cfg(target_os="macos")]` 两个 const |
| `src-tauri/src/core.rs:14-25` | `core_path()` 候选：exe目录/exe/core/exe/resources/state.work | 首个候选换成 `app.path().resource_dir()?`（Contents/Resources），其余保留 | 同上；建议抽 `fn core_candidates(app:&AppHandle) -> Vec<PathBuf>` |
| `src-tauri/src/core.rs:49-53, 123-128` | `creation_flags(0x0800_0000)`（CREATE_NO_WINDOW） | **无对应概念** | 保持 `#[cfg(windows)]` 包裹，macOS 侧什么都不做 |
| `src-tauri/src/core.rs:493-512` | `tasklist /FI "PID eq …" /FO CSV` 取内存 | `ps -o rss= -p <pid>`（KB）或 `libproc`/`sysinfo` crate | `#[cfg(windows)]` + `#[cfg(unix)]` 双实现；**建议直接用 `sysinfo` crate 一次跨平台** |
| `src-tauri/src/core.rs:514-517` | `#[cfg(not(windows))] -> 0` | 实现 macos 分支 | 同上 |
| `src-tauri/src/sysproxy.rs`（全文件 `cfg(windows)`） | winreg + `InternetSetOptionW` | 新 `sysproxy/macos.rs`：networksetup + osascript 提权 + `scutil --proxy` 备份 | 拆 `sysproxy/mod.rs`（trait/分发）+ `sysproxy/windows.rs` + `sysproxy/macos.rs` |
| `src-tauri/src/autostart.rs` | winreg `...\Run`，值名 "OTTO" | `~/Library/LaunchAgents/com.famintt.otto.plist` 写入/删除 + `launchctl bootstrap/bootout gui/$UID`；`enabled()` 检查 plist 存在 | 同上；或直接换 `tauri-plugin-autostart`（`MacosLauncher::LaunchAgent`）删掉自研代码 |
| `src-tauri/src/state.rs:86-91` | `APPDATA` → `%APPDATA%\OTTO` | `app.path().app_data_dir()?` → `~/Library/Application Support/com.famintt.otto` | 改用 Tauri API，天然跨平台（注意迁移：Windows 上路径会变，需要兼容旧目录） |
| `src-tauri/src/proxy.rs:491-498` | tun: `stack:"mixed", auto-route:true` | macOS 也可用 `mixed`/`gvisor`，但**接口名 `utun`**、且 enable 前必须确认已 root | 生成配置时按平台注入 `tun-name: utun`、非 root 时 `enable:false` 并提示提权 |
| `src-tauri/src/otter.rs:21,24-53` | `otter-client.exe` + CREATE_NO_WINDOW | `otter-client`；无 CREATE_NO_WINDOW | `#[cfg]` 常量 + cfg 掉 flags |
| `src-tauri/tauri.conf.json` | `targets:["nsis"]`；`additionalBrowserArgs`（WebView2 专用） | `tauri.macos.conf.json` 覆盖 `targets:["app","dmg"]`、`category`、`macOS.*`、`resources` | additionalBrowserArgs 在 macOS 被忽略，可留在主配置 |
| `src/pages/Home.tsx:64`、`Settings.tsx:57/59/75/97` | "已接管 Windows 代理" / "随 Windows 启动" / "需要管理员权限" / "otter-client.exe" | 按 `platform()` 分支文案（"已接管系统代理"、"随 macOS 登录启动"、"需要管理员授权"、"otter-client"） | `@tauri-apps/plugin-os` 的 `platform()` |
| `icons/` | 只有 ico/png | `icon.icns` + tray template png | `pnpm tauri icon src-tauri/icons/icon.png` 生成全套 |

**必须改动文件**：`tauri.conf.json`、`Cargo.toml`（winreg 改 `[target.'cfg(windows)'.dependencies]`；加 `sysinfo`）、`core.rs`、`otter.rs`、`sysproxy.rs`、`autostart.rs`、`state.rs`、`main.rs`（tray template / activation policy）、`proxy.rs`（tun 段）、`Home.tsx`、`Settings.tsx`、`.github/workflows/release.yml`。
**新增文件**：`src-tauri/tauri.macos.conf.json`、`src-tauri/Info.plist`（LSUIElement）、`src-tauri/entitlements.plist`、`src-tauri/icons/icon.icns`、`src-tauri/icons/tray-template.png(+@2x)`、`src-tauri/src/sysproxy/{mod,windows,macos}.rs`、`src-tauri/src/autostart/{mod,windows,macos}.rs`、`src-tauri/src/privilege.rs`（osascript 提权）、`scripts/fetch-cores-macos.sh`、`.github/workflows/release-macos.yml`。

---

## 7. 风险与不可行项

| 级别 | 项 | 说明 / 缓解 |
|---|---|---|
| ❌ 不可行 | 在 Windows 上产出可用的 .app/.dmg | 见第 1 节；只能走 macOS runner |
| ❌ 不可行 | 无 $99 拿到"零提示"安装体验 | 公证强制 Developer ID；ad-hoc 必然被 Gatekeeper 拦 |
| ❌ 不可行 | 无签名/无证书时用 SMAppService 装 root daemon | `SMAppService.daemon.register()` 需有效签名，ad-hoc 会失败 → TUN 只能走 osascript 提权 |
| ⚠️ 高 | TUN 每次启动都要输入管理员密码 | 用户体验差；缓解：记住"本次会话已提权"、只在开启 TUN 时提权、后续做签名 helper |
| ⚠️ 高 | macOS 15+ 移除了"右键→打开"绕过 | 文档必须写 **系统设置 → 隐私与安全性 → 仍要打开**；很多用户会以为装坏了 |
| ⚠️ 中 | dmg 打包在 CI 上用 Finder AppleScript，偶发 `-1743` | 兜底 `--bundles app` + 手工 `hdiutil create` |
| ⚠️ 中 | `macos-latest` 已迁到 macOS 26 arm64，Intel 镜像是 large runner（计费） | 用 arm64 runner 交叉编 x86_64，不要用 `macos-26-intel` |
| ⚠️ 中 | 私有仓库的 macOS 分钟按 10× 计费（2000 分钟/月 ≈ 200 macOS 分钟） | 单次构建约 8–15 分钟 → 每月约 13–25 次；公开仓库免费 |
| ⚠️ 中 | 只有 Windows 开发机，无法本地调试 macOS 行为（托盘/提权/utun） | 依赖 CI 日志 + 自建 Mac/租 Mac 验证；预留 1–2 天联调 |
| ⚠️ 低 | Rust 1.77+ / tauri 2 在 macOS 26 SDK 上的兼容 | 用 stable 工具链即可；`lto`+`panic=abort` 配置不变 |
| ℹ️ 备注 | macOS 26 (Tahoe) 是最后一个支持 Intel Mac 的版本（Apple WWDC25 公告，本次未复核） | 长期可只发 arm64，x86_64 作为过渡 |
