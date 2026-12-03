## OTTO {{TAG}}

基于 mihomo 内核的 Windows 桌面代理客户端(Rust + Tauri 2 + React 18)。
支持的协议:`vless` / `tuic` / `snell` / `anytls`,以及 `otter`(经官方 otter-client 二级内核桥接)。

**1.2.0 重点**:订阅里夹带的 `otter://` 链接现在会被**自动识别**——导入/启用配置时按链接数量拉起对应个数的二级内核,
生成 `Otter` / `Otter 2` … 出站并入分组;切换到不含 otter 的配置会自动停掉。另外修掉了两处实测 bug:
点「停止内核」后界面卡死(互斥锁自死锁)、设置页底部内容被裁切无法滚动。
内核 mihomo v1.19.34 与 otter-client v0.2.6 均已内置于安装包。

- 安装包:`{{SETUP}}`({{SIZE}} MiB)
- SHA256:`{{SHA}}`

### 安装

1. 下载 `{{SETUP}}` 并运行(需要 WebView2,Win11 自带)
2. 打开「订阅」页,粘贴订阅链接或节点链接导入
3. 点右上角「启动内核」;需要接管全部流量时在「设置」里打开 TUN(建议以管理员身份运行)
4. otter 节点:订阅里带 `otter://` 链接就会自动出现在「代理」页(名字 `Otter` / `Otter 2` …);订阅里没有时才需要在「设置 → Otter 协议」手填链接

系统要求:Windows 10/11 x64。
