//! 试跑和错开起步（配置 `trial_runs`）：分不出大小的命令被内存挡住时先跑起来，按实际用量记账。

use serde_json::json;

use crate::support::*;

fn env() -> Env {
    Env::with_config(&format!("trial_runs = true\n{DEFAULT_CONFIG}"))
}
fn status(e: &Env, id: &str) -> String {
    e.aq(&["status", id]).status().to_string()
}
fn log(e: &Env) -> String {
    std::fs::read_to_string(e.state().join("aq.log")).unwrap_or_default()
}
fn marked(e: &Env, id: &str) -> bool {
    e.state().join("trials").join(id).exists()
}

#[test]
fn unseen_commands_run_one_at_a_time_instead_of_waiting_for_pressure() {
    let e = env();
    e.set_sys_with(json!({"pressure": "warn"}));
    let a = e.aq(&["run", "--wait", "0", "--", "fake-task", "--secs", "3"]).id();
    assert!(until(10, || status(&e, &a) == "running"), "第一条马上试跑");
    let b = e.aq(&["run", "--wait", "1", "--", "fake-task", "--secs", "0.1"]);
    assert_eq!(b.status(), "queued", "名额占着，第二条先等：{}", b.stdout);
    assert_eq!(e.aq(&["status", &a, &b.id(), "--wait", "20"]).code, 0, "第一条跑完后第二条接着跑");
    assert_eq!(log(&e).matches("admitted on trial").count(), 2, "{}", log(&e));
    assert!(until(5, || !marked(&e, &a) && !marked(&e, &b.id())), "跑完清掉记录");
}

#[test]
fn switch_off_keeps_waiting_for_pressure() {
    let e = Env::new();
    e.set_sys_with(json!({"pressure": "warn"}));
    let a = e.aq(&["run", "--wait", "2", "--", "fake-task", "--secs", "0"]);
    assert_eq!(a.status(), "queued", "{}", a.stdout);
}

#[test]
fn trial_that_turns_out_big_finishes_and_low_memory_stops_the_next() {
    let e = env();
    e.set_sys_with(json!({"pressure": "warn"}));
    let a = e.aq(&["run", "--wait", "0", "--", "fake-task", "--mem", "1200M", "--secs", "3"]).id();
    assert!(until(10, || status(&e, &a) == "running"));
    e.set_sys_with(json!({"pressure": "warn", "mem_avail_mb": 10_000}));
    let b = e.aq(&["run", "--wait", "0", "--", "fake-task", "--secs", "0"]).id();
    assert_eq!(e.aq(&["status", &a, "--wait", "20"]).status(), "ok", "用超了也照常跑完");
    let still = e.aq(&["status", &b, "--wait", "2"]);
    assert_eq!(still.status(), "queued", "可用内存低于底线，不放下一条：{}", still.stdout);
}

#[test]
fn big_commands_start_one_after_another_when_room_is_short() {
    let e = env();
    let (a, b) = (["fake-task", "--secs", "3"], ["fake-task", "--secs", "0.2"]);
    e.seed(&e.work(), &a, true, 5_000);
    e.seed(&e.work(), &b, true, 5_000);
    e.set_sys_with(json!({"mem_avail_mb": 14_000}));
    let run = |argv: &[&str]| e.aq(&[&["run", "--wait", "0", "--"], argv].concat()).id();
    let first = run(&a);
    assert!(until(10, || status(&e, &first) == "running"));
    let second = run(&b);
    let s = e.aq(&["status", &second, "--wait", "1"]);
    assert_eq!((s.status(), &s.one()["waiting_for"]), ("queued", &json!(["mem"])), "{}", s.stdout);
    assert_eq!(e.aq(&["status", &second, "--wait", "20"]).status(), "ok");
}

#[test]
fn a_lost_record_books_the_full_estimate() {
    // 容量 5.5G：试跑按 1G 记时还放得下 2G 的命令，按原估计（约 5G）全额记账就放不下
    for (lose, want) in [(false, "ok"), (true, "queued")] {
        let e = Env::with_config(&format!("trial_runs = true\n{}", DEFAULT_CONFIG.replace("mem = \"28G\"", "mem = \"5.5G\"")));
        let known = ["fake-task", "--secs", "0"];
        e.seed(&e.work(), &["other"], false, 6_000);
        e.seed(&e.work(), &known, true, 2_000);
        e.set_sys_with(json!({"pressure": "warn"}));
        let t = e.aq(&["run", "--wait", "0", "--", "fake-task", "--secs", "8"]).id();
        assert!(until(10, || marked(&e, &t) && status(&e, &t) == "running"));
        if lose {
            std::fs::remove_file(e.state().join("trials").join(&t)).expect("remove");
        }
        e.set_sys_with(json!({}));
        let r = e.aq(&["run", "--wait", "3", "--", "fake-task", "--secs", "0"]);
        assert_eq!(r.status(), want, "lose={lose}: {}", r.stdout);
    }
}

#[test]
fn a_crash_before_commit_leaves_no_stale_record() {
    let e = env();
    e.set_sys_with(json!({"pressure": "warn"}));
    e.env("AQ_TEST_CRASH_AT", "before_commit");
    let id = e.aq(&["run", "--wait", "1", "--", "fake-task", "--secs", "2"]).id();
    assert!(marked(&e, &id), "提交前崩溃留下了记录");
    e.extra.borrow_mut().clear();
    e.set_sys_with(json!({}));
    assert!(until(10, || status(&e, &id) == "running"), "重新拉起，按常规放行");
    assert!(!marked(&e, &id), "常规放行不留试跑记录，不然会少记账");
}

#[test]
fn an_outgrown_trial_is_remembered() {
    let e = env();
    e.set_sys_with(json!({"pressure": "warn"}));
    let a = e.aq(&["run", "--wait", "0", "--", "fake-task", "--mem", "1200M", "--secs", "3"]).id();
    let grown = || std::fs::read(e.state().join("trials").join(&a)).is_ok_and(|b| !b.is_empty());
    assert!(until(10, || status(&e, &a) == "running" && grown()), "超过 1G 后记下来，回落了也按全额记账");
}

#[test]
fn the_largest_command_ever_seen_must_fit() {
    // 可用 20G 高于 42% 底线，但历史上有过 25G 的命令
    let e = env();
    e.seed(&e.work(), &["huge"], true, 30_000);
    e.set_sys_with(json!({"pressure": "warn", "mem_avail_mb": 20_000}));
    let a = e.aq(&["run", "--wait", "2", "--", "fake-task", "--secs", "0"]);
    assert_eq!(a.status(), "queued", "{}", a.stdout);
}

#[test]
fn leftover_records_of_finished_runs_are_swept() {
    let e = env();
    let a = e.aq(&["run", "--", "fake-task", "--secs", "0"]).id();
    std::fs::write(e.state().join("trials").join(&a), b"").expect("leftover");
    e.aq(&["run", "--", "fake-task", "--secs", "0.1"]);
    assert!(until(5, || !marked(&e, &a)), "下一条结束时顺手清掉");
}

#[test]
fn a_steady_stream_of_unseen_commands_cannot_starve_a_big_one() {
    // 容量 3G：大命令只能等满门槛后单独放行
    let e = Env::with_config(&format!("trial_runs = true\n{}", DEFAULT_CONFIG.replace("mem = \"28G\"", "mem = \"3G\"")));
    e.env("AQ_T_ALONE_AFTER_S", "4");
    let big = ["fake-task", "--secs", "0"];
    e.seed(&e.work(), &big, true, 5_000);
    let submit =
        |i: usize| e.aq(&["run", "--wait", "0", "--", "fake-task", "--secs", "1.5", "--exit", "0", "--touch", &format!("t{i}")]).id();
    let mut stream: Vec<String> = (0..3).map(submit).collect();
    let id = e.aq(&[&["run", "--wait", "0", "--"], &big[..]].concat()).id();
    let done = until(25, || {
        stream.push(submit(stream.len()));
        status(&e, &id) == "ok"
    });
    assert!(done, "{}", log(&e));
    assert!(log(&e).contains("admitted on trial"), "确实有试跑在插队：{}", log(&e));
}
