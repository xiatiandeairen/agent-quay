//! 用户点名排到最前：aq first <id> [--undo]。只改先后，不改已等的时间，不动正在跑的。

use serde_json::{json, Value};

use crate::support::*;

fn one_slot() -> Env {
    Env::with_config(&DEFAULT_CONFIG.replace("heavy_slots = 2", "heavy_slots = 1"))
}

/// 占住唯一的重任务名额，再排 n 个。返回（在跑的，排队的）。
fn queue(e: &Env, n: usize) -> (String, Vec<String>) {
    let cmd = ["fake-task", "--secs", "60"];
    e.seed(&e.work(), &cmd, true, 1024);
    let args = [&["run", "--wait", "0", "--"][..], &cmd].concat();
    let running = e.aq(&args).id();
    assert_eq!(e.wait_status(&running, 10, &["running"]).status(), "running");
    let ids: Vec<String> = (0..n)
        .map(|_| {
            // 排队的先后按提交时刻，隔开几毫秒
            std::thread::sleep(std::time::Duration::from_millis(5));
            e.aq(&args).id()
        })
        .collect();
    let evaluated = "SELECT count(*) FROM executions WHERE status = 'queued' AND heavy IS NOT NULL";
    assert!(until(10, || e.q_i64(evaluated) == n as i64));
    (running, ids)
}

fn top(e: &Env) -> Value {
    e.aq(&["status", "--top", "--json"]).one().clone()
}

/// 排队的 id，按 place 排；place 从 1 开始、不重不漏。
fn order(e: &Env) -> Vec<String> {
    let t = top(e);
    let all = ["tasks", "holds"].iter().flat_map(|k| t[k].as_array().cloned().unwrap_or_default());
    let mut v: Vec<(i64, String)> =
        all.filter_map(|r| Some((r["place"].as_i64()?, r["id"].as_str().unwrap_or_default().to_string()))).collect();
    v.sort();
    assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), (1..=v.len() as i64).collect::<Vec<_>>(), "{t}");
    v.into_iter().map(|x| x.1).collect()
}

fn row(e: &Env, id: &str) -> Value {
    let t = top(e);
    let all = ["tasks", "holds"].iter().flat_map(|k| t[k].as_array().cloned().unwrap_or_default()).collect::<Vec<_>>();
    all.into_iter().find(|r| r["id"] == id).unwrap_or_default()
}

#[test]
fn av_first_last_named_goes_to_the_front_and_can_step_back() {
    let e = one_slot();
    let (running, q) = queue(&e, 3);
    let submitted = |id: &str| e.q_i64(&format!("SELECT submitted_at FROM executions WHERE id = '{id}'"));
    let before = submitted(&q[2]);
    assert_eq!(order(&e), q);
    assert_eq!(row(&e, &running)["place"], Value::Null, "在跑的没有名次");
    assert_eq!(e.aq(&["first", &q[2]]).code, 0);
    assert_eq!(e.aq(&["first", &q[1]]).code, 0);
    assert_eq!(order(&e), [q[1].clone(), q[2].clone(), q[0].clone()]);
    assert_eq!((&row(&e, &q[1])["first"], &row(&e, &q[0])["first"]), (&json!(true), &json!(false)));
    assert_eq!(submitted(&q[2]), before, "已等的时间照旧从提交算");
    assert_eq!(e.aq(&["status", &running]).status(), "running", "不打断正在跑的");
    let r = e.aq(&["first", &q[1], "--undo"]);
    assert_eq!((r.code, r.id()), (0, q[1].clone()));
    assert_eq!(order(&e), [q[2].clone(), q[0].clone(), q[1].clone()], "回到原来的位置");
    assert_eq!(e.aq(&["first", &q[0], "--undo"]).code, 0, "没点过的，撤回什么都不变");
    assert_eq!(order(&e), [q[2].clone(), q[0].clone(), q[1].clone()]);
    // 名额空出来，先开始的是点名的那个
    e.aq(&["cancel", &running]);
    assert_eq!(e.wait_status(&q[2], 15, &["running"]).status(), "running");
    assert_eq!((e.aq(&["status", &q[0]]).status(), e.aq(&["status", &q[1]]).status()), ("queued", "queued"));
    for id in &q {
        e.aq(&["cancel", id]);
    }
}

#[test]
fn av_first_only_what_still_waits() {
    let e = one_slot();
    let (running, q) = queue(&e, 1);
    let r = e.aq(&["first", &running]);
    assert_eq!((r.code, r.status()), (3, "rejected"), "{}", r.stdout);
    assert!(r.stdout.contains("already running"), "{}", r.stdout);
    e.aq(&["cancel", &q[0]]);
    let r = e.aq(&["first", &q[0]]);
    assert!(r.code == 3 && r.stdout.contains("already cancelled"), "{}", r.stdout);
    assert_eq!(e.aq(&["first", "ex_nothere"]).code, 3);
    let held = e.aq(&["hold", "desktop"]);
    let r = e.aq(&["first", &held.id()]);
    assert!(r.code == 3 && r.stdout.contains("already held"), "{}", r.stdout);
    e.aq(&["cancel", &running]);
}

#[test]
fn a_hold_can_go_first_and_says_what_it_waits_for() {
    let e = Env::new();
    let h0 = e.aq(&["hold", "browser", "--account", "alice"]);
    let wait = |_: usize| {
        std::thread::sleep(std::time::Duration::from_millis(5));
        e.aq(&["hold", "browser", "--account", "alice", "--wait", "0"]).id()
    };
    let q: Vec<String> = (0..2).map(wait).collect();
    assert_eq!(row(&e, &q[0])["wait"], json!(["account alice"]));
    assert_eq!(row(&e, &h0.id())["wait"], json!([]));
    assert_eq!(e.aq(&["first", &q[1]]).code, 0);
    assert_eq!(order(&e), [q[1].clone(), q[0].clone()]);
    e.aq(&["release", &h0.id()]);
    assert_eq!(e.aq(&["status", &q[1], "--wait", "15"]).status(), "held");
    assert_eq!(e.aq(&["status", &q[0]]).status(), "waiting");
}

#[test]
fn naming_several_at_once_keeps_one_order() {
    let e = one_slot();
    let (running, q) = queue(&e, 4);
    let mut calls: Vec<_> = q.iter().chain(q.iter()).map(|id| e.spawn(&["first", id])).collect();
    for c in &mut calls {
        assert!(c.wait().expect("wait").success());
    }
    let after = order(&e);
    let mut same = after.clone();
    same.sort();
    let mut all = q.clone();
    all.sort();
    assert_eq!(same, all, "一个不多、一个不少");
    assert_eq!(order(&e), after, "先后定了就不变");
    for id in std::iter::once(&running).chain(&q) {
        e.aq(&["cancel", id]);
    }
}

#[test]
fn json_says_heavy_and_memory_pressure() {
    let e = one_slot();
    let (running, q) = queue(&e, 1);
    assert_eq!(row(&e, &running)["heavy"], json!(true));
    let t = top(&e);
    assert_eq!((&t["mem_pressure"], &t["swapping"]), (&json!("normal"), &json!(false)), "{t}");
    e.set_sys_with(json!({"pressure": "critical", "swapping": true}));
    let t = top(&e);
    assert_eq!((&t["mem_pressure"], &t["swapping"]), (&json!("critical"), &json!(true)), "{t}");
    for id in [&running, &q[0]] {
        e.aq(&["cancel", id]);
    }
}
