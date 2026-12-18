//! Cinder's root service (Linux only). The code is in ../helper.rs, so the app can fingerprint it.

#[cfg(target_os = "linux")]
#[path = "../helper.rs"]
mod helper;

fn main() {
    #[cfg(target_os = "linux")]
    helper::main();
    #[cfg(not(target_os = "linux"))]
    eprintln!("cinder-helper is only used on Linux");
}
