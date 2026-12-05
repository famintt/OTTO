package com.famintt.otto

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.VpnService
import android.os.Build
import android.util.Log

/** 只负责 establish，唯一 fd 所有者在 OttoVpn；服务不会被系统无条件重启。 */
class OttoVpnService : VpnService() {
    private var generation = 0L

    companion object {
        private const val LOG_TAG = "OttoVpnService"

        @Volatile
        var current: OttoVpnService? = null
            private set
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val requested = intent?.getLongExtra(OttoVpn.EXTRA_GENERATION, 0L) ?: 0L
        if (!OttoVpn.isRequested(requested)) {
            // startForegroundService() 启动的服务必须在 stopSelf 前进入前台，避免 API 31+ FGS 超时崩溃。
            runCatching { startForegroundCompat() }
            if (!OttoVpn.owns(generation)) {
                runCatching { stopForeground(STOP_FOREGROUND_REMOVE) }
                stopSelf(startId)
            }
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
                    .addAddress("172.19.0.1", 30)
                    .addRoute("0.0.0.0", 0)
                    .addDnsServer("172.19.0.2")
                    .addAddress("fdfe:dcba:9876::1", 126)
                    .addRoute("::", 0)
                    .setBlocking(false)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    builder.setMetered(false)
                }
                // 排除自身失败必须终止，不能建立会吞掉内核出站的回环隧道。
                builder.addDisallowedApplication(packageName)
                val p = builder.establish()
                if (p == null) {
                    Log.w(LOG_TAG, "vpn establish returned null gen=$requested")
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
                Log.i(LOG_TAG, "vpn established fd=${p.fd} gen=$requested")
            }
        } catch (t: Throwable) {
            Log.e(LOG_TAG, "vpn establish failed gen=$requested", t)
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
        Log.i(LOG_TAG, "vpn revoked gen=$generation")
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
        val nBuilder = Notification.Builder(this, id)
            .setContentTitle("OTTO")
            .setContentText("虚拟网卡运行中")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setOngoing(true)
        packageManager?.getLaunchIntentForPackage(packageName)?.let { launchIntent ->
            launchIntent.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            val pi = PendingIntent.getActivity(
                this,
                0,
                launchIntent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            nBuilder.setContentIntent(pi)
        }
        val n = nBuilder.build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(0x0740, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(0x0740, n)
        }
    }
}
