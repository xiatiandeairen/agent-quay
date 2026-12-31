//! 别的 aq 占着账本写锁时：原地等，不报错、不退出、不丢结果。
//! 占锁都超过 5 秒：以前等到 5 秒就放弃。

use std::time::{Duration, Instant};

use crate::support::*;

const LONG: Duration = Duration::from_secs(8);

/// 占住写锁，执行 f，满 d 后放开。
fn while_locked<T>(e: &Env, d: Duration, f: impl FnOnce() -> T) -> T {
    let c = e.db();
    c.execute_batch("BEGIN IMMEDIATE").unwrap();
    let t = Instant::now();
    let out = f();
    std::thread::sleep(d.saturating_sub(t.elapsed()));
    c.execute_batch("ROLLBACK").unwrap();
    out
}

#[test]
fn submitting_waits_for_the_write_lock() {
    let e = Env::new();
    e.aq(&["status"]);
    let child = while_locked(&e, LONG, || e.spawn(&["run", "--", "true"]));
    let r = parse(child.wait_with_output().unwrap());
    assert_eq!((r.code, r.status()), (0, "ok"), "{}", r.stdout);
}

#[test]
fn queued_tasks_keep_waiting_through_a_held_lock_in_order() {
    let e = Env::with_config(&DEFAULT_CONFIG.replace("heavy_slots = 2", "heavy_slots = 1"));
    let cmd = ["fake-task", "--secs", "1"];
    e.seed(&e.work(), &cmd, true, 1024);
    let first = e.aq(&["run", "--wait", "0", "--", "sh", "-c", "sleep 2"]);
    let ids: Vec<String> = (0..3).map(|_| e.aq(&["run", "--wait", "0", "--", "fake-task", "--secs", "1"]).id()).collect();
    let held = e.aq(&["hold", "ios-device"]);
    let waiting = e.aq(&["hold", "ios-device", "--wait", "0"]);
    while_locked(&e, LONG, || ());
    assert_eq!(e.aq(&["release", &held.id()]).code, 0);
    assert_eq!(e.wait_status(&waiting.id(), 20, &["held"]).status(), "held");
    for id in ids.iter().chain([&first.id()]) {
        assert_eq!(e.wait_status(id, 30, &["ok", "failed", "interrupted"]).status(), "ok");
    }
    let started: Vec<i64> = ids.iter().map(|id| e.q_i64(&format!("SELECT started_at FROM executions WHERE id='{id}'"))).collect();
    assert!(started.is_sorted(), "先提交的先跑：{started:?}");
    let log = e.aq_log();
    assert!(!log.contains("runner failed") && !log.contains("runner was gone"), "后台任务没有退出过：{log}");
}

#[test]
fn a_result_finished_under_a_held_lock_is_not_lost() {
    let e = Env::new();
    let r = e.aq(&["run", "--wait", "0", "--", "sh", "-c", "sleep 2; exit 7"]);
    assert_eq!(e.wait_status(&r.id(), 10, &["running"]).status(), "running");
    while_locked(&e, LONG, || ());
    let done = e.wait_status(&r.id(), 20, &["ok", "failed", "interrupted"]);
    assert_eq!((done.status(), done.one()["exit_code"].as_i64()), ("failed", Some(7)), "{}", done.stdout);
}

#[test]
fn waiting_for_the_lock_counts_towards_wait() {
    let e = Env::new();
    e.aq(&["status"]);
    let held = e.aq(&["hold", "ios-device"]);
    for args in
        [&["run", "--wait", "5", "--", "sleep", "20"][..], &["hold", "ios-device", "--wait", "5"], &["status", &held.id(), "--wait", "5"]]
    {
        let t = Instant::now();
        let child = while_locked(&e, Duration::from_secs(4), || e.spawn(args));
        child.wait_with_output().unwrap();
        assert!((Duration::from_secs(4)..Duration::from_secs(8)).contains(&t.elapsed()), "{args:?} 用了 {:?}", t.elapsed());
    }
}

/// 等到期限时账本正被占着：照已经查到的说，不改报 busy，也不再等一个 60 秒。
#[test]
fn a_held_lock_at_the_deadline_does_not_hide_the_result() {
    let e = Env::new();
    let id = e.aq(&["run", "--wait", "0", "--", "sleep", "60"]).id();
    assert_eq!(e.wait_status(&id, 10, &["running"]).status(), "running");
    for args in [&["status", &id, "--wait", "3"][..], &["status", &id, "--wait", "3", "--human"]] {
        let child = e.spawn(args);
        std::thread::sleep(Duration::from_secs(1)); // 开头那次检查先做完
        let (out, took) = while_locked(&e, Duration::from_secs(20), || {
            let t = Instant::now();
            (child.wait_with_output().unwrap(), t.elapsed())
        });
        let r = parse(out);
        assert!(r.code == 2 && r.stdout.contains("running") && !r.stdout.contains("busy"), "{args:?}: {} {}", r.code, r.stdout);
        assert!(took < Duration::from_secs(17), "{args:?} 用了 {took:?}");
    }
}

/// 占满几个核的命令会被改记重任务，这一笔也要写锁：拿不到时不能停下超时核对。
#[test]
fn timeout_is_enforced_while_the_lock_is_held() {
    let e = Env::new();
    e.env("AQ_T_HEAVY_WINDOW_S", "1").env("AQ_T_TIMEOUT_MIN_S", "4").env("AQ_T_TIMEOUT_MAX_S", "4");
    let pid = e.path("pid");
    // 占核的进程到 20 秒自己退出：aq 没停掉它们时（这条测试失败），不能一直占着机器
    let sh = format!("echo $$ > {}; for i in 1 2 3 4 5 6; do perl -e 'alarm 20; 1 while 1' & done; wait", pid.display());
    let r = e.aq(&["run", "--wait", "0", "--", "sh", "-c", &sh]);
    assert!(until(10, || std::fs::read_to_string(&pid).is_ok_and(|s| s.ends_with('\n'))));
    let alive =
        || std::process::Command::new("ps").args(["-p", std::fs::read_to_string(&pid).unwrap().trim()]).output().unwrap().status.success();
    let stopped = while_locked(&e, Duration::from_secs(14), || until(11, || !alive()));
    assert!(stopped, "锁被占着时超时照样停掉命令");
    assert_eq!(e.wait_status(&r.id(), 20, &["timeout", "interrupted"]).status(), "timeout");
}

#[test]
fn holding_the_lock_too_long_is_logged_with_where_the_time_went() {
    let e = Env::new();
    e.aq(&["run", "--", "true"]);
    // 系统读数换成管道：没人写就一直读不到。第一次是打开配置时读，马上给；第二次是检查里采样，这时它拿着写锁
    let (sys, real) = (e.path("sys.json"), e.path("sys.real"));
    std::fs::rename(&sys, &real).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(&sys).status().unwrap().success());
    let text = std::fs::read(&real).unwrap();
    let child = e.spawn(&["run", "--", "true"]);
    std::fs::write(&sys, &text).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    let mut pipe = std::fs::OpenOptions::new().write(true).open(&sys).unwrap();
    std::fs::rename(&real, &sys).unwrap(); // 之后的读数走普通文件
    std::io::Write::write_all(&mut pipe, &text).unwrap();
    drop(pipe);
    assert_eq!(parse(child.wait_with_output().unwrap()).code, 0);
    let log = e.aq_log();
    let secs = |l: &str, k: &str| l.split_once(k).and_then(|(_, r)| r.split_once('s')?.0.parse::<f64>().ok()).unwrap_or(-1.0);
    let slow = |l: &&str| secs(l, "held the ledger lock for ") >= 1.5 && secs(l, "probing the machine ") >= 1.5;
    let line = log.lines().find(slow).unwrap_or_else(|| panic!("没记下来：{log}"));
    assert!((0.0..1.0).contains(&secs(line, "starting processes ")), "{line}");
}
