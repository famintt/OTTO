# OTTO — otter-proxy 简易客户端(Windows 本地版)

给 [otter-proxy](https://github.com/virgo699/otter-proxy) 这个私有代理协议做的本地简易客户端:
**粘贴节点链接 → 点启动 → 得到一个本地 SOCKS5 + HTTP 混合代理**。

后端是官方 Release 里的 `otter-client.exe`(v0.2.6),本目录只在外面套了一层轻量 GUI
(粘贴/保存链接、导入配置、启动停止、可选接管 Windows 系统代理、显示状态与日志),
不修改协议、不重新实现握手机制。

> 项目名 **OTTO**,仓库 <https://github.com/famintt/OTTO>。

## 目录

| 文件 | 说明 |
|---|---|
| `OTTO.pyw` | 客户端本体(tkinter 单文件,仅依赖系统 Python 3) |
| `启动 OTTO.cmd` | 双击启动(用 pythonw,无黑框) |
| `otter-client.exe` | 官方后端二进制 v0.2.6,来自 GitHub Release |
| `data/` | 运行时生成:client.toml、client.crt、settings.json、system-proxy-backup.json |

## 用法

1. 双击 `启动 OTTO.cmd`。
2. 把服务端生成的 `otter://...` 链接粘到输入框(或点「文件…」选 invitation.json)。
3. 本地端口默认 `1080`;传输方式默认「自动(QUIC 优先,失败回退 TCP)」,
   QUIC/UDP 被运营商或防火墙拦截时改选「仅 TCP/TLS」。
4. 点「启动」,状态变绿即就绪:

```
SOCKS5  127.0.0.1:1080     # 浏览器 / curl --socks5-hostname
HTTP    127.0.0.1:1080     # curl -x http://127.0.0.1:1080
```

同一个端口同时支持 SOCKS5(CONNECT / UDP ASSOCIATE)和 HTTP CONNECT。

### 系统代理

勾选「启动时接管 Windows 系统代理」后,启动会把 HKCU 的 WinINet 代理指向
`127.0.0.1:<端口>` 并立即刷新(浏览器/系统级应用生效),停止或关闭窗口时**自动还原**
启动前的设置。原始值备份在 `data/system-proxy-backup.json`。

### 其它

- 「复制代理地址」把 `127.0.0.1:1080` 放进剪贴板,方便粘到别的工具里。
- 日志区实时显示后端输出;启动失败时会弹窗给出原因(链接无效 / 端口占用 / 进程退出)。
- 关闭窗口会停止后端进程并还原系统代理。

## 界面预览

![界面](docs/screenshot.png)

> 截图中的节点是本地自测服务端(`127.0.0.1`),不是外网节点。

## 故障排查

| 现象 | 处理 |
|---|---|
| 弹窗「找不到 otter-client.exe」 | 确认 exe 和 `OTTO.pyw` 在同一目录 |
| 「等待本地端口超时」 | 端口被占用,换一个端口(如 1081) |
| 启动后网页打不开,日志无异常 | 多半是 UDP/QUIC 被拦,改「仅 TCP/TLS」;仍不行看服务端是否在线 |
| 日志里证书/握手报错 | 链接过期或服务端换了证书,重新取一次 `otter://` 链接 |

## 安全提示

`otter://` 链接里含共享 token,粘贴后会被明文保存在 `data/settings.json`,
`data/client.toml` 也会保存 token 与固定证书。请勿把整个 `data/` 目录或链接外发;
不再使用时删掉 `data/` 即可清除本地凭据。

## 版本与校验

- 后端:`otter-proxy-windows-x86_64.zip` Release `v0.2.6`
- SHA-256:`888d8dd7bd2d36bbdaf3f8f474cc20d6ffeded2f34f3b5d7e4df4e86074dc47c`
  (与 Release 的 `SHA256SUMS` 一致)
- 自检命令(本地起服务端后验证整条链路):

```bash
python OTTO.pyw --selftest "otter://..." 11081 http://127.0.0.1:18080/
```
