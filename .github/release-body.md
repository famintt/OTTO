# OTTO — otter-proxy 简易客户端(Windows 本地版)

图形界面封装官方 `otter-client.exe`:填节点 → 启动 → 走代理。

## 下载

- 资产:`{{ZIP}}`
- 大小:{{SIZE}} 字节
- SHA256:`{{SHA256}}`

## 用法

1. 解压 zip(里面是一个 `OTTO` 文件夹)。
2. 双击 `启动 OTTO.cmd`(或 `pythonw OTTO.pyw`)。
3. 粘贴 `otter://` 节点链接,或选择服务端生成的 `invitation.json`。
4. 点「启动」,窗口会给出本地 SOCKS5 / HTTP 代理地址(默认 127.0.0.1:1080)。
5. 需要时勾选「接管 Windows 系统代理」(改动前自动备份,停止/退出时还原)。

## 依赖

- Windows 10 / 11(x86_64)
- 系统已安装 **Python 3**(python.org 官方安装包自带 tkinter)。

## 说明

- 内置官方 `otter-client.exe` **v0.2.6**,来自上游 [virgo699/otter-proxy](https://github.com/virgo699/otter-proxy) 的 Windows 发行包。
- 本项目只做本地 GUI 封装,不包含任何自定义协议实现。
- 本 Release 由 tag `{{TAG}}` 触发的 GitHub Actions 自动构建发布(见 `.github/workflows/release.yml`)。
- 源码:[famintt/OTTO](https://github.com/famintt/OTTO)

## 校验

```powershell
Get-FileHash .\{{ZIP}} -Algorithm SHA256
```
