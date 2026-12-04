# OTTO

基于 **mihomo** 内核的 Windows 桌面代理客户端。界面参考 [Bettbox](https://github.com/appshubcc/Bettbox) 的卡片式分栏布局(侧边图标栏 + 卡片流),内核用 mihomo,外壳与全部 UI 用 **Rust + Tauri v2 + React 18 + TypeScript** 实现。

![首页(浅色)](docs/home.png)

> 版本 **1.5.0** · Windows x86_64 / macOS(arm64 + x64)/ Android(arm64,v0.2.6 起)· 安装包内置 mihomo v1.19.34;桌面版另带官方 otter-client v0.2.6,Android 版用 otter 的官方 JNI 库,均无需另装内核。

## 下载安装

从 [Releases](https://github.com/famintt/OTTO/releases/latest) 下载对应平台的包:

| 平台 | 资产 | 说明 |
| --- | --- | --- |
| Windows 10/11 x64 | `OTTO_1.5.0_x64-setup.exe` | 双击安装(当前用户安装,免管理员);需要 TUN 时以管理员身份运行 |
| macOS 11+ (Apple Silicon) | `OTTO_v1.5.0_aarch64.dmg` | 拖进「应用程序」;未做公证,首次打开请右键「打开」 |
| macOS 11+ (Intel) | `OTTO_v1.5.0_x64.dmg` | 同上 |
| Android 8.0+ arm64 | `OTTO_v1.5.0_arm64.apk` | 装好后点「启动内核」授权 VPN 即可接管全部流量;仅 arm64(真机),模拟器请自行编译 x86_64 |

首次启动即自动识别自带的 mihomo 内核。macOS 版设置系统代理会弹一次管理员密码框(走 `networksetup`),备份原值可还原。

## 特性

- **内核托管**:自动生成 `config.yaml`、拉起/停止 mihomo、stdout/stderr 实时转发到「日志」页、版本探测、内存与流量采样、看门狗自动重启(5 次退避)、退出时回收子进程
- **首页仪表盘**:实时上/下行速度面积图(60 秒)、系统代理与 TUN 开关、出站模式(规则/全局/直连)、活跃连接数、流量环形统计、内核内存、启动时间、网络检测
- **代理页**:策略组 + 节点列表、协议标签(Vless / Tuic / Snell / AnyTLS)、延迟测试、一键切换(`PUT /proxies/{group}`)
- **订阅页**:订阅 URL 或单条节点链接导入,自动 base64 解码、多协议混合订阅、本地持久化、手动更新;**支持 Clash 格式订阅**(`?format=clash` 这类返回 `proxies:` 列表的机场),其 `proxies` 原样并入生成的 config.yaml,于是 vmess / hysteria2 / ss / trojan 等本客户端不单独解析的协议也能直接用
- **Otter 协议桥接**:mihomo 本身不支持 otter 的私有握手,OTTO 托管官方 `otter-client.exe` 作二级内核,把它开出的本地 SOCKS5 并入「Otter」出站,与其它协议共用分组与分流规则。**otter 节点完全由订阅驱动**:订阅里夹带的 `otter://` 链接会在导入/启用配置时自动识别并拉起(一条链接一个实例,对应 Otter / Otter 2 …),切换到不含 otter 的配置会自动停掉;设置页只展示二级内核状态,不再需要手工粘贴链接
- **连接 / 规则 / 日志**:直接映射 mihomo 的 `/connections`、`/rules` 与日志流
- **系统集成**:系统代理(Windows:HKCU Internet Settings + `InternetSetOption` 广播;macOS:`networksetup` + osascript 提权;两边都备份原值可还原)、开机自启(Windows 注册表 Run / macOS LaunchAgent)、托盘图标与菜单(仅桌面)、关闭窗口收进托盘、TUN 虚拟网卡
- **主题**:浅色 / 深色两套设计变量,即时切换并持久化

## 支持的协议

| 协议 | URI 前缀 | 主要字段 |
| --- | --- | --- |
| VLESS | `vless://` | uuid、reality(pbk/sid)、flow=xtls-rprx-vision、ws / grpc / h2 / xhttp、tls、sni、fp |
| TUIC | `tuic://` | uuid、password、congestion_control、alpn、udp_relay_mode、sni、allow_insecure |
| Snell | `snell://` | psk、version(2/3/4)、obfs-opts(http/tls) |
| AnyTLS | `anytls://` | password、sni、alpn、insecure、client-fingerprint |
| Otter | `otter://` | 订阅里夹带即自动识别(可多条)。走 `otter-client.exe` 二级内核 → 本地 SOCKS5 → mihomo socks5 出站 |

### 订阅格式

订阅有两种常见返回形式,OTTO 都能吃:

| 形式 | 例子 | 处理方式 |
| --- | --- | --- |
| URI 列表(base64 或明文) | `vless://…` `tuic://…` `otter://…` 逐行 | 由 OTTO 解析成出站;不认识的协议(如 `ss://`)自动跳过 |
| Clash 配置(YAML) | 链接带 `?format=clash`,正文是 `proxies:` 列表 | `proxies` **原样**并入生成的 `config.yaml` 交给内核,所以 vmess / hysteria2 / ss / trojan / snell v5-v6 等都能直接用(OTTO 不需要认全协议) |

Clash 形式会连同节点自身的全部字段(ws-opts、reality-opts、obfs-opts、skip-cert-verify… )一起保留;重名节点自动加序号。整份配置被 base64 包一层也支持。

## 截图

| 代理组与节点 | 配置与订阅 |
| --- | --- |
| ![代理](docs/proxies.png) | ![订阅](docs/profiles.png) |

| 设置 | 深色主题 |
| --- | --- |
| ![设置](docs/settings.png) | ![深色](docs/home-dark.png) |

Android(MuMu 模拟器 / Android 15 / x86_64 实机截图,≤720px 自动切底部标签栏;状态栏的钥匙图标即 VPN 已接管):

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
│   ├── src/proxy.rs           # 四协议 URI → mihomo outbound 映射 + 单元测试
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
pnpm tauri build         # 产出 NSIS 安装包
```

依赖:Rust 1.80+、MSVC Build Tools、WebView2 Runtime(Win11 自带)、Node 18+ / pnpm、Python 3(仅脚本)。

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
实机验证记录见 [docs/实施方案.md](docs/实施方案.md) §17、§18。

### 调试技巧

- 窗口内 WebView2 暴露 CDP:`tauri.conf.json` 里 `additionalBrowserArgs` 带 `--remote-debugging-port=9412`
- `node scripts/tauri_eval.mjs '<js 表达式>' [等待 ms]` 直接在页面里求值(可调 `window.__TAURI_INTERNALS__.invoke` 验证后端命令)
- `node scripts/tauri_shot.mjs out.png` 用 CDP 截屏;`scripts/win_shot.ps1` 用 PrintWindow 截整窗

## 数据位置

| 内容 | 路径 |
| --- | --- |
| 设置 | `%APPDATA%\OTTO\settings.json` |
| 订阅与节点 | `%APPDATA%\OTTO\profiles.json` |
| 生成的内核配置 | `%APPDATA%\OTTO\work\config.yaml` |
| 系统代理备份 | `%APPDATA%\OTTO\sysproxy-backup.json` |

控制端口(默认 9090)与混合端口(默认 7890)被占用时会自动向后顺延,并在日志里提示实际端口。external-controller 只监听 `127.0.0.1`,secret 每次安装随机生成。

## 已知限制

- **Otter 节点需要二级内核**:otter 是私有协议,mihomo 不直接支持。OTTO 靠安装包内的 `otter-client.exe` 桥接;若该文件缺失,`otter_start` 会返回「未找到 otter-client.exe」并在日志提示。otter 链接只从当前配置的订阅里读取(不再提供手填入口);每条链接一个进程,本地 SOCKS 端口从 17800 起自动顺延(最多顺延 400 个)。
- **TUN 需要管理员权限**:非管理员启动内核时 mihomo 无法创建虚拟网卡,日志会给出可读错误。建议以管理员身份运行,或先只开系统代理。
- 强杀进程(kill -9 / 任务管理器结束进程树失败)可能残留 mihomo 子进程;正常退出与托盘「退出」都会回收。若发现端口被占,先结束遗留的 `mihomo.exe`。
- **平台范围**:Windows、macOS 功能完整;Android 端内核 + VPN 接管 + otter 出站均已在本机模拟器(MuMu / Android 15 / x86_64)实测通过,尚未在真机验证;托盘图标仅桌面平台。iOS 只有代码骨架(无 Apple 开发者账号,拿不到 Network Extension 权限,无法签名安装)。
- **macOS 未签名/未公证**(无 Apple 开发者账号):dmg 由 CI 以 ad-hoc 签名构建,首次打开需右键「打开」;TUN 需要 sudo 权限,mihomo 从管理员 shell 启动才能建虚拟网卡。

## 里程碑

| 阶段 | 内容 | 状态 |
| --- | --- | --- |
| M0 | Tauri + React 骨架、七页布局、设计变量 | ✅ |
| M1 | 内核托管、配置生成、日志流、看门狗 | ✅ |
| M2 | 四协议 URI 解析、订阅导入/更新、代理页切换与延迟 | ✅ |
| M3 | 首页可视化(速度曲线、环形、连接数、内存) | ✅ |
| M4 | 系统代理、TUN、开机自启、托盘、关闭收托盘 | ✅ |
| M5 | NSIS 安装包、CI 发布、文档 | ✅ |
| M6 | 三端骨架:lib.rs 拆分、macOS 配置与 dmg CI、Android 工程与移动布局 | ✅ |
| M7 | Android:mihomo 打进 jniLibs + VpnService 传 fd 接管全部流量 + otter JNI 库接入 | ✅ |
| M8 | iOS 代码就绪(无 Apple 账号,仅编译通过) | ⏳ |

设计与决策细节见 [docs/实施方案.md](docs/实施方案.md)。

## 许可

本项目代码以 MIT 许可发布。内置的 mihomo 内核遵循其上游许可(GPL-3.0),版权归 MetaCubeX 所有。
