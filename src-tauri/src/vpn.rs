//! Android VPN 桥:通过 JNI 调 Kotlin 的 `OttoVpn.requestStart` 拿 tun fd,
//! 交给 mihomo 子进程(配置 `tun.file-descriptor`)。桌面端不涉及。

/// 请求(必要时先拉起系统授权页)一个 tun 文件描述符。
///
/// 返回值是**本进程**里已打开且未设置 CLOEXEC 的 fd,子进程可以直接继承,
/// 所以配置里写的 `file-descriptor` 就是它。
#[cfg(target_os = "android")]
pub fn request_fd() -> Result<i32, String> {
    use jni::objects::{JObject, JValue};

    let ctx = ndk_context::android_context();
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }
        .map_err(|e| format!("JNI 初始化失败: {e}"))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|e| format!("JNI 线程挂载失败: {e}"))?;

    let class = env
        .find_class("com/famintt/otto/OttoVpn")
        .map_err(|e| format!("找不到 OttoVpn 类(APK 是不是没打 Kotlin 补丁?): {e}"))?;
    let context = unsafe { JObject::from_raw(ctx.context().cast()) };

    let out = env
        .call_static_method(
            class,
            "requestStart",
            "(Landroid/content/Context;)I",
            &[JValue::Object(&context)],
        )
        .map_err(|e| format!("调用 OttoVpn.requestStart 失败: {e}"))?;
    let fd = out.i().map_err(|e| format!("返回值不是 int: {e}"))?;

    match fd {
        f if f > 0 => {
            // ParcelFileDescriptor 新建的 fd 带 CLOEXEC,清掉子进程才能继承同一个 fd 号
            unsafe {
                libc::fcntl(f, libc::F_SETFD, 0);
            }
            Ok(f)
        }
        -2 => Err("需要 VPN 授权:请在系统弹窗里点「确定」,然后再次开启虚拟网卡".into()),
        -1 => Err("建立 VPN 接口超时".into()),
        -5 => Err("建立 VPN 接口失败(上一个隧道可能还没释放,稍后重试)".into()),
        -4 => Err("启动 VPN 服务失败".into()),
        other => Err(format!("VPN 启动失败(错误码 {other})")),
    }
}

#[cfg(not(target_os = "android"))]
pub fn request_fd() -> Result<i32, String> {
    Err("仅 Android 需要 VpnService".into())
}

/// 关掉 VPN 接口(切配置/停内核时调用)
#[cfg(target_os = "android")]
pub fn stop() {
    use jni::objects::{JObject, JValue};
    let ctx = ndk_context::android_context();
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let Ok(class) = env.find_class("com/famintt/otto/OttoVpn") else {
        return;
    };
    let context = unsafe { JObject::from_raw(ctx.context().cast()) };
    let _ = env.call_static_method(
        class,
        "stop",
        "(Landroid/content/Context;)V",
        &[JValue::Object(&context)],
    );
}

#[cfg(not(target_os = "android"))]
pub fn stop() {}
