package com.famintt.otto

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Intent
import android.net.VpnService
import android.os.Build
import android.os.ParcelFileDescriptor

/**
 * 只负责建立 tun 接口并把 fd 交出去;真正的代理逻辑在 mihomo 子进程里。
 *
 * 地址用 198.18.0.1/30(与 mihomo 的 fake-ip 段错开),DNS 指向 198.18.0.2,
 * 路由 0.0.0.0/0 全量接管,VPN 自身流量由 protect() 放行(Rust/Kotlin 侧不需要)。
 */
class OttoVpnService : VpnService() {
    private var tun: ParcelFileDescriptor? = null

    companion object {
        /** 运行中的实例;otter JNI 需要它来调 protect(fd) 打洞 */
        @Volatile
        var current: OttoVpnService? = null
            private set
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        current = this
        startForegroundCompat()
        if (tun == null) {
            val builder = Builder()
                .setSession("OTTO")
                .setMtu(9000)
                .addAddress("198.18.0.1", 30)
                .addRoute("0.0.0.0", 0)
                .addDnsServer("198.18.0.2")
                .setBlocking(false)
            // 本应用自己的流量不进隧道:内核(mihomo)和 otter 的对外连接必须直连,
            // 否则它们连代理服务器的数据包会被自己的 tun 吃掉,形成回环。
            runCatching { builder.addDisallowedApplication(packageName) }
            val p = try {
                builder.establish()
            } catch (t: Throwable) {
                null
            }
            if (p == null) {
                OttoVpn.onFailed()
                stopSelf()
                return START_NOT_STICKY
            }
            tun = p
            OttoVpn.onEstablished(p)
        }
        return START_STICKY
    }

    override fun onRevoke() {
        OttoVpn.onRevoked()
        super.onRevoke()
    }

    override fun onDestroy() {
        if (current === this) current = null
        tun?.let { runCatching { it.close() } }
        tun = null
        OttoVpn.onRevoked()
        super.onDestroy()
    }

    // minSdk 是 26(Android 8),通道式通知一定可用,不必再兼容更老的写法
    private fun startForegroundCompat() {
        val id = "otto-vpn"
        val nm = getSystemService(NotificationManager::class.java)
        if (nm != null && nm.getNotificationChannel(id) == null) {
            nm.createNotificationChannel(
                NotificationChannel(id, "OTTO VPN", NotificationManager.IMPORTANCE_LOW)
            )
        }
        val n = Notification.Builder(this, id)
            .setContentTitle("OTTO")
            .setContentText("虚拟网卡运行中")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setOngoing(true)
            .build()
        startForeground(0x0740, n)
    }
}
