//! aq status --top --json：面板内容打印一次，给别的程序读。

use std::collections::BTreeMap;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::support::*;

fn top(e: &Env) -> Value {
    let r = e.aq(&["status", "--top", "--json"]);
    assert_eq!((r.code, r.stdout.lines().count(), r.lines.len()), (0, 1, 1), "只打印一行、一个对象：{}", r.stdout);
    r.one().clone()
}

fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = v.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    k.sort_unstable();
    k
}

/// aq status 的 waiting_for 取值 → 面板上的英文词。
fn word(code: &str) -> String {
    match code {
        "heavy" => "heavy slot".into(),
        "mem" => "memory".into(),
        "mem_pressure" => "memory pressure".into(),
        "disk_full" => "disk (needs cleanup)".into(),
        account if account.starts_with("account:") => account.replacen(':', " ", 1),
        other => panic!("这个测试没造出的等待原因：{other}"),
    }
}

/// id →（状态，等待原因）。
type Rows = BTreeMap<String, (String, Vec<String>)>;

/// aq status 里的执行（ex_）或借用（hd_）。
fn from_status(lines: &[Value], prefix: &str) -> Rows {
    lines
        .iter()
        .filter_map(|v| Some((v["id"].as_str().filter(|i| i.starts_with(prefix))?, v)))
        .map(|(id, v)| {
            let why = v["waiting_for"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(word).collect()).unwrap_or_default();
            (id.to_string(), (v["status"].as_str().unwrap_or_default().to_string(), why))
        })
        .collect()
}

fn from_top(rows: &Value) -> Rows {
    rows.as_array()
        .expect("数组")
        .iter()
        .map(|v| {
            let why = v["wait"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
            (v["id"].as_str().expect("id").to_string(), (v["status"].as_str().expect("status").to_string(), why))
        })
        .collect()
}

fn assert_same_as_status(e: &Env) -> Rows {
    let s = e.aq(&["status"]);
    let t = top(e);
    let tasks = from_top(&t["tasks"]);
    assert_eq!(tasks, from_status(&s.lines, "ex_"), "任务、状态、等待原因和 aq status 一致");
    assert_eq!(from_top(&t["holds"]).len(), from_status(&s.lines, "hd_").len(), "借用条数一致");
    let status_of = |r: Rows| r.into_iter().map(|(id, (st, _))| (id, st)).collect::<BTreeMap<_, _>>();
    assert_eq!(status_of(from_top(&t["holds"])), status_of(from_status(&s.lines, "hd_")), "借用和状态一致");
    assert_eq!(from_top(&t["holds"]), from_status(&s.lines, "hd_"), "借用的等待原因和 aq status 一致");
    let count = |st: &str| tasks.values().filter(|r| r.0 == st).count();
    for (k, n) in [("running", count("running")), ("queued", count("queued"))] {
        assert_eq!((&t[k], &s.one()[k]), (&json!(n), &json!(n)), "{k}：{t}");
    }
    tasks
}

// 任务数和等待原因与 aq status 一致（规则 contract/top-json-matches-status）
#[test]
fn av_top_json_matches_status_json_tasks_and_wait_reasons_match_status() {
    let e = Env::with_config(&DEFAULT_CONFIG.replace("heavy_slots = 2", "heavy_slots = 1"));
    assert_eq!(assert_same_as_status(&e).len(), 0, "空机器");
    let cmd = ["fake-task", "--secs", "60"];
    e.seed(&e.work(), &cmd, true, 1024);
    let args = [&["run", "--wait", "0", "--"][..], &cmd].concat();
    let ids: Vec<String> = (0..3).map(|_| e.aq(&args).id()).collect();
    assert_eq!(e.wait_status(&ids[0], 10, &["running"]).status(), "running");
    assert_eq!(e.aq(&["hold", "desktop"]).status(), "held");
    assert_eq!(e.aq(&["hold", "browser", "--account", "alice"]).status(), "held");
    let waiting = e.aq(&["hold", "browser", "--account", "alice", "--wait", "0"]);
    assert_eq!(from_top(&top(&e)["holds"])[&waiting.id()], ("waiting".into(), vec!["account alice".into()]));
    let rows = assert_same_as_status(&e);
    assert_eq!(rows[&ids[0]], ("running".into(), vec![]), "在跑的没有等待原因");
    assert_eq!(rows[&ids[1]], ("queued".into(), vec!["heavy slot".into()]));
    // 同时缺几类：每类一项
    e.set_sys_with(json!({"pressure": "warn", "disk_free_mb": 10_000}));
    let rows = assert_same_as_status(&e);
    assert!(rows[&ids[1]].1.len() >= 2, "几个原因各占一项：{rows:?}");
    for id in &ids {
        e.aq(&["cancel", id]);
    }
}

// 字段公开后只加、不改名、不删
#[test]
fn json_fields_are_stable() {
    let e = Env::new();
    let q = e.aq(&["run", "--wait", "0", "--", "fake-task", "--secs", "60"]);
    let h = e.aq(&["hold", "browser", "--account", "alice"]);
    let w = e.aq(&["hold", "browser", "desktop", "--account", "alice", "--wait", "0"]);
    assert_eq!((h.status(), w.status()), ("held", "waiting"), "{} {}", h.stdout, w.stdout);
    let t = top(&e);
    let want = [
        "cpu_pct",
        "disk_pct",
        "heavy_slots",
        "heavy_used",
        "held",
        "holds",
        "mem_pct",
        "mem_pressure",
        "queued",
        "running",
        "swapping",
        "tasks",
    ];
    assert_eq!(keys(&t), want);
    assert_eq!((&t["held"], &t["heavy_slots"], &t["cpu_pct"], &t["disk_pct"]), (&json!(1), &json!(2), &json!(20), &json!(50)), "{t}");
    assert_eq!(keys(&t["tasks"][0]), ["first", "heavy", "id", "place", "secs", "status", "wait", "what"]);
    assert!(t["tasks"][0]["wait"].is_array() && t["tasks"][0]["secs"].is_i64(), "{t}");
    let hold = |id: &str| t["holds"].as_array().and_then(|a| a.iter().find(|v| v["id"] == id)).cloned().unwrap_or_default();
    let (held, waiting) = (hold(&h.id()), hold(&w.id()));
    assert_eq!(keys(&held), ["accounts", "devices", "first", "id", "owner_pid", "place", "secs", "status", "wait", "what"]);
    assert_eq!(keys(&waiting), keys(&held), "等待中的借用字段一样");
    assert_eq!((&held["devices"], &held["accounts"]), (&h.one()["devices"], &json!(["alice"])), "设备 id 完整，和 aq hold 给的一样");
    assert_eq!(held["owner_pid"], Value::Null, "认不出借用者");
    assert_eq!(waiting["devices"], json!([{"type": "browser", "id": null}, {"type": "desktop", "id": null}]), "还没分到设备：报请求的类型");
    assert_eq!(waiting["what"], "browser, desktop, account alice", "等待中的借用也说得出要什么");
    e.aq(&["cancel", &q.id()]);
}

#[test]
fn json_names_the_owner_when_identified() {
    let e = Env::new();
    let mut c = e.as_process("fakeagent", &[("CLAUDECODE", "1"), ("AQ_T_AGENT_ARGV0", "fakeagent")], "aq hold desktop; sleep 60; true");
    assert!(until(10, || top(&e)["held"] == 1), "{}", top(&e));
    assert_eq!(top(&e)["holds"][0]["owner_pid"], json!(c.id()));
    let _ = c.kill();
    let _ = c.wait();
}

#[test]
fn json_keeps_the_whole_command() {
    let e = Env::new();
    let long = "x".repeat(600);
    let q = e.aq(&["run", "--wait", "0", "--", "sh", "-c", "sleep 60", &long, "two\nlines \"quoted\""]);
    let t = top(&e);
    assert_eq!(t["tasks"][0]["what"], json!(format!("sh -c sleep 60 {long} two\nlines \"quoted\"")));
    e.aq(&["cancel", &q.id()]);
}

// 终端里也只打印一次就退出，不进入每 0.5 秒重画
#[test]
fn json_prints_once_in_a_terminal() {
    let e = Env::new();
    let base = e.command(&[]);
    let mut c = Command::new("/usr/bin/script");
    c.args(["-q", "/dev/null", AQ, "status", "--top", "--json"]).env_clear().current_dir(e.work());
    c.envs(base.get_envs().filter_map(|(k, v)| Some((k, v?)))).stdin(Stdio::null()).stdout(Stdio::piped());
    let mut p = c.spawn().expect("script");
    let exited = until(10, || matches!(p.try_wait(), Ok(Some(_))));
    let _ = p.kill();
    let out = parse(p.wait_with_output().expect("output")).stdout;
    assert!(exited, "没有自己退出");
    // script 读到输入结束时自己先写一个 ^D 和退格，从第一个 { 起才是 aq 的输出
    let one: Value = serde_json::from_str(out.find('{').map_or("", |i| &out[i..])).unwrap_or_default();
    assert!(one["tasks"].is_array() && !out.contains('\x1b'), "整个输出是一个对象、没有控制码：{out:?}");
}

#[test]
fn json_without_top_or_with_other_views_is_usage() {
    let e = Env::new();
    for args in
        [&["--json"][..], &["ex_1", "--json"], &["--json", "--human"], &["--top", "--json", "--human"], &["--top", "--json", "ex_1"]]
    {
        let r = e.aq(&[&["status"][..], args].concat());
        assert_eq!((r.code, r.one()["reason"].as_str()), (3, Some("usage")), "{args:?}：{}", r.stdout);
    }
    let r = e.aq(&["status", "--json"]);
    assert!(r.one()["message"].as_str().unwrap_or_default().contains("--top"), "说出该怎么写：{}", r.stdout);
}
