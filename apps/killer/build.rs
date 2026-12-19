use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok().filter(|o| o.status.success())?;
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn main() {
    // Link the scene delegate into the iOS executable, not the Android cdylib.
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        println!("cargo:rerun-if-changed=ios/SceneDelegate.m");
        let objects = cc::Build::new()
            .file("ios/SceneDelegate.m")
            .flag("-fobjc-arc")
            .env("IPHONEOS_DEPLOYMENT_TARGET", "16.0")
            .compile_intermediates();
        for object in objects {
            println!("cargo:rustc-link-arg-bin=killer={}", object.display());
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    for path in ["HEAD"].into_iter().chain(git(&["symbolic-ref", "-q", "HEAD"]).as_deref()) {
        if let Some(file) = git(&["rev-parse", "--git-path", path]) {
            println!("cargo:rerun-if-changed={file}");
        }
    }
    let hash = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_default();
    println!("cargo:rustc-env=KILLER_GIT_HASH={hash}");
    // Startup (building the app, loading the first tile) overflowed the 1 MB main thread stack of a Windows
    // release build; the other desktop platforms give it 8 MB.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
        println!("cargo:rustc-link-arg-bins={}", if msvc { "/STACK:8388608" } else { "-Wl,--stack,8388608" });
    }
}
