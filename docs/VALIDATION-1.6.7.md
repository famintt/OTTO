# OTTO 1.6.7 Windows 修复验证

日期：2026-12-04。范围：本地 Windows x64 构建、前端交互回归、真实 mihomo 回环流量和隔离 TUN 网卡创建。本记录不代表 GitHub 发布或其他平台验收。

## 修复与根因

- 节点选择：后端保存选择时发出的 settings 事件会先于选择命令返回。旧页面将事件当成全量配置变更，取消自己的确认请求并清空测速结果。现在由当前选择请求完成确认，显示切换中、成功或失败状态。
- 延迟结果：按策略组和节点缓存延迟及超时标记。仅切换所选节点时保留；订阅内容、测试地址、运行会话或其他配置变化时失效。相同订阅 ID、名称和更新时间也会比较实际内容，避免复用旧结果。
- 策略组：手动节点组优先显示；自动组标明由内核管理，避免把只读组误认为手动选择入口。运行中控制接口错误会明确报告。
- 全局模式：mihomo 自动生成的 GLOBAL 默认选择 DIRECT，会绕过页面所选节点。现在显式将 GLOBAL 指向“节点选择”，并用真实回环流量验证切换 A/B 后出口确实改变。
- 首次启动：原有 GEOIP PRIVATE 规则以及 mihomo 默认启用的 DNS fallback GeoIP 过滤都会触发缺失地理库下载。改为明确的私网 CIDR 规则和不依赖地理库的 DNS fallback 过滤。全新空目录启动不再要求 Country.mmdb。
- Windows TUN：启动前读取当前进程的管理员令牌；权限不足时在停止旧内核和保存设置之前返回操作提示。进程存活或控制接口配置显示 enable=true 都不再单独视为 TUN 成功，必须收到本次子进程的虚拟网卡就绪日志，并确认控制接口中的 TUN 与实际端口。网卡失败或 15 秒未就绪会报告错误并触发现有启动清理/回滚。低日志等级只在启动确认期间临时提升，确认后恢复。
- TUN 恢复入口：内核停止或启动失败后仍可关闭保存的 TUN 设置。

## 自动验证

| 验证 | 命令/方式 | 结果 |
| --- | --- | --- |
| 前端交互回归 | pnpm test --reporter=dot | 69/69 通过，其中新增节点选择回归 14 项、停机关闭 TUN 回归 1 项 |
| 轻量生产逻辑 | cargo test --manifest-path core-tests/Cargo.toml --locked | 75/75 通过；继续保持无需 Tauri 或生产核心资产 |
| Windows 原生回归 | cargo test --manifest-path src-tauri/Cargo.toml --locked | 89/89 通过，包含真实 mihomo 测速、取消/回收及新路由回归 |
| 前端生产构建 | Tauri 的 beforeBuildCommand 执行 tsc --noEmit 和 vite build | 通过 |

轻量与原生套件共享部分生产模块，以上数量不应相加解释为独立用例总数。

新增的 [路由回归](../src-tauri/src/routing_tests.rs) 使用独立目录、随机回环端口、本地 HTTP CONNECT 代理 A/B 和直连源站。它检查已保存选择、运行中切换、GLOBAL 指向、规则模式私网直连、切回全局模式、控制接口日志等级更新，以及没有地理库/下载也能启动。测试关闭 TUN 和 DNS 监听，不改系统代理或默认路由。

## 真实 Windows TUN 隔离验证

当前进程管理员令牌为真。使用随项目的 mihomo v1.19.34，在独立临时目录中启动随机控制端口与随机命名网卡，关闭 auto-route、auto-detect-interface 与 DNS 劫持。观察到当前子进程的“[TUN] Tun adapter listening at:”成功日志；认证 GET /configs 确认 tun.enable=true、auto-route=false。结束自建子进程后清理临时目录；验证前后的 IPv4 默认路由完全一致。

该验证证明本机驱动和管理员权限下能够创建真实 TUN 网卡；没有开启自动路由接管日常流量，也没有用用户真实 Otter 订阅进行外网端到端连通性验收。

## 使用说明与范围

Windows 使用 TUN 时，先退出正在运行的 OTTO，再右键新版本选择“以管理员身份运行”。普通启动可使用系统代理；权限不足时页面会给出明确提示。便携版须完整解压并保留原有 data 目录；安装版继续读取原有应用数据。

本轮未修改个人订阅、现有运行实例、系统代理或开机自启。macOS、Android 与安装覆盖升级没有在本轮重新进行设备/安装验收。

## Windows 交付物

执行 pnpm exec tauri build --config src-tauri/tauri.windows.conf.json --bundles nsis，Release 与 NSIS 构建成功；随后执行 python scripts/build_windows_portable.py --output-dir release-candidate/windows-1.6.7，资源逐项哈希、PE 与 ZIP CRC 校验通过。

| 产物 | 大小 | SHA256 |
| --- | --- | --- |
| [安装版](../release-candidate/windows-1.6.7/OTTO_1.6.7_x64-setup.exe) | 21,473,637 字节（20.48 MiB） | 65247784c8a6b70c4e8a3d517d75729d9fd95b35a3f7d2d49548ce7cff851367 |
| [便携版](../release-candidate/windows-1.6.7/OTTO_1.6.7_x64-portable.zip) | 28,928,321 字节（27.59 MiB） | 19de9ce63f1423db4afeb0eebc308a151d4e2e64ebf02395dde5554503e99d8f |

[统一校验清单](../release-candidate/windows-1.6.7/SHA256SUMS.txt)。构建后二次读取文件 SHA256，确认复制后的安装包和便携包内容一致；便携包自带核心、资源和法律说明，须整体使用。
