## OTTO {{TAG}}

基于 mihomo 内核的 Windows 桌面代理客户端(Rust + Tauri 2 + React 18)。
支持的协议:`vless` / `tuic` / `snell` / `anytls`,以及 `otter`(经官方 otter-client 二级内核桥接)。
内核 mihomo v1.19.34 与 otter-client v0.2.6 均已内置于安装包。

- 安装包:`{{SETUP}}`({{SIZE}} MiB)
- SHA256:`{{SHA}}`

### 安装

1. 下载 `{{SETUP}}` 并运行(需要 WebView2,Win11 自带)
2. 打开「订阅」页,粘贴订阅链接或节点链接导入
3. 点右上角「启动内核」;需要接管全部流量时在「设置」里打开 TUN(建议以管理员身份运行)
4. otter 节点:在「设置 → Otter 协议」粘贴 `otter://` 链接并点「启动」,它会作为 `Otter` 出站出现在「代理」页,可与订阅节点一起参与分组与分流

系统要求:Windows 10/11 x64。
