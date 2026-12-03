//! Android 上的 otter 桥:官方 `otter_android` JNI 库在应用进程内起本地 SOCKS,
//! 不是子进程。Rust 只负责把 otter:// 链接递过去、取回端口,并在停内核时收尾。
#![cfg(target_os = "android")]

use jni::objects::JValue;
use jni::JavaVM;

fn with_env<T>(
    f: impl FnOnce(&mut jni::JNIEnv) -> Result<T, String>,
) -> Result<T, String> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.map_err(|e| format!("JNI: {e}"))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("JNI attach: {e}"))?;
    f(&mut env)
}

fn take_java_error(env: &mut jni::JNIEnv, prefix: &str) -> String {
    // 取异常信息(Kotlin 侧用 throw 传错误原因)
    let mut msg = String::new();
    if env.exception_check().unwrap_or(false) {
        if let Ok(ex) = env.exception_occurred() {
            env.exception_clear().ok();
            if let Ok(v) = env.call_method(&ex, "toString", "()Ljava/lang/String;", &[]) {
                if let Ok(obj) = v.l() {
                    let js = jni::objects::JString::from(obj);
                    let text = env.get_string(&js).map(|s| s.to_string_lossy().into_owned());
                    if let Ok(t) = text {
                        msg = t;
                    }
                }
            }
            let _ = env.delete_local_ref(ex);
        }
    }
    if msg.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix}: {msg}")
    }
}

/// 启动一个 otter 节点,返回本地 SOCKS 端口
pub fn start(link: &str, socks: u16) -> Result<u16, String> {
    with_env(|env| {
        let class = env
            .find_class("com/famintt/otto/OttoOtter")
            .map_err(|e| format!("找不到 OttoOtter 类: {e}"))?;
        let jlink = env.new_string(link).map_err(|e| format!("JNI 字符串: {e}"))?;
        let res = env.call_static_method(
            class,
            "start",
            "(Ljava/lang/String;I)I",
            &[JValue::Object(&jlink), JValue::Int(socks as i32)],
        );
        match res {
            Ok(v) => {
                if env.exception_check().unwrap_or(false) {
                    return Err(take_java_error(env, "otter 启动失败"));
                }
                let port = v.i().map_err(|e| format!("JNI 返回值: {e}"))?;
                if port > 0 {
                    Ok(port as u16)
                } else {
                    Err(format!("otter 返回了无效端口 {port}"))
                }
            }
            Err(_) => Err(take_java_error(env, "otter 启动失败")),
        }
    })
}

/// 停掉所有 otter 实例(幂等)
pub fn stop() {
    let _ = with_env(|env| {
        let class = env
            .find_class("com/famintt/otto/OttoOtter")
            .map_err(|e| format!("找不到 OttoOtter 类: {e}"))?;
        env.call_static_method(class, "stop", "()V", &[])
            .map_err(|e| format!("JNI stop: {e}"))?;
        Ok(())
    });
}
