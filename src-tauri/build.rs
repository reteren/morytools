fn main() {
    // Ported from Rebuffer. Test binaries are linked without an application
    // manifest, so they bind to comctl32 5.82 rather than version 6; tao imports
    // functions only version 6 exports, and the loader kills the test process
    // before a single test runs. Delay-loading defers those imports to first
    // call, which never happens in tests. The real app ships the manifest.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg=/DELAYLOAD:comctl32.dll");
        println!("cargo:rustc-link-arg=delayimp.lib");
    }

    tauri_build::build()
}
