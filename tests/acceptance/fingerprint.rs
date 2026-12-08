//! 内容指纹与 content_changed；同一条命令同时提交不合并。

use std::path::Path;

use crate::support::*;

/// 在 dir 里跑一次 `true`，返回这次执行记下的内容指纹（不在 git 里为 None）。
fn fp(e: &Env, dir: &Path) -> Option<String> {
    let r = e.aq_in(dir, &["run", "--", "true"]);
    assert_eq!(r.status(), "ok", "{}", r.stdout);
    e.q_str(&format!("SELECT fingerprint FROM executions WHERE id='{}'", r.id()))
}

fn worktree(repo: &Path, name: &str) -> std::path::PathBuf {
    let wt = repo.parent().unwrap().join(name);
    git(repo, &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
    wt
}

// CASE-REUSE-2
#[test]
fn same_commit_clean_same_fingerprint_across_worktrees() {
    let e = Env::new();
    let repo = e.work().join("repo");
    git_repo(&repo);
    let wt = worktree(&repo, "wt2");
    assert_eq!(fp(&e, &repo), fp(&e, &wt), "CASE-REUSE-2");
    std::fs::write(wt.join("a.txt"), "changed\n").unwrap();
    assert_ne!(fp(&e, &repo), fp(&e, &wt), "CASE-REUSE-2");
    let nogit = e.work().join("nogit");
    std::fs::create_dir_all(&nogit).unwrap();
    assert_eq!(fp(&e, &nogit), None, "CASE-REUSE-2 不在 git 里没有指纹");
}

// CASE-REUSE-2
#[test]
fn identical_dirty_and_revert() {
    let e = Env::new();
    let repo = e.work().join("repo");
    git_repo(&repo);
    let wt = worktree(&repo, "wt2");
    std::fs::write(repo.join("a.txt"), "same edit\n").unwrap();
    std::fs::write(wt.join("a.txt"), "same edit\n").unwrap();
    assert_eq!(fp(&e, &repo), fp(&e, &wt), "CASE-REUSE-2");
    std::fs::write(repo.join("a.txt"), "hello\n").unwrap();
    std::fs::write(wt.join("a.txt"), "hello\n").unwrap();
    let r = e.aq_in(&repo, &["run", "--wait", "0", "--", "true"]);
    let fp = e.q_str(&format!("SELECT fingerprint FROM executions WHERE id='{}'", r.id())).unwrap();
    assert!(!fp.contains("dirty"), "CASE-REUSE-2 改回原样后指纹回到 SHA：{fp}");
}

// CASE-REUSE-2
#[test]
fn untracked_counts_ignored_does_not() {
    let e = Env::new();
    let repo = e.work().join("repo");
    git_repo(&repo);
    let wt = worktree(&repo, "wt2");
    std::fs::create_dir_all(wt.join("build")).unwrap();
    std::fs::write(wt.join("build/out.o"), "x").unwrap();
    assert_eq!(fp(&e, &repo), fp(&e, &wt), "CASE-REUSE-2");
    std::fs::write(wt.join("notes.md"), "n").unwrap();
    assert_ne!(fp(&e, &repo), fp(&e, &wt), "CASE-REUSE-2");
}

// CASE-REUSE-2
#[test]
fn submodule_change_counts() {
    let e = Env::new();
    let sub = e.work().join("subsrc");
    git_repo(&sub);
    let repo = e.work().join("repo");
    git_repo(&repo);
    let out = std::process::Command::new("git")
        .args(["-c", "protocol.file.allow=always", "submodule", "add", "-q", sub.to_str().unwrap(), "External/Sub"])
        .current_dir(&repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    git(&repo, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qam", "sub"]);
    let before = e.aq_in(&repo, &["run", "--", "true"]);
    let fp0 = e.q_str(&format!("SELECT fingerprint FROM executions WHERE id='{}'", before.id())).unwrap();
    std::fs::write(repo.join("External/Sub/a.txt"), "sub change\n").unwrap();
    let after = e.aq_in(&repo, &["run", "--", "true"]);
    let fp1 = e.q_str(&format!("SELECT fingerprint FROM executions WHERE id='{}'", after.id())).unwrap();
    assert!(!fp0.contains("dirty"));
    assert!(fp1.contains("dirty"), "CASE-REUSE-2 子模块改动要进指纹：{fp1}");
}

// CASE-REUSE-2
#[test]
fn rebased_same_content_different_sha() {
    let e = Env::new();
    let repo = e.work().join("repo");
    git_repo(&repo);
    let wt = worktree(&repo, "wt2");
    git(
        &wt,
        &[
            "-c",
            "user.email=x@x",
            "-c",
            "user.name=x",
            "commit",
            "-q",
            "--allow-empty",
            "--amend",
            "--no-edit",
            "--date=2001-01-01T00:00:00",
        ],
    );
    assert_ne!(fp(&e, &repo), fp(&e, &wt), "CASE-REUSE-2");
}

// CASE-RUN-11
#[test]
fn same_command_at_once_runs_every_time() {
    let e = Env::new();
    let repo = e.work().join("repo");
    git_repo(&repo);
    let count = e.path("count");
    let mut dirs = vec![repo.clone(), repo.clone()];
    for i in 0..4 {
        dirs.push(worktree(&repo, &format!("wt{i}")));
    }
    let cmd = ["run", "--wait", "30", "--", "fake-task", "--secs", "2", "--count", count.to_str().unwrap()];
    let kids: Vec<_> = dirs
        .iter()
        .map(|d| {
            let mut c = e.command(&cmd);
            c.current_dir(d).stdout(std::process::Stdio::piped());
            c.spawn().unwrap()
        })
        .collect();
    let outs: Vec<Res> = kids.into_iter().map(|k| parse(k.wait_with_output().unwrap())).collect();
    let ids: std::collections::HashSet<String> = outs.iter().map(|o| o.id()).collect();
    assert_eq!(ids.len(), 6, "每次提交各是一次执行");
    assert!(outs.iter().all(|o| o.status() == "ok"));
    assert!(outs.iter().all(|o| o.one().get("reused").is_none()), "输出不带 reused");
    assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 6, "命令执行了 6 次");
}

// CASE-REUSE-5
#[test]
fn content_changed_while_running() {
    let e = Env::new();
    let repo = e.work().join("repo");
    git_repo(&repo);
    let r = e.aq_in(&repo, &["run", "--wait", "0", "--", "fake-task", "--secs", "2"]);
    std::fs::write(repo.join("a.txt"), "edited during build\n").unwrap();
    let s = e.aq(&["status", &r.id(), "--wait", "20"]);
    assert_eq!(s.status(), "ok");
    assert_eq!(s.one()["content_changed"], true);
}

// CASE-REUSE-6
#[test]
fn fingerprint_never_touches_index_or_lock() {
    let e = Env::new();
    let repo = e.work().join("repo");
    git_repo(&repo);
    std::fs::write(repo.join("a.txt"), "dirty\n").unwrap();
    let st0 = git(&repo, &["status", "--porcelain"]);
    let idx = repo.join(".git/index");
    let before = std::fs::metadata(&idx).unwrap().modified().unwrap();
    std::fs::write(repo.join(".git/index.lock"), "").unwrap(); // CASE-REUSE-6：别人持有 index.lock
    let r = e.aq_in(&repo, &["run", "--", "true"]);
    assert_eq!(r.status(), "ok");
    assert!(e.q_str(&format!("SELECT fingerprint FROM executions WHERE id='{}'", r.id())).unwrap().contains("dirty"));
    assert!(repo.join(".git/index.lock").exists(), "别人的 index.lock 不被删除");
    assert_eq!(std::fs::metadata(&idx).unwrap().modified().unwrap(), before, ".git/index 不被改写");
    std::fs::remove_file(repo.join(".git/index.lock")).unwrap();
    assert_eq!(git(&repo, &["status", "--porcelain"]), st0);
}

// CASE-RUN-3
#[test]
fn odd_cwd_and_argv_run_verbatim() {
    let e = Env::new();
    let dir = e.work().join("目录 with space");
    git_repo(&dir);
    let arg = "it's \"quoted\"\nline2";
    let r = e.aq_in(&dir, &["run", "--", "printf", "%s", arg]);
    assert_eq!(r.status(), "ok");
    assert_eq!(std::fs::read_to_string(r.one()["log"].as_str().unwrap()).unwrap(), arg);
}
