package com.famintt.otto

import io.otterproxy.android.OtterProxy
import org.json.JSONObject

/** Android JNI 的多句柄能力尚未完成双出口验收，因此明确限制为一个 Otter 节点。 */
object OttoOtter {
    private var handle: Long = 0L

    /** 保留 Rust JNI 签名 (Ljava/lang/String;I)I；第二次启动不能偷偷停止前一个。 */
    @JvmStatic
    @Synchronized
    fun start(link: String, socksPort: Int): Int {
        check(handle == 0L) { "Android 当前仅支持一个 Otter 节点，请先停止现有节点" }
        require(socksPort in 1..65535) { "Otter SOCKS 端口无效" }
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
        check(h > 0L) { "OtterProxy.start 返回无效句柄 " + h }
        // native 已分配句柄就先登记，回滚 stop 失败时仍保留所有权并阻止下一次覆盖。
        handle = h
        try {
            val port = OtterProxy.getPort(h)
            check(port == socksPort) { "Otter 未绑定请求的 SOCKS 端口：" + port }
            return port
        } catch (t: Throwable) {
            try {
                OtterProxy.stop(h)
                handle = 0L
            } catch (stopFailure: Throwable) {
                t.addSuppressed(stopFailure)
            }
            throw t
        }
    }

    @JvmStatic
    @Synchronized
    fun stop() {
        val h = handle
        if (h != 0L) {
            // 停止失败时保留所有权，下一次 start 必须明确失败，不能覆盖未知活动句柄。
            OtterProxy.stop(h)
            handle = 0L
        }
    }

    /** Rust 用所属句柄核对端口，不能把其他进程占用端口当作自己的存活证明。 */
    @JvmStatic
    @Synchronized
    fun isActive(socksPort: Int): Boolean =
        handle != 0L && runCatching { OtterProxy.getPort(handle) == socksPort }.getOrDefault(false)

    @JvmStatic
    @Synchronized
    fun status(): String =
        if (handle == 0L) "{}" else runCatching { OtterProxy.statusJson(handle) }.getOrDefault("{}")
}
