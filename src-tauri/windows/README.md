# Windows NSIS 卸载兼容层

安装器模板固定对应 Tauri CLI 2.13.0，npm 依赖也固定为此版本。升级 CLI 时须对比模板及辅助 include，并运行安装器运行回归与完整 NSIS 构建。

上游：[tauri-cli-v2.13.0 / windows/nsis](https://github.com/tauri-apps/tauri/tree/tauri-cli-v2.13.0/crates/tauri-bundler/src/bundle/windows/nsis)。许可为 Apache-2.0 OR MIT；本项目使用 MIT，原文见 [Tauri MIT 许可](../../docs/release-materials/TAURI-LICENSE-MIT.txt)。

原文来自本机已安装的官方 npm CLI 2.13.0 原生模块，与当前构建器内嵌文本逐字节核对：

- installer.nsi：24253 字节，CRLF，SHA256 4f4007e6616f20da01f6dc1f6f0fd830ddaa3c68f3a31dc8531fa7cc3e3b5caa。
- pages/reinstall.nsh：11232 字节，CRLF、不含生成时 BOM，SHA256 d37f967e035c8721255f4a1003a980a594c0eb277867d68970cb86fc15a7a005。

本地修改：模板改用项目的 reinstall 页面并注册 StrRep 字符串函数；页面调用 OttoRunPreviousUninstaller，并按旧安装目录检查卸载结果。其他 Tauri 功能及构建器生成的辅助 include 保留。

1.6.6 及既有版本的卸载钩子按目录结束进程，会终止带 _?= 原地运行的卸载器自身。兼容函数把旧卸载器复制到独立 NSIS 插件临时目录，保留末尾 _?=旧目录以同步等待，并用 /S /UPDATE 保留应用数据与启动项。目录内剩余非托管文件不递归删除。安装包本身若在旧目录内，先提示移到下载目录，避免旧钩子终止父安装进程。

后续卸载器通过 stop-processes.ps1 清理，必须同时满足 OTTO.exe / otter-client.exe / mihomo.exe 白名单与安装路径约束，并排除当前安装/卸载进程和脚本自身。路径通过参数传递，以完整路径前缀比较，不插入 PowerShell 代码或通配符。不能关闭进程时停止安装/卸载并给出明确提示。

回归使用一次性目录、可追踪测试进程与唯一测试注册表键，不调用用户现有卸载器，也不改用户订阅、代理或网络路由。
