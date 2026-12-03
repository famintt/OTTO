package com.famintt.otto

import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.os.ParcelFileDescriptor
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * VPN 的 Kotlin 侧门面。Rust 通过 JNI 调 [requestStart] 拿 tun fd,
 * 再把这个 fd 交给 mihomo 子进程(配置里的 tun.file-descriptor)。
 */
object OttoVpn {
    @Volatile
    private var pfd: ParcelFileDescriptor? = null

    @Volatile
    private var fd: Int = -1

    @Volatile
    private var latch = CountDownLatch(1)

    /** 返回 >0 的 fd 表示成功;-2 表示需要用户在系统弹窗里授权;其它负数为错误码。 */
    @JvmStatic
    fun requestStart(ctx: Context): Int {
        if (fd > 0) return fd

        val prepare = VpnService.prepare(ctx)
        if (prepare != null) {
            // 还没授权:拉起系统授权页,让用户点「确定」后由界面重试
            try {
                ctx.startActivity(prepare.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            } catch (t: Throwable) {
                return -4
            }
            return -2
        }

        latch = CountDownLatch(1)
        try {
            ctx.startService(Intent(ctx, OttoVpnService::class.java))
        } catch (t: Throwable) {
            return -4
        }
        return if (latch.await(12, TimeUnit.SECONDS)) fd else -1
    }

    @JvmStatic
    fun stop(ctx: Context) {
        try {
            ctx.stopService(Intent(ctx, OttoVpnService::class.java))
        } catch (_: Throwable) {
        }
        pfd?.let { runCatching { it.close() } }
        pfd = null
        fd = -1
    }

    internal fun onEstablished(p: ParcelFileDescriptor) {
        pfd = p
        fd = p.detachFd()
        latch.countDown()
    }

    internal fun onRevoked() {
        pfd = null
        fd = -1
    }
}
