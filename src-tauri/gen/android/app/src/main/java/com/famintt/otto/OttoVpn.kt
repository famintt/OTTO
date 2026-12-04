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
        if (!latch.await(12, TimeUnit.SECONDS)) return -1
        return if (fd > 0) fd else -5
    }

    /** 运行中的 VpnService 实例(没有开 VPN 时为 null),otter JNI 用它 protect(fd) */
    @JvmStatic
    fun service(): VpnService? = OttoVpnService.current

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
        // 注意:这里**不能** detachFd()。detach 之后 fd 的所有权脱离 ParcelFileDescriptor,
        // 进程里再没人负责关闭它,tun0 会一直挂在系统里(切配置/停内核都不消失,
        // 后续 otter 建连就会被这条残留隧道吞掉)。
        // 保留 pfd 当"所有者",只把裸 fd 号交给 mihomo 子进程(继承),关闭时由 pfd 负责。
        pfd = p
        fd = p.fd
        latch.countDown()
    }

    /** establish() 失败时唤醒等待者,避免死等 12 秒 */
    internal fun onFailed() {
        latch.countDown()
    }

    internal fun onRevoked() {
        pfd = null
        fd = -1
    }
}
