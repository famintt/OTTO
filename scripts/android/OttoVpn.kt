package com.famintt.otto

import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.os.ParcelFileDescriptor
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** VPN fd 由此处唯一持有；代次使超时/停止后的迟到 establish 不能重新挂起隧道。 */
object OttoVpn {
    internal const val EXTRA_GENERATION = "com.famintt.otto.VPN_GENERATION"
    private val stateLock = Any()
    private val requestLock = Any()
    private var nextGeneration = 0L
    private var pfd: ParcelFileDescriptor? = null
    private var request: Request? = null

    private class Request(val generation: Long) {
        val ready = CountDownLatch(1)
        var result = -5
    }

    private fun activeFdLocked(): Int =
        pfd?.takeIf { it.fileDescriptor.valid() }?.fd ?: -1

    /** 返回 >=0 的 fd；-2 授权、-1 超时、-4 服务失败、-5 establish 失败、-6 已撤销。 */
    @JvmStatic
    fun requestStart(ctx: Context): Int = synchronized(requestLock) {
        val active = synchronized(stateLock) { activeFdLocked() }
        if (active >= 0) return@synchronized active

        val prepare = try {
            VpnService.prepare(ctx)
        } catch (_: Throwable) {
            return@synchronized -4
        }
        if (prepare != null) {
            try {
                ctx.startActivity(prepare.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            } catch (_: Throwable) {
                return@synchronized -4
            }
            return@synchronized -2
        }

        val pending = synchronized(stateLock) {
            clearLocked(-6)
            val created = Request(++nextGeneration)
            request = created
            try {
                val started = ctx.startForegroundService(
                    Intent(ctx, OttoVpnService::class.java).putExtra(EXTRA_GENERATION, created.generation)
                )
                if (started == null) {
                    clearLocked(-4)
                    ctx.stopService(Intent(ctx, OttoVpnService::class.java))
                }
            } catch (_: Throwable) {
                clearLocked(-4)
                runCatching { ctx.stopService(Intent(ctx, OttoVpnService::class.java)) }
            }
            created
        }
        val ready = try {
            pending.ready.await(12, TimeUnit.SECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            cancel(ctx, pending, -4)
            return@synchronized -4
        }
        if (!ready) {
            cancel(ctx, pending, -1)
            return@synchronized -1
        }
        synchronized(stateLock) {
            if (request === pending && activeFdLocked() >= 0) activeFdLocked() else pending.result
        }
    }

    /** JNI ()Z：系统撤销和服务销毁后立即为 false，由 Rust 状态/看门狗查询。 */
    @JvmStatic
    fun isActive(): Boolean = synchronized(stateLock) { activeFdLocked() >= 0 }

    @JvmStatic
    fun service(): VpnService? = if (isActive()) OttoVpnService.current else null

    @JvmStatic
    fun stop(ctx: Context) {
        synchronized(stateLock) {
            clearLocked(-6)
            runCatching { ctx.stopService(Intent(ctx, OttoVpnService::class.java)) }
        }
    }

    private fun cancel(ctx: Context, pending: Request, code: Int) {
        synchronized(stateLock) {
            if (request !== pending) return
            clearLocked(code)
            runCatching { ctx.stopService(Intent(ctx, OttoVpnService::class.java)) }
        }
    }

    /** 必须持 stateLock；先清状态、唤醒等待者，再关闭唯一的 fd 所有者。 */
    private fun clearLocked(code: Int) {
        val previous = request
        val previousFd = pfd
        request = null
        pfd = null
        previous?.result = code
        previous?.ready?.countDown()
        previousFd?.let { runCatching { it.close() } }
    }

    internal fun isRequested(generation: Long): Boolean = synchronized(stateLock) {
        generation > 0L && request?.generation == generation
    }

    internal fun owns(generation: Long): Boolean = synchronized(stateLock) {
        request?.generation == generation && activeFdLocked() >= 0
    }

    internal fun onEstablished(generation: Long, p: ParcelFileDescriptor): Boolean {
        synchronized(stateLock) {
            val pending = request
            if (pending != null && pending.generation == generation && pfd == null && p.fd >= 0) {
                pfd = p
                pending.result = p.fd
                pending.ready.countDown()
                return true
            }
        }
        // 已超时或已停止的请求：这个新 fd 从未交给 Rust，必须在这里回收。
        runCatching { p.close() }
        return false
    }

    internal fun onFailed(generation: Long) {
        synchronized(stateLock) {
            if (request?.generation == generation) clearLocked(-5)
        }
    }

    internal fun onRevoked(generation: Long) {
        synchronized(stateLock) {
            if (request?.generation == generation) clearLocked(-6)
        }
    }
}
