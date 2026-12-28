fn main() {
    // PawnIO's signed modules for the Windows hardware service (src/hw/pawnio.rs). They aren't in the repository:
    // packaging/windows/pawnio-modules.ps1 fetches them, and a build without all three has a service that says so
    // and reads nothing. (The whole assets folder is watched: a path that isn't there would rebuild every time.)
    println!("cargo:rustc-check-cfg=cfg(pawnio_modules)");
    println!("cargo:rerun-if-changed=assets");
    if ["IntelMSR", "AMDFamily17", "LpcIO"].iter().all(|m| std::path::Path::new(&format!("assets/pawnio/{m}.bin")).is_file()) {
        println!("cargo:rustc-cfg=pawnio_modules");
    }
    // the .exe's icon and version details, for Explorer, the taskbar and Task Manager
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let out = std::env::var("OUT_DIR").unwrap();
        let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
        let nums: Vec<&str> = ver.split(['.', '-']).take(3).collect();
        let icon = format!("{dir}/assets/cinder.ico").replace('\\', "/");
        let rc = format!(
            "1 ICON \"{icon}\"\n1 VERSIONINFO\nFILEVERSION {n},0\nPRODUCTVERSION {n},0\nBEGIN\n BLOCK \"StringFileInfo\"\n BEGIN\n  BLOCK \"040904b0\"\n  BEGIN\n   \
             VALUE \"FileDescription\", \"Cinder\"\n   VALUE \"ProductName\", \"Cinder\"\n   VALUE \"FileVersion\", \"{ver}\"\n   VALUE \"ProductVersion\", \"{ver}\"\n   \
             VALUE \"OriginalFilename\", \"cinder.exe\"\n  END\n END\n BLOCK \"VarFileInfo\"\n BEGIN\n  VALUE \"Translation\", 0x409, 1200\n END\nEND\n",
            n = nums.join(",")
        );
        let path = format!("{out}/cinder.rc");
        std::fs::write(&path, rc).unwrap();
        println!("cargo:rerun-if-changed=assets/cinder.ico");
        embed_resource::compile(&path, embed_resource::NONE).manifest_optional().unwrap();
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            // the exe's own DLL imports come from System32 only, never from the folder it sits in
            println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        }
    }
}
