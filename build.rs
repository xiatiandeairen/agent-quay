//! 给二进制盖上编出它的提交：`aq --version` 打印 `aq 0.7.0 (430260e)`，工作区有未提交的改动时加 `-dirty`，
//! 不在 git 检出里编（如从 crates 包）时是 `unknown`。本地 `just install` 装的是哪个提交，一看就知道。
use std::process::Command;

fn git(dir: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let commit = git(&dir, &["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "unknown".to_string());
    let dirty =
        git(&dir, &["status", "--porcelain", "--", "src", "crates", "Cargo.toml", "Cargo.lock", "build.rs"]).is_some_and(|s| !s.is_empty());
    let pkg = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    println!("cargo:rustc-env=AQ_VERSION={pkg} ({commit}{})", if dirty { "-dirty" } else { "" });
    // 声明了 rerun-if-changed 后 Cargo 只看这些路径：源码也要列上，否则改了文件没暂存时 -dirty 不出现
    for p in ["src", "crates", "Cargo.toml", "Cargo.lock", "build.rs"] {
        println!("cargo:rerun-if-changed={p}");
    }
    if let Some(git_dir) = git(&dir, &["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={git_dir}/HEAD");
        println!("cargo:rerun-if-changed={git_dir}/index");
    }
}
