package com.famintt.otto

import android.util.Log
import io.otterproxy.android.OtterProxy
import org.json.JSONObject

/** Android JNI 桥接：支持多句柄并行，每个本地 SOCKS 端口对应一个独立 native 句柄。 */
object OttoOtter {
    private const val LOG_TAG = "OttoOtter"
    private val handles = LinkedHashMap<Int, Long>()

    /** 保留 Rust JNI 签名 (Ljava/lang/String;I)I；不能覆盖同一端口上已持有的句柄。 */
    @JvmStatic
    @Synchronized
    fun start(link: String, socksPort: Int): Int {
        require(socksPort in 1..65535) { "Otter SOCKS 端口无效" }
        check(!handles.containsKey(socksPort)) { "Otter SOCKS 端口已被占用：" + socksPort }
        val cfg = JSONObject().apply {
            put("link", link)
            put("socks_listen", "127.0.0.1:" + socksPort)
        }.toString()
        val svc = OttoVpn.service()
        Log.i(LOG_TAG, "start socksPort=$socksPort useVpnService=${svc != null}")
        val h = if (svc != null) {
            OtterProxy.startWithVpnService(cfg, svc)
        } else {
            OtterProxy.start(cfg, null)
        }
        check(h > 0L) { "OtterProxy.start 返回无效句柄 " + h }
        // native 已分配句柄就先登记，回滚 stop 失败时仍保留所有权并阻止同端口覆盖。
        handles[socksPort] = h
        try {
            val port = OtterProxy.getPort(h)
            check(port == socksPort) { "Otter 未绑定请求的 SOCKS 端口：" + port }
            Log.i(LOG_TAG, "started boundPort=$port handle=$h active=${handles.size} useVpnService=${svc != null}")
            return port
        } catch (t: Throwable) {
            try {
                OtterProxy.stop(h)
                handles.remove(socksPort)
            } catch (stopFailure: Throwable) {
                t.addSuppressed(stopFailure)
            }
            throw t
        }
    }

    @JvmStatic
    @Synchronized
    fun stop() {
        if (handles.isEmpty()) return
        var firstError: Throwable? = null
        val snapshot = handles.entries.toList()
        var stopped = 0
        for ((port, h) in snapshot) {
            try {
                // 停止失败时保留该端口的所有权，下一次 start/stop 才能继续感知与重试。
                OtterProxy.stop(h)
                handles.remove(port)
                stopped++
            } catch (t: Throwable) {
                if (firstError == null) firstError = t else firstError.addSuppressed(t)
            }
        }
        Log.i(LOG_TAG, "stopped count=$stopped remaining=${handles.size}")
        if (firstError != null) throw firstError
    }

    /** Rust 用所属句柄核对端口，不能把其他进程占用端口当作自己的存活证明。 */
    @JvmStatic
    @Synchronized
    fun isActive(socksPort: Int): Boolean {
        val h = handles[socksPort] ?: return false
        return runCatching { OtterProxy.getPort(h) == socksPort }.getOrDefault(false)
    }

    @JvmStatic
    @Synchronized
    fun status(): String {
        if (handles.isEmpty()) return "{}"
        if (handles.size == 1) {
            val h = handles.values.first()
            return runCatching { OtterProxy.statusJson(h) }.getOrDefault("{}")
        }
        val out = JSONObject()
        for ((port, h) in handles) {
            val raw = runCatching { OtterProxy.statusJson(h) }.getOrDefault("{}")
            out.put(port.toString(), raw)
        }
        return out.toString()
    }
}
