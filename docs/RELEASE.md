# 发布候选包与验收

OTTO 1.6.0 在 `OTTO_v1.5.0`（`6ce9ddc9db132a4986dd4bf94266375f7db90a5d`）及 2026-12-04 审计改进基础上，增加 Windows Portable、更新安装默认目录、修复 URI 订阅和离线节点选择。1.6.1 在此基础上修复停机延迟测试：独立内核探测、并发与请求失效检查，不接管系统代理或 TUN。已推送的 1.6.0 标签保持不变。工程检查、实际安装验收和 GitHub 发布分别记录；清单缺失的上游信任、签名及许可证证据仍保留为待补项。

## Android APK

1.6.7 的 APK 在本机（Windows）用下列工具链构建，产物只放在 \`release-candidate/android-1.6.7/\`，不随 Windows 包发布。

必需工具：

- JDK 17（\`JAVA_HOME\`）；Android SDK：cmdline-tools 12.0、platform-tools 37.0.3、platforms \`android-37.0\`/\`android-37.2\`、build-tools 37.0.0、NDK \`29.0.14206865\`（\`NDK_HOME\` 与 \`ANDROID_NDK_HOME\` 指向同一目录）
- Rust 目标 \`aarch64-linux-android\`、\`x86_64-linux-android\`；\`cargo install cargo-ndk --locked\`（4.1.2）
- \`sdkmanager --licenses\` 必须先接受，否则安装命令会静默挂住；本机是直接写入 \`<sdk>/licenses/android-sdk-license\`

内核库不必重建：\`src-tauri/gen/android/app/src/main/jniLibs/{arm64-v8a,x86_64}\` 已有 \`libmihomo.so\` 与 \`libotter_android.so\`。\`scripts/build_android_cores.sh\` 只支持 Linux/macOS（要求原生 \`~/work\` 检出、NDK 主机标签 \`linux-x86_64\`/\`darwin-x86_64\`），在 Windows 上不适用。

\`\`\`sh
export JAVA_HOME="C:/Program Files/Microsoft/jdk-17.0.21.103-hotspot"
export ANDROID_HOME=D:/android-sdk ANDROID_SDK_ROOT=D:/android-sdk
export NDK_HOME=D:/android-sdk/ndk/29.0.14206865 ANDROID_NDK_HOME="$NDK_HOME"

# 通用包（arm64-v8a + x86/x86_64），供模拟器
npx --no-install tauri android build --apk

# 手机专用包（只含 arm64-v8a，54 MB）
npx --no-install tauri android build --apk --target aarch64

# 产物是未签名包：app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk
/d/android-sdk/build-tools/37.0.0/apksigner.bat sign \
  --ks release-candidate/android-1.6.7/otto-release.jks --ks-pass pass:<口令> \
  --ks-key-alias otto --key-pass pass:<口令> \
  --out OTTO_<版本>_android-arm64.apk app-universal-release-unsigned.apk
/d/android-sdk/build-tools/37.0.0/apksigner.bat verify OTTO_<版本>_android-arm64.apk
\`\`\`

签名密钥是本机生成的（\`otto-release.jks\`，别名 \`otto\`，口令见 \`使用说明-1.6.7-android.txt\`），只用于自用安装；换密钥后旧包无法覆盖升级。已验收：编译、apksigner 验签、包名/版本、ABI 与三个原生库齐全。未验收：没有真机或模拟器，安装与运行、VPN 授权、TUN、Otter 单节点连通性都没有在 Android 上实测。

## 日常检查

PR / main push 运行 `.github/workflows/quality.yml`：冻结前端依赖、TypeScript、前端回归、前端生产构建、三平台合并后的生产 CSP、发布失败路径、Linux bash / shellcheck，以及实际生产源码的纯 Rust 测试和 clippy 正确性检查。`core-tests` 直接引入生产模块，避开 Tauri 的外部资源构建步骤；它不启动 mihomo/Otter，也不修改系统代理。Windows 还编译实际系统代理适配器，其测试使用内存后端。

```sh
npx --yes pnpm@9.15.9 install --frozen-lockfile
npx --yes pnpm@9.15.9 exec tsc --noEmit
npx --yes pnpm@9.15.9 test
npx --yes pnpm@9.15.9 build
cargo +1.100.1 test --manifest-path core-tests/Cargo.toml --locked
cargo +1.100.1 clippy --manifest-path core-tests/Cargo.toml --locked --all-targets -- -D clippy::correctness -D clippy::suspicious
cargo +1.100.1 test --manifest-path scripts/android/Cargo.toml --locked --target-dir src-tauri/target/android-contracts
python scripts/release_tools.py config
python -m unittest discover -s scripts -p test_release_tools.py -v
```

Rust 格式检查只覆盖独立测试入口，避免为已有文件引入大面积格式改动；clippy 的 correctness / suspicious 组必须通过，已有风格建议不冒充零警告。Android 的 JVM 动态契约、实际 Android API 编译和 JNI 描述符检查见 [桥接回归说明](../scripts/android/CONTRACT_TESTS.md)。这些都不能替代真机网络与权限验收。

Linux 编译和依赖安装必须在原生 `~/work`，不能在 WSL `/mnt/c`、`/mnt/d`。轻量只读的 bash/shellcheck/Python 检查可读 Windows 源文件。完整 Tauri 构建继续要求真实核心资源，不能用空文件或假二进制绕过。

## 先准备可信输入

`.github/upstream-lock.json` 是提交审查的信任清单。Windows 和 macOS 资产必须填写独立审阅的 SHA256 与可追溯 provenance；Android 的两个源码仓库必须填写不可变的完整提交与审阅依据。版本名、分支名、下载后自算的哈希都不能单独建立下载信任。当前 `null` 表示证据未取得，预期结果就是失败。

`release_tools.py fetch <asset>` 在网络前检查信任与目标路径，在重定向请求发出前检查目标主机，只有可信直链和发行附件 CDN 可以访问。下载大小受限，SHA256 验证先于解压、签名和打包；ZIP 仅流式读取唯一目标成员，不按归档路径解压。失败保留旧核心，脚本不执行下载的核心。旧 `unzip_core.py` 入口也统一走此校验。

```sh
python scripts/release_tools.py asset mihomo-windows
python scripts/release_tools.py asset otter-windows
python scripts/release_tools.py sources
```

禁止填写虚构或占位哈希，不得把同一次下载的输出哈希直接回填为信任依据。可信输入的审阅人员、日期、独立来源或签名证明应写入 provenance，并连同版本变动一起复核。这里没有取得这些外部证明，因此没有冒充完成上游核验。

项目及实际分发的第三方许可、版权/NOTICE、对应源码交付记录见 [材料清单](release-materials/README.md)。由真实权利人与维护者提供文本；这里不会代拟授权或猜测权利人。材料完整后填写 `.github/release-materials.json` 的 reviewed 状态和可追溯审查依据。候选包 gate 仍要求法律/源码资料完整。

## 手工触发候选构建

三个 release 工作流均仅 `workflow_dispatch`，先依赖质量检查，随后在带 `otto-release` 标签的受控 self-hosted runner 构建。需要分别准备 Windows X64、macOS ARM64/X64、Linux X64 环境。只允许可信分支/提交运行这些机器，不接入不受信任的 PR。当前没有配置这些 runner 的证据，因此不能声称在线工作流已跑通。

工作流权限为 `contents: read`，不自动发布、不上传 Actions 附件、不强推日志分支。保留的 checkout action 固定到已通过普通 git 解析的提交，在 checkout 前强制检查 git >= 2.18，并显式 checkout github.sha，阻止缺少 git 或未指定 ref 时的 API 回退，关闭凭据持久化；不使用 gh、GitHub REST/GraphQL、缓存或 Release SDK。候选产物保留在该受控机器的 `release-candidate/` 目录，由维护者在审查后通过浏览器发布。

| 平台 | 构建范围 | 候选目录 | 限制 |
| --- | --- | --- | --- |
| Windows | mihomo + otter-client，冻结依赖与 Cargo lock，NSIS + Portable ZIP | `release-candidate/windows/` / `release-candidate/windows-portable/` | 安装/升级/卸载、便携数据隔离、实际资源及 WebView2 命令行/9412 验收 |
| macOS | arm64/x64 的可信 mihomo，校验后 ad-hoc codesign，再生成 app/DMG | `release-candidate/macos-<target>/` | 当前没有 Otter 资源；没有 Apple 公证；须在对应架构检查资源和授权 |
| Android | 固定提交构建 mihomo + Otter JNI，ARM64 APK，固定证书签名 | `release-candidate/android/` | 真机、实际流量、VPN 权限与同证书覆盖升级仍须验收 |

`assemble` 再次检查生产配置、信任清单及法律/源码材料，要求唯一非空产物；已有候选目录会拒绝覆盖。目录包含包、legal/、两份清单、发布说明、候选记录和 SHA256SUMS。输出哈希用于校验最终分发完整性，不能取代上游下载信任。候选记录标为 `candidate-not-published`，不要将它改称已发布。

## Windows 1.6.6（结束孤儿子进程，修掉"无法打开要写入的文件"）

1.6.0–1.6.5 的安装器只会结束 OTTO.exe。应用被强制结束（安装器自己也是强杀）后，它拉起的 otter-client.exe / mihomo.exe 会变成孤儿进程继续存活，锁住安装目录里的同名可执行文件，安装器随即报「无法打开要写入的文件」；上一次安装被这样打断后目录里没有 uninstall.exe，注册表却仍写着「已安装」，于是在「已安装」页选择卸载必然得到「无法卸载」。1.6.6 同时处理这两条链路：

- 停止逻辑分三轮执行：礼貌 taskkill /IM OTTO.exe /T → 强制 /IM OTTO.exe /F /T → 按名结束 OTTO 专有的 otter-client.exe，再用 powershell 的 Get-CimInstance Win32_Process | Where-Object ExecutablePath -like '$INSTDIR\*' | Invoke-CimMethod -MethodName Terminate 结束安装目录内的其余残留（mihomo.exe 名字可能与别的代理软件重名，只按路径结束，不按名强杀）。
- 这里用 WMI/CIM 的 ExecutablePath 而不是 Get-Process 的 Path：安装器是 32 位程序，nsExec 调起的也是 32 位 PowerShell，而 32 位 PowerShell 读不到 64 位进程的 Path（返回空），首版按 Path 过滤时实际一个进程都没结束；CIM 由 WMI 服务查询，32/64 位都能读到路径，实测同目录 3 个实例全部结束。
- 安装/卸载前置检查发现注册表记录的目录里没有 uninstall.exe 时，删除该卸载登记，安装器于是跳过「已安装」页直接就地覆盖安装，不再把用户送进「无法卸载」的死路。安装目录仍取自注册表记录，不会被改回默认路径。
- 保留 1.6.5 的空目录兜底、%TEMP%\OTTO-install.log 诊断日志和 /D= 处理，以及 1.6.3/1.6.4 的端口唯一分配与 installerHooks 接线。

构建命令不变，输出目录为 release-candidate/windows-1.6.6。

## Windows 1.6.5（安装目录兜底、强制结束与 Otter 命名）

- **用户机现象**：1.6.4 覆盖安装仍报 `无法打开要写入的文件: \OTTO.exe`（`$INSTDIR` 为空，所以 `SetOutPath $INSTDIR` 没有目标），在“已安装”页选择“卸载 OTTO”仍报 `无法卸载！`。
- **修复**：`OttoStopRunningAppBody` 不再依赖 `$INSTDIR` 是否存在，先 `taskkill /IM OTTO.exe /T` 礼貌关闭、800ms 后最多 5 次 `taskkill /IM OTTO.exe /F /T` 无条件强杀进程树；`NSIS_HOOK_PREINSTALL` 在 `SetOutPath` 之后发现 `$INSTDIR` 为空时兜底为 `D:\Program Files\OTTO`（D: 不可用时为 `$LOCALAPPDATA\OTTO`），再执行一次停止与迁移。
- **可诊断**：新增 `Function OttoLogStage`，把 `stage`、`$INSTDIR`、`$OttoPreviousDir`、`$CmdLineInstallDir`、初始化标志追加到 `%TEMP%\OTTO-install.log`，用户机上失败时可直接看这一步的取值。
- **Otter 节点名**：订阅 URI 的 `#片段` 形如 `KR-DANDAN-www.apple.com`，末尾是 TLS server_name 而不是节点名；1.6.5 去掉该段并加 `-otter` 后缀，得到 `KR-DANDAN-otter`，已带后缀或无法识别时保持原样。

```bash
cargo clean --manifest-path src-tauri/Cargo.toml -p otto
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
npm exec --yes --package=pnpm@9.15.9 -- pnpm tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis -- --locked
python scripts/build_windows_portable.py --output-dir release-candidate/windows-1.6.5
python scripts/smoke_windows_portable.py --archive release-candidate/windows-1.6.5/OTTO_1.6.5_x64-portable.zip --report release-candidate/windows-1.6.5/portable-smoke.json
```

验收范围与局限见 `docs/VALIDATION-1.6.5.md`。
## Windows 1.6.4（安装器钩子接线修复）

- **根因**：`src-tauri/tauri.conf.json` 的 `bundle.windows.nsis` 从未声明 `installerHooks`，`src-tauri/windows/installer-hooks.nsh` 只被单元测试引用；生成的 `installer.nsi` 里没有任何 `taskkill` / `OttoStopRunningApp`。因此 1.6.0–1.6.3 的“安装前关闭运行实例、默认安装到 `D:\Program Files\OTTO`、`/D` 处理、跨目录迁移、Portable 标记清理”全是死代码。
- **用户可见现象**：覆盖安装报 `无法打开要写入的文件: D:\Program Files\OTTO\OTTO.exe`；在“已安装”页选择“卸载 OTTO”报 `无法卸载！`。旧实例被托盘图标隐藏后，普通 WM_CLOSE 不会退出进程，文件一直被占用。
- **修复**：`bundle.windows.nsis.installerHooks = "windows/installer-hooks.nsh"`；钩子改为 `!macro OttoStopRunningAppBody` 供 `Function OttoStopRunningApp`（安装侧）与 `Function un.OttoStopRunningApp`（卸载侧）共用：先 `taskkill /IM OTTO.exe /T` 礼貌关闭，再用 `FileOpen $INSTDIR\OTTO.exe` 独占打开判断是否仍被占用，必要时最多 10 次 `taskkill /IM OTTO.exe /F /T`；`NSIS_HOOK_PREUNINSTALL` 调用 `un.OttoStopRunningApp`。
- **为什么此前“看着能装”**：静默安装复用了注册表里的旧安装目录，没有触发删除正在运行的 exe，掩盖了钩子缺失。
- **回归测试**：`scripts/test_windows_portable.py::InstallerHookTests` 断言 `installerHooks` 确实接线、钩子包含停止逻辑，并用真实 makensis 编译带 `NSIS_HOOK_PREUNINSTALL` 的卸载器（不运行安装器）。

```bash
npm exec --yes --package=pnpm@9.15.9 -- pnpm tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis -- --locked
python scripts/build_windows_portable.py --output-dir release-candidate/windows-1.6.4
python scripts/smoke_windows_portable.py --archive release-candidate/windows-1.6.4/OTTO_1.6.4_x64-portable.zip --report release-candidate/windows-1.6.4/portable-smoke.json
```

验收范围与局限见 `docs/VALIDATION-1.6.4.md`。

## Windows 1.6.3（Otter 节点名与端口分配）

1.6.2 在真实 18 节点订阅上仍然只有部分 Otter 可用，原因是两处：

- **节点名被丢弃**：订阅把节点名放在 `otter://…<#片段>` 里（例如 `#KR-DANDAN-www.apple.com`），旧代码忽略片段，把出站统一命名为 `Otter`、`Otter 2`…。1.6.3 在预览与启动两条路径共用 `proxy::otter_display_name`，解码片段并去掉控制字符，超过 64 字符截断；片段缺失或为空时才回退旧序号名；重名仍由配置渲染统一加序号。
- **同批实例端口相同**：`core::pick_port` 只判断“此刻能否绑定”，一批实例连续取端口会全部拿到同一个 socks/admin 端口，后启动的实例以 10048 退出，界面表现为大量 Otter 节点超时。1.6.3 引入 `otter::PortAllocator`，同一批内先选空闲端口、再选未被本批占用的端口，socks 与 admin 都走它；`enable_admin = false` 仍然保留。

构建与产物：

```sh
npx --yes pnpm@9.15.9 tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis -- --locked
python scripts/build_windows_portable.py --output-dir release-candidate/windows-1.6.3
python scripts/smoke_windows_portable.py --archive release-candidate/windows-1.6.3/OTTO_1.6.3_x64-portable.zip --report release-candidate/windows-1.6.3/portable-smoke.json
```

验收范围与局限见 `docs/VALIDATION-1.6.3.md`。
## Windows 1.6.2（Otter 多实例修复）

1.6.1 在真实环境暴露两处问题，1.6.2 修正并保留既有标签：

- Otter 节点延迟测试失败：otter-client import 无论 --socks 指定什么，都会把 admin_listen 写成固定默认端口 127.0.0.1:38881；多节点同时启动时只有第一个能绑定，其余立刻以 10048（地址已占用）退出，界面报 Otter N 启动后立即退出(退出码 1)。现在 import 之后把配置改成 enable_admin = false 并写入独占 admin 端口（OTTO 不使用 admin 接口），启动失败时错误信息附带子进程最后一行输出。
- 安装/升级无法卸载：旧版卸载器删不掉正在运行的 OTTO.exe，安装器只报 无法卸载!。现在 GUIINIT/PREINSTALL 先 taskkill（先礼貌关闭，10 秒后强制）再卸载/安装；PREINSTALL 同时清理目标目录残留的 portable.flag、portable-build.json、Portable-Readme.txt，避免安装版被当成便携版往程序目录写数据（data 目录保留不动）。

构建命令（本轮本地 candidate）:

```bash
npm exec --yes --package=pnpm@9.15.9 -- pnpm tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis -- --locked
python scripts/build_windows_portable.py --output-dir release-candidate/windows-1.6.2
```

## Windows 1.6.1 本地构建与 Portable

准备好真实 `core/mihomo.exe`、`core/otter-client.exe` 和法律/源码记录后，在 Windows x64 + MSVC + WebView2 上执行：

```sh
npx --yes pnpm@9.15.9 install --frozen-lockfile
npx --yes pnpm@9.15.9 tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis -- --locked
python scripts/build_windows_portable.py --output-dir release-candidate/windows-1.6.1
python -m unittest discover -s scripts -p test_windows_portable.py -v
```

NSIS 全新安装的默认目录为 `D:\Program Files\OTTO`。保留显式 `/D=` 与历史注册表安装目录，缺少 D 盘时保留当前用户路径；历史用户通过相同 HKCU 安装身份升级。Portable 输出 `OTTO_1.6.1_x64-portable.zip` 及 SHA256 校验文件，必须由本次 release `OTTO.exe` 和两个真实核心组装，不能使用 debug EXE。

Portable 带 `portable.flag`，数据写在 EXE 旁 `data/`，不依赖启动时的工作目录；`OTTO_DATA_DIR` 非空时优先。归档不包含本机订阅、运行配置或日志；升级 Portable 时保留已有 `data/`。打包脚本不会绕过上述受控 CI 的上游/法律门禁，其本地 candidate 元数据也不冒充已发布。Windows 本轮实际验证结果记录在 `docs/VALIDATION-1.6.1.md`；1.6.0 的历史验证记录保留。延迟回归在 Windows 原生 crate 中使用真实 mihomo 与本地 HTTP 代理 fixture，验证停机测速、特殊名称、组隔离、失败、取消与进程回收。

## Android 固定身份与工具链

在受控环境配置以下秘密及单独审核的证书指纹，不能提交密钥/密码到仓库：

| 项目 | 位置 |
| --- | --- |
| `OTTO_ANDROID_KEYSTORE_BASE64` | Secret：长期维护的既有发布 keystore |
| `OTTO_ANDROID_STORE_PASSWORD` | Secret |
| `OTTO_ANDROID_KEY_PASSWORD` | Secret |
| `OTTO_ANDROID_KEY_ALIAS` | Secret：固定 alias |
| `OTTO_ANDROID_CERT_SHA256` | Variable：与既有生产 APK 证书一致的完整 SHA256 |

秘密仅注入身份预检和最终签名步骤，核心编译与依赖安装步骤不继承。签名脚本关闭命令回显，以私密临时目录解码密钥，密码通过 apksigner 的 env 参数传入，退出清理临时内容。先 zipalign，再签名与完整性验证，最后比对唯一 signer 的证书 SHA256；缺少秘密或身份不匹配就失败。不会生成临时密钥，也没有 debug-key 回退。

证书期望值必须来自既有受认可版本/签名记录，不得从本次任意新密钥自动生成。若历史生产证书无法取回，则覆盖升级条件仍未满足，不能宣称兼容；必须单独解决迁移方案。验收至少包括旧生产 APK 安装后用此候选覆盖升级并保留数据。

构建环境沿用原 1.5 工作流所列要求：JDK17、Go1.27、Rust 与 cargo-ndk、Android SDK `platforms;android-37.0` / `build-tools;37.0.0` / NDK `29.0.14206865`。这是待准备的 runner 要求，不是本机已安装、已完成整套交叉构建的证据；本次 Android API 编译验证的实际版本另见桥接回归说明。runner 须预先安装并审查工具，不在脚本中安装浮动 cargo-ndk。NDK 以 `ANDROID_NDK_HOME` 为准；兼容 `NDK_HOME`，两者不一致立即失败。工作流设置两个名字为同一路径，脚本另外核验 `source.properties` 版本及 LLVM 工具目录。源码先验证锁定提交，再 clone/fetch/checkout，Go 使用 `-mod=readonly` 和 `go mod verify`，Rust 使用 `--locked`。

Android 当前明确拒绝多个 Otter 节点，待原生多句柄及两个独立出口验收完成；不能将多个本地名字当作多个独立连接。钥匙图标或 VpnService 存在不证明实际流量经代理。

## 最终发布条件

每个目标平台的 `platform_evidence` 初始为 pending。维护者须检查实际安装包内的法律资料/核心/JNI 资源、签名与应用运行行为，保存可复现的安装/升级/卸载及相应设备证据，再记录为 passed。macOS 另外检查 `Contents/Resources/legal` 与目标架构；Android 检查 APK assets/JNI、权限拒绝、撤销、反复切换、断网、后台恢复以及真实流量。Windows 检查生产 WebView2 无远程调试端口和关闭安全保护的参数，以及代理接管/恢复不会覆盖用户后续更改。

```sh
# 构建前只允许通过法律/源码候选 gate，平台证据可在候选上取得：
python scripts/release_tools.py materials windows --candidate
# 在实际包验收并补齐记录后，发布前必须通过完整 gate：
python scripts/release_tools.py materials windows
python scripts/release_tools.py materials macos
python scripts/release_tools.py materials android
```

`--candidate` 只跳过最终平台证据，解决必须先有包才能测试的问题；不会跳过法律/源码材料，也不授权发布。没有实际核心、签名秘密、对应平台或合法资料时应保持阻断并写明原因。当前交付是可审查的工程实现及离线回归，未产生已验收的三端发行包。
