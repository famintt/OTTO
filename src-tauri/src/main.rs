// Windows 桌面入口。真正的实现在 lib.rs,移动端(Android/iOS)通过 mobile_entry_point 直接调用 otto_lib::run()。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    otto_lib::run()
}
