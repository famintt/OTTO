package com.famintt.otto

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.util.Log
import java.lang.ref.WeakReference
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** VPN fd 由此处唯一持有；代次使超时/停止后的迟到 establish 不能重新挂起隧道。 */
object OttoVpn {
    internal const val EXTRA_GENERATION = "com.famintt.otto.VPN_GENERATION"
    internal const val REQ_CONSENT = 0x0741
    private const val LOG_TAG = "OTTO"
    private val stateLock = Any()
    private val requestLock = Any()
    private val consentLock = Any()
    private val consentRequestLock = Any()
    private var nextGeneration = 0L
    private var pfd: ParcelFileDescriptor? = null
    private var request: Request? = null
    private var consentActivity: WeakReference<Activity>? = null
    private var consentLatch: CountDownLatch? = null
    private var consentGranted = false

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

    /** MainActivity 登记自己，授权窗口必须由 Activity 拉起才能拿到结果。 */
    internal fun attachActivity(activity: Activity) {
        synchronized(consentLock) { consentActivity = WeakReference(activity) }
    }

    /** MainActivity 销毁时解绑，避免正在等待授权的后台线程卡死 180 秒。 */
    internal fun detachActivity(activity: Activity) {
        synchronized(consentLock) {
            if (consentActivity?.get() === activity) {
                consentActivity = null
                if (activity.isFinishing) {
                    consentGranted = false
                    consentLatch?.countDown()
                    consentLatch = null
                }
            }
        }
    }

    /** MainActivity 的 onActivityResult 转发；true 表示用户在系统弹窗里点了「确定」。 */
    internal fun onConsentResult(requestCode: Int, resultCode: Int) {
        if (requestCode != REQ_CONSENT) return
        Log.i(LOG_TAG, "vpn consent result=$resultCode")
        synchronized(consentLock) {
            consentGranted = resultCode == Activity.RESULT_OK
            consentLatch?.countDown()
            consentLatch = null
        }
    }

    /**
     * 申请 VPN 授权：已授权直接返回 0，否则拉起系统窗口并等待结果。
     * 返回 0 已授权、-1 等待超时、-3 没有 Activity、-4 读取状态失败、-6 用户取消。
     * 必须从非主线程调用（Rust 侧用 spawn_blocking），否则主线程等结果会自锁。
     */
    @JvmStatic
    fun ensurePermission(ctx: Context): Int = synchronized(consentRequestLock) {
        val prepare = try {
            VpnService.prepare(ctx)
        } catch (_: Throwable) {
            return@synchronized -4
        }
        if (prepare == null) {
            Log.i(LOG_TAG, "vpn consent already granted")
            return@synchronized 0
        }
        val activity = synchronized(consentLock) { consentActivity?.get() }
        if (activity == null || activity.isFinishing || activity.isDestroyed) {
            Log.w(LOG_TAG, "vpn consent has no active activity")
            return@synchronized -3
        }
        val latch = CountDownLatch(1)
        synchronized(consentLock) {
            consentGranted = false
            consentLatch = latch
        }
        runCatching {
            Handler(Looper.getMainLooper()).post {
                try {
                    // 不能加 FLAG_ACTIVITY_NEW_TASK：新任务启动会让 onActivityResult
                    // 立刻收到 RESULT_CANCELED，用户根本没机会点「确定」。
                    Log.i(LOG_TAG, "vpn consent launching system dialog")
                    activity.startActivityForResult(prepare, REQ_CONSENT)
                } catch (_: Throwable) {
                    onConsentResult(REQ_CONSENT, Activity.RESULT_CANCELED)
                }
            }
        }.onFailure { onConsentResult(REQ_CONSENT, Activity.RESULT_CANCELED) }
        val settled = try {
            latch.await(180, TimeUnit.SECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            false
        }
        synchronized(consentLock) {
            if (!settled) {
                if (consentLatch === latch) consentLatch = null
                return@synchronized -1
            }
            return@synchronized if (consentGranted) 0 else -6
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
