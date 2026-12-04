package com.famintt.otto

import io.otterproxy.android.OtterProxy
import org.json.JSONObject

/**
 * otter:// 节点在 Android 上的落地方式:官方 JNI 库(otter_android)在同一进程里起本地 SOCKS。
 *
 * - 不用子进程:Android 10+ 不能执行应用私有目录里的可执行文件,而且 JNI 形态更方便
 *   用 VpnService.protect() 打洞,避免 otter 自己的出站流量被 VPN 再次捕获。
 * - 返回值是本地 SOCKS 端口,Rust 侧拿它注入 mihomo 配置的 socks5 出站。
 */
object OttoOtter {
    @Volatile
    private var handle: Long = 0L

    /** Rust 侧用它确认句柄仍然持有该本地 SOCKS 端口。 */
    @Volatile
    private var startedPort: Int = 0

    /** 启动一个 otter 节点;成功返回本地 SOCKS 端口,失败抛异常(Rust 侧转成可读错误)。 */
    @JvmStatic
    fun start(link: String, socksPort: Int): Int {
        stop()
        val cfg = JSONObject().apply {
            put("link", link)
            put("socks_listen", "127.0.0.1:" + socksPort)
        }.toString()
        val svc = OttoVpn.service()
        val h = if (svc != null) {
            OtterProxy.startWithVpnService(cfg, svc)
        } else {
            OtterProxy.start(cfg, null)
        }
        if (h < 1L) throw IllegalStateException("OtterProxy.start 返回无效句柄 " + h)
        handle = h
        val port = OtterProxy.getPort(h)
        val actual = if (port > 0) port else socksPort
        startedPort = actual
        return actual
    }

    @JvmStatic
    fun stop() {
        val h = handle
        handle = 0L
        startedPort = 0
        if (h != 0L) {
            runCatching { OtterProxy.stop(h) }
        }
    }

    @JvmStatic
    fun isActive(port: Int): Boolean = handle != 0L && startedPort == port

    @JvmStatic
    fun status(): String =
        if (handle == 0L) "{}" else runCatching { OtterProxy.statusJson(handle) }.getOrDefault("{}")
}
