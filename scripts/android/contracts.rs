//! Compile the production VPN bridge without Tauri resources or any running core.
//! Host tests use only static Kotlin contracts and the desktop inactive adapter.
#[path = "../../src-tauri/src/vpn.rs"]
pub mod vpn;
