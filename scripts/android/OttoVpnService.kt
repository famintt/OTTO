package com.famintt.otto

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Intent
import android.net.VpnService

/** 只负责 establish，唯一 fd 所有者在 OttoVpn；服务不会被系统无条件重启。 */
class OttoVpnService : VpnService() {
    private var generation = 0L

    companion object {
        @Volatile
        var current: OttoVpnService? = null
            private set
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val requested = intent?.getLongExtra(OttoVpn.EXTRA_GENERATION, 0L) ?: 0L
        if (!OttoVpn.isRequested(requested)) {
            if (!OttoVpn.owns(generation)) stopSelf(startId)
            return START_NOT_STICKY
        }
        generation = requested
        current = this
        try {
            startForegroundCompat()
            if (!OttoVpn.owns(requested)) {
                val builder = Builder()
                    .setSession("OTTO")
                    .setMtu(9000)
                    .addAddress("198.18.0.1", 30)
                    .addRoute("0.0.0.0", 0)
                    .addDnsServer("198.18.0.2")
                    .setBlocking(false)
                // 排除自身失败必须终止，不能建立会吞掉内核出站的回环隧道。
                builder.addDisallowedApplication(packageName)
                val p = builder.establish()
                if (p == null) {
                    OttoVpn.onFailed(requested)
                    release()
                    stopSelf(startId)
                    return START_NOT_STICKY
                }
                if (!OttoVpn.onEstablished(requested, p)) {
                    release()
                    stopSelf(startId)
                    return START_NOT_STICKY
                }
            }
        } catch (_: Throwable) {
            OttoVpn.onFailed(requested)
            release()
            stopSelf(startId)
        }
        return START_NOT_STICKY
    }

    private fun release() {
        if (current === this) current = null
        OttoVpn.onRevoked(generation)
        generation = 0L
        stopForeground(STOP_FOREGROUND_REMOVE)
    }

    override fun onRevoke() {
        release()
        stopSelf()
        super.onRevoke()
    }

    override fun onDestroy() {
        release()
        super.onDestroy()
    }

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
