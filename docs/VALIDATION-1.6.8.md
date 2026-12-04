# OTTO 1.6.8 Windows 安装器验收记录

日期：2026-12-04（Asia/Shanghai）。本次修复选择“安装前卸载”后出现“无法卸载”的问题。1.6.7 的 TUN、节点选择和测速修复及对应功能验证见 [1.6.7 验收记录](VALIDATION-1.6.7.md)。

## 根因与修复

旧卸载钩子按安装目录筛选并结束进程。NSIS 使用末尾 `_?=旧目录` 原地运行旧卸载器时，旧钩子会把卸载器自身也选中，在删除程序之前终止它。Windows `Win32_Process.Terminate` 默认返回进程退出码 0，因此必须同时检查旧程序是否仍然存在。

- [卸载兼容函数](../src-tauri/windows/installer-hooks.nsh) 把旧卸载器复制到独立 NSIS 插件临时目录，再使用 `/S /UPDATE _?=旧目录` 同步执行；保留应用数据与启动项，并检查退出码及旧程序残留。页面与迁移目录共用该函数。
- [维护页面](../src-tauri/windows/reinstall.nsh) 保留升级/同版本的原有选择含义，按旧目录检查卸载结果，支持含引号的注册表安装路径回退。
- [进程清理脚本](../src-tauri/windows/stop-processes.ps1) 同时检查完整目录前缀与 OTTO.exe、otter-client.exe、mihomo.exe 白名单，排除调用进程和脚本自身，终止前复核 PID 与路径。失败时安装/卸载中止。
- 安装包若位于旧安装目录内，先提示移到下载目录，避免旧钩子终止父安装器；路径末尾带分隔符也受保护。
- [项目安装器模板](../src-tauri/windows/installer.nsi) 固定对应 Tauri CLI 2.13.0；npm CLI 同步固定版本，接入自有维护页面并注册 StrRep。来源、原文哈希和升级维护方法见 [模板维护说明](../src-tauri/windows/README.md)。[Tauri MIT 许可](release-materials/TAURI-LICENSE-MIT.txt) 随安装包分发到 legal 目录。

## 实际验证

| 检查 | 结果 | 覆盖 |
| --- | --- | --- |
| Windows NSIS 隔离运行回归 | 11/11，通过，退出码 0 | 复现旧卸载器在删除前被自身钩子结束；实际临时复制函数；实际 PageLeaveReinstall 与真实隐藏单选控件；升级/同版本、原目录/更换目录、含引号注册表回退；保留数据；选择保留旧版；进程范围与调用者排除；安装包位置保护；缺失卸载器；清理失败中止 |
| 打包与 NSIS 编译回归 | 14/14，通过，退出码 0 | 两套配置接入钩子/模板、安装与卸载钩子真实编译，以及 Portable 打包完整性和拒绝非法输入 |
| TypeScript、Vite、Rust release 与完整 NSIS 打包 | 通过，最终构建退出码 0 | 构建器生成的模板确认版本 1.6.8，包含自有维护页面与 Tauri 许可证资源 |
| Git 差异空白检查 | 通过，退出码 0 | git diff --check |
| 交付安装包独立校验 | 通过 | 归档副本与最终构建文件 SHA256 一致；校验清单与副本一致 |

运行回归使用一次性目录、唯一 HKCU 测试键及可追踪的无害测试进程；Windows Job Object 回收测试进程及其后代。最终检查确认测试目录、测试注册表项和测试进程均已清理，所有测试作业已收集。遗留行为样例只复现旧钩子按目录结束进程的关键机制。失败分支通过把内嵌测试助手替换为退出码 37 的自有资源触发，实际生产 NSIS 宏返回退出码 1，且不执行钩子后的删除阶段标记。实际用户安装、外部节点及系统代理/TUN 路由不属于这组隔离验收。

复验命令：

```text
python scripts/test_windows_installer_runtime.py -v
python scripts/test_windows_portable.py -v
pnpm exec tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis
git diff --check
```

## 本地交付

| 产物 | 大小 |
| --- | --- |
| [OTTO_1.6.8_x64-setup.exe](../release-candidate/OTTO_1.6.8_x64-setup.exe) | 21,475,825 字节（20.48 MiB） |
| [SHA256 清单](../release-candidate/OTTO_1.6.8_SHA256SUMS.txt) | 91 字节 |

```text
94e8d09f785231396a2b6e1d453756189640c5392504daf29e9da8b4000c5e74  OTTO_1.6.8_x64-setup.exe
```

关闭旧安装窗口，将新安装包放在下载目录运行，再选择“安装前卸载”。升级使用 /UPDATE 保留订阅和设置。本次新增本地 1.6.8 Windows 安装版；Portable 沿用先前已交付的 1.6.7。

## Android 1.6.8（测速与 Otter 单节点）

用户反馈：安卓上点“延迟测试”直接报“延迟测试失败：Android Otter 节点请先启动内核，再测试延迟”，随后点“启动内核”也没有反应。

修复：

- [latency.rs](../src-tauri/src/latency.rs)：安卓离线测速不再整批失败，改为跳过 Otter 节点只测其余节点；确实没有可测节点时给出明确提示，Windows 行为不变。
- [core.rs](../src-tauri/src/core.rs)：安卓启动内核时只启用一个 Otter 节点（优先“节点选择”里选中的那个，否则第一个），其余 Otter 节点仍出现在分组里但指向关闭的端口，日志页记录本次只启用了哪个。
- [OttoOtter.kt](../src-tauri/gen/android/app/src/main/java/com/famintt/otto/OttoOtter.kt)：补上 Rust 侧调用的 isActive(int)。此前缺这个方法，启动校验必然失败并报“Otter JNI 没有持有所请求的 SOCKS 端口”，安卓内核因此从未真正起来过。
- [Proxies.tsx](../src/pages/Proxies.tsx)、[Home.tsx](../src/pages/Home.tsx)：区分“Otter 节点未测”与“无结果”，整批提示改为“N 个 Otter 节点需要先启动内核才能测速，其余节点已测完。”
- [vite.config.ts](../vite.config.ts)：前端测试只收集 src/**，不再把 release-candidate/ 下的参考实现当测试编译。
- [latency_tests.rs](../src-tauri/src/latency_tests.rs)：并发上限断言按代理侧连接数放宽到 32，保留“不串行”断言；内核可能给同一节点额外开一条连接。

实测（MuMu 12 模拟器，x86_64，Android 15，1080x1920，本地签名包）：

| 检查 | 结果 |
| --- | --- |
| 安装、覆盖安装 | 通过 |
| 启动内核（订阅 16 snell + 16 otter） | 通过，界面显示“2 组 · 32 节点 · 内核运行中” |
| 内核运行态延迟测试 | 32 个节点全部出结果（JP-TKY-Dandan-Snell 1014ms，其余超时） |
| 内核停止态延迟测试 | 16 个 snell 出结果，并提示“16 个 Otter 节点需要先启动内核才能测速” |
| 订阅节点是否可用（对照实验） | 同一节点在本机 Windows 内核上同样 Timeout，DIRECT 为 149ms，属节点侧问题 |

自动化：Rust 库测试 89/89，前端 69/69（4 个文件），Python 打包 22/22。

限制：没有真机，也没有在这台机器上验证 VPN 授权与 TUN；Android 一次只启用一个 Otter 节点；模拟器网络下订阅节点大量超时。

```text
869e2133533f7da404096335cd8da47b75fd7a6669ea02e9c4be23df21e2530d  OTTO_1.6.8_android-arm64.apk      54,148,495 字节
aa730b44864122ec76650b253d5d23005e42ed8af620b72c02dcf7526ee796d6  OTTO_1.6.8_android-universal.apk  87,080,695 字节
c65f36f0f1edd1e3777c9a17b08c5901c330006f9c548d39cca10c06af953455  OTTO_1.6.8-source.zip             3,265,594 字节（commit f0c8a72）
```

安卓平台层（`src-tauri/gen/android` 下的 Kotlin 与 gradle 文件）此前被 .gitignore 排除，本次一并入库，`isActive` 修复才会随源码分发。标签 `OTTO_v1.6.8` 指向 f0c8a72。
