//! 任务依赖的东西：前面等着的借用不拖住久等的执行；同一个编译槽一次只放一条；借期到了，等它的命令跑完再收回。

use std::path::Path;

use serde_json::json;

use crate::support::*;

fn waiting_for(e: &Env, id: &str) -> serde_json::Value {
    e.aq(&["status", id]).one()["waiting_for"].clone()
}

#[test]
fn av_progress_overdue_exec_runs_past_a_hold_waiting_for_memory() {
    let e = Env::new();
    e.env("AQ_T_ALONE_AFTER_S", "3");
    e.set_sys_with(json!({"pressure": "warn"}));
    let h = e.aq(&["hold", "ios-sim", "--wait", "0"]);
    assert_eq!(h.status(), "waiting", "{}", h.stdout);
    let r = e.aq(&["run", "--wait", "1", "--", "fake-task"]);
    assert_eq!(r.status(), "queued", "没等满门槛：{}", r.stdout);
    assert_eq!(e.aq(&["status", &r.id(), "--wait", "20"]).status(), "ok");
    assert!(e.aq_log().contains("admitted_alone after"), "{}", e.aq_log());
    assert_eq!(e.aq(&["status", &h.id()]).status(), "waiting", "借用自己照旧等内存");
}

/// 假 agb：在最后一个参数说的文件出现前一直占着，像真的 agb 那样整个运行期间不放槽。
fn fake_agb(e: &Env) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = e.path("agb");
    std::fs::write(&p, "#!/bin/sh\nfor f; do :; done\nwhile [ ! -e \"$f\" ]; do sleep 0.1; done\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

#[test]
fn builds_of_one_project_wait_in_the_queue_not_in_a_slot() {
    let e = Env::new();
    let agb = fake_agb(&e);
    let (app, wt, other) = (e.work().join("app"), e.path("app-wt"), e.work().join("other"));
    git_repo(&app);
    git(&app, &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
    git_repo(&other);
    let stop = |n: &str| e.path(n).display().to_string();
    let run = |dir: &Path, n: &str| e.aq_in(dir, &["run", "--wait", "0", "--", "env", "A=1", &agb, "cargo", "build", &stop(n)]).id();
    let a = run(&app, "a");
    assert!(until(10, || e.aq(&["status", &a]).status() == "running"));
    let b = run(&wt, "b");
    let c = run(&other, "c");
    assert!(until(10, || e.aq(&["status", &c]).status() == "running"), "别的项目照常开始");
    assert_eq!(e.aq(&["status", &b]).status(), "queued", "同一个仓库的另一个 worktree 等槽");
    assert_eq!(waiting_for(&e, &b), json!(["build_slot"]));
    std::fs::write(e.path("a"), "").unwrap();
    assert_eq!(e.aq(&["status", &a, "--wait", "20"]).status(), "ok");
    assert!(until(10, || e.aq(&["status", &b]).status() == "running"), "槽空了接着跑");
    std::fs::write(e.path("b"), "").unwrap();
    std::fs::write(e.path("c"), "").unwrap();
    assert_eq!(e.aq(&["status", &b, &c, "--wait", "20"]).code, 0);
    assert!(until(5, || std::fs::read_dir(e.state().join("slots")).unwrap().count() == 0), "跑完清掉记录");
}

#[test]
fn clones_with_the_same_origin_share_a_slot() {
    let e = Env::new();
    let agb = fake_agb(&e);
    let dirs = [e.work().join("one"), e.work().join("two")];
    for d in &dirs {
        git_repo(d);
        git(d, &["remote", "add", "origin", "https://user:token-abc@example.com/app.git"]);
    }
    let ids: Vec<String> = dirs
        .iter()
        .map(|d| {
            e.aq_in(d, &["run", "--wait", "0", "--", &agb, "xcodebuild", "-scheme", "A", "build", &e.path("go").display().to_string()]).id()
        })
        .collect();
    assert!(until(10, || waiting_for(&e, &ids[1]) == json!(["build_slot"])));
    let kept = std::fs::read_to_string(e.state().join("slots").join(&ids[1])).unwrap();
    assert!(!kept.contains("token") && !kept.contains("example"), "地址里可能有令牌，不写进状态目录：{kept}");
    std::fs::write(e.path("go"), "").unwrap();
    assert_eq!(e.aq(&["status", &ids[0], &ids[1], "--wait", "20"]).code, 0);
}

#[test]
fn av_leases_bounded_expired_hold_is_kept_until_the_command_waiting_for_it_ends() {
    let e = Env::new();
    e.env("AQ_T_DEFAULT_HOLD_S", "3");
    let h = e.aq(&["hold", "ios-sim"]);
    let udid = h.one()["devices"][0]["id"].as_str().unwrap().to_string();
    e.set_sys_with(json!({"pressure": "warn"}));
    let r = e.aq(&["run", "--wait", "5", "--", "fake-task", "--secs", "1", "--touch", &format!("/dev/null,id={udid}")]);
    assert_eq!(r.status(), "queued", "{}", r.stdout);
    assert_eq!(e.aq(&["status", &h.id()]).status(), "held", "过了借期，还有命令排着队要用它");
    e.set_sys(30_000, 500_000);
    assert!(e.wait_status(&r.id(), 20, &["running", "ok", "failed"]).status() != "queued");
    assert_eq!(e.sims().len(), 1, "开始跑的时候模拟器还在");
    e.aq(&["status", &r.id(), "--wait", "20"]);
    assert!(until(5, || e.aq(&["status", &h.id()]).status() == "reclaimed"), "跑完就收回");
    assert!(e.aq_log().contains("held past its hold time"), "{}", e.aq_log());
    assert!(until(10, || e.sims().is_empty()));
}
