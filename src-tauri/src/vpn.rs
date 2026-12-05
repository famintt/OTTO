//! Android VPN 桥：Kotlin 唯一持有 tun fd，Rust 只借用并让 mihomo 子进程继承。
//! 实际活性必须查询 Kotlin；设置 tun=true 不能作为系统 VPN 仍然存在的证据。

/// 从应用 ClassLoader 加载桥接类；Rust 工作线程的 FindClass 没有应用类加载器。
#[cfg(target_os = "android")]
pub(crate) fn with_android_class<T>(
    name: &str,
    action: impl for<'local> FnOnce(
        &mut jni::JNIEnv<'local>,
        &jni::objects::JObject<'local>,
        jni::objects::JClass<'local>,
    ) -> Result<T, String>,
) -> Result<T, String> {
    use jni::objects::{JClass, JObject, JValue};
    let ctx = ndk_context::android_context();
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }
        .map_err(|e| format!("JNI 初始化失败: {e}"))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("JNI 线程挂载失败: {e}"))?;
    let context = unsafe { JObject::from_raw(ctx.context().cast()) };
    // 持久附加的线程也要回收每轮查询创建的 local refs。
    let result = env
        .with_local_frame(16, |env| {
            Ok::<_, jni::errors::Error>((|| {
                let loader = env
                    .call_method(&context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
                    .and_then(|v| v.l())
                    .map_err(|e| format!("读取应用 ClassLoader 失败: {e}"))?;
                let class_name = env.new_string(name).map_err(|e| format!("JNI 类名失败: {e}"))?;
                let class = env
                    .call_method(
                        loader,
                        "loadClass",
                        "(Ljava/lang/String;)Ljava/lang/Class;",
                        &[JValue::Object(&class_name)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|e| format!("找不到 {name} 类: {e}"))?;
                action(env, &context, JClass::from(class))
            })())
        })
        .map_err(|e| format!("JNI 引用帧失败: {e}"))
        .and_then(|result| result);
    // JNI 调用抛异常时先提取真实 Kotlin/Java 异常信息再清掉 pending exception，后续清理才能正常执行。
    if let Err(mut msg) = result {
        if env.exception_check().unwrap_or(false) {
            if let Ok(ex) = env.exception_occurred() {
                let _ = env.exception_clear();
                let detail = env
                    .with_local_frame(8, |env| {
                        let text = env
                            .call_method(&ex, "toString", "()Ljava/lang/String;", &[])
                            .and_then(|v| v.l())
                            .ok()
                            .and_then(|obj| {
                                let js = jni::objects::JString::from(obj);
                                env.get_string(&js)
                                    .ok()
                                    .map(|s| s.to_string_lossy().into_owned())
                            });
                        Ok::<_, jni::errors::Error>(text)
                    })
                    .ok()
                    .flatten();
                let _ = env.exception_clear();
                let _ = env.delete_local_ref(ex);
                if let Some(detail) = detail.filter(|s| !s.trim().is_empty()) {
                    msg = format!("{msg}: {detail}");
                }
            } else {
                let _ = env.exception_clear();
            }
        }
        return Err(msg);
    }
    result
}

/// 借用 Kotlin 持有的 fd；任一 JNI/fcntl 错误都会请求释放刚建立的 VPN。
#[cfg(target_os = "android")]
pub fn request_fd() -> Result<i32, String> {
    use jni::objects::JValue;
    let result = with_android_class("com.famintt.otto.OttoVpn", |env, context, class| {
        env.call_static_method(
            class,
            "requestStart",
            "(Landroid/content/Context;)I",
            &[JValue::Object(context)],
        ).and_then(|v| v.i()).map_err(|e| format!("调用 OttoVpn.requestStart 失败: {e}"))
    }).and_then(|fd| match fd {
        f if f >= 0 => {
            // 保留其他 descriptor flags，只清 CLOEXEC；fcntl 失败不能继续传无效 fd。
            let flags = unsafe { libc::fcntl(f, libc::F_GETFD) };
            if flags < 0 || unsafe { libc::fcntl(f, libc::F_SETFD, flags & !libc::FD_CLOEXEC) } < 0 {
                return Err(format!("设置 VPN fd 继承失败: {}", std::io::Error::last_os_error()));
            }
            if !is_active() {
                return Err("VPN 在启动期间已撤销".into());
            }
            Ok(f)
        }
        -2 => Err("需要 VPN 授权:请在系统弹窗里点「确定」,然后再次开启虚拟网卡".into()),
        -1 => Err("建立 VPN 接口超时".into()),
        -5 => Err("建立 VPN 接口失败".into()),
        -4 => Err("启动 VPN 服务失败".into()),
        -6 => Err("VPN 启动已取消或被系统撤销".into()),
        other => Err(format!("VPN 启动失败(错误码 {other})")),
    });
    if result.is_err() {
        stop();
    }
    result
}

#[cfg(not(target_os = "android"))]
pub fn request_fd() -> Result<i32, String> {
    Err("仅 Android 需要 VpnService".into())
}

/// 每次读取 Kotlin 当前 fd 活性。JNI 不可用时返回 false，不宣称受 VPN 保护。
#[cfg(target_os = "android")]
pub fn is_active() -> bool {
    with_android_class("com.famintt.otto.OttoVpn", |env, _, class| {
        env.call_static_method(class, "isActive", "()Z", &[])
            .and_then(|v| v.z()).map_err(|e| format!("读取 VPN 活性失败: {e}"))
    }).unwrap_or(false)
}

#[cfg(not(target_os = "android"))]
pub fn is_active() -> bool {
    false
}

/// 幂等释放接口；core 负责在失败、退出和停止路径均调用本函数。
#[cfg(target_os = "android")]
pub fn stop() {
    use jni::objects::JValue;
    let _ = with_android_class("com.famintt.otto.OttoVpn", |env, context, class| {
        env.call_static_method(
            class,
            "stop",
            "(Landroid/content/Context;)V",
            &[JValue::Object(context)],
        ).map(|_| ()).map_err(|e| format!("停止 VPN 失败: {e}"))
    });
}

#[cfg(not(target_os = "android"))]
pub fn stop() {}

/// Android: 非交互式检查是否已授予 VPN 权限（绝不弹系统授权窗口）。非 Android 永远返回 true。
#[cfg(target_os = "android")]
pub fn has_permission() -> bool {
    use jni::objects::JValue;
    with_android_class("android.net.VpnService", |env, context, class| {
        env.call_static_method(
            class,
            "prepare",
            "(Landroid/content/Context;)Landroid/content/Intent;",
            &[JValue::Object(context)],
        )
        .and_then(|v| v.l())
        .map(|intent| intent.is_null())
        .map_err(|e| format!("检查 VPN 权限失败: {e}"))
    })
    .unwrap_or(false)
}

#[cfg(not(target_os = "android"))]
pub fn has_permission() -> bool {
    true
}

/// Android:申请 VPN 授权(首次会弹系统窗口并阻塞等待用户点按)。非 Android 永远不需要授权。
#[cfg(target_os = "android")]
pub fn ensure_permission() -> Result<(), String> {
    use jni::objects::JValue;
    with_android_class("com.famintt.otto.OttoVpn", |env, context, class| {
        env.call_static_method(
            class,
            "ensurePermission",
            "(Landroid/content/Context;)I",
            &[JValue::Object(context)],
        ).and_then(|v| v.i()).map_err(|e| format!("调用 OttoVpn.ensurePermission 失败: {e}"))
    }).and_then(|code| match code {
        0 => Ok(()),
        -1 => Err("等待 VPN 授权超时:请在系统弹窗里点「确定」后重试".into()),
        -3 => Err("找不到 Android 主界面,无法弹出 VPN 授权窗口".into()),
        -4 => Err("无法读取 VPN 授权状态".into()),
        -6 => Err("已取消 VPN 授权".into()),
        other => Err(format!("VPN 授权失败(错误码 {other})")),
    })
}

#[cfg(not(target_os = "android"))]
pub fn ensure_permission() -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    const VPN: &str = include_str!("../../scripts/android/OttoVpn.kt");
    const SERVICE: &str = include_str!("../../scripts/android/OttoVpnService.kt");

    #[test]
    fn kotlin_jni_vpn_signatures_remain_compatible() {
        assert!(VPN.contains("fun requestStart(ctx: Context): Int"));
        assert!(VPN.contains("fun stop(ctx: Context)"));
        assert!(VPN.contains("fun isActive(): Boolean"));
        assert!(VPN.contains("fun ensurePermission(ctx: Context): Int"));
        assert_eq!(VPN.matches("@JvmStatic").count(), 5);
    }

    #[test]
    fn kotlin_revoke_and_late_establish_share_generation_contract() {
        assert!(VPN.contains("pending.generation == generation && pfd == null"));
        assert!(VPN.contains("if (request?.generation == generation) clearLocked(-6)"));
        assert!(VPN.contains("cancel(ctx, pending, -1)"));
        assert!(SERVICE.contains("if (!OttoVpn.isRequested(requested))"));
        assert!(SERVICE.contains("OttoVpn.onRevoked(generation)"));
        assert!(!SERVICE.contains("return START_STICKY"));
        assert!(!SERVICE.contains("private var tun:"));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn desktop_never_reports_android_vpn_active() {
        assert!(!super::is_active());
        assert!(super::has_permission());
        assert!(super::request_fd().is_err());
        super::stop();
    }
}
