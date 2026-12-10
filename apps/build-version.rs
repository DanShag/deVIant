use std::{path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=DEVIANT_BUILD_COMMIT");
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    for name in ["HEAD", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name])
            && Path::new(&path).is_file()
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    if let Some(head) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", &head])
        && Path::new(&path).is_file()
    {
        println!("cargo:rerun-if-changed={path}");
    }
    if let Some(commit) = std::env::var("DEVIANT_BUILD_COMMIT")
        .ok()
        .or_else(|| git(&["rev-parse", "HEAD"]))
        && matches!(commit.len(), 40 | 64)
        && commit.bytes().all(|b| b.is_ascii_hexdigit())
    {
        println!("cargo:rustc-env=DEVIANT_COMMIT={commit}");
    }

    // Agility SDK opt-in for `victory` on Windows (delay-loaded d3d12.dll reads
    // these data exports from the binary on first D3D12 call).
    if std::env::var("CARGO_PKG_NAME").as_deref() == Ok("victory")
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
    {
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKVersion,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKPath,DATA");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:d3d12.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
