//! 借出的设备是否在用：aq 之外的进程、aq run 的参数；借期（--for）。

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::support::*;

/// 每 0.7 秒做一次检查，持续 `secs` 秒，每次都要求借用仍为 held。
fn stays_held(e: &Env, id: &str, secs: f64, why: &str) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs_f64(secs) {
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(e.aq(&["status", id]).status(), "held", "{why}（第 {:.1} 秒）", t0.elapsed().as_secs_f64());
    }
}

fn reason_logged(e: &Env, id: &str, reason: &str) -> bool {
    e.aq_log().lines().any(|l| l.contains(id) && l.contains("\"to\":\"reclaimed\"") && l.contains(reason))
}

#[test]
fn av_leases_bounded_hold_time_reclaims_device_in_use() {
    let e = Env::new();
    e.env("AQ_T_IDLE_RECLAIM_S", "2").env("AQ_T_DEFAULT_HOLD_S", "6");
    let h = e.aq(&["hold", "ios-sim"]);
    let udid = h.one()["devices"][0]["id"].as_str().unwrap().to_string();
    let mut user = e.using_device(&udid);
    stays_held(&e, &h.id(), 4.5, "在用、没到借期");
    assert!(until(5, || e.aq(&["status", &h.id()]).status() == "reclaimed"), "过了 6 秒不管是否在用都收回");
    assert!(reason_logged(&e, &h.id(), "held past its hold time"), "{}", e.aq_log());
    let _ = user.kill();
    let _ = user.wait();
    assert!(until(10, || e.sims().is_empty()));
}

#[test]
fn declared_hold_time_reclaims_at_its_own_time() {
    let e = Env::new();
    e.env("AQ_T_IDLE_RECLAIM_S", "60");
    let h = e.aq(&["hold", "ios-sim", "ios-sim", "--for", "5s"]);
    let left = h.one()["expires_in_s"].as_i64().unwrap_or(-1);
    assert!((1..=5).contains(&left), "借到时给出距借期到的秒数：{}", h.stdout);
    stays_held(&e, &h.id(), 3.0, "没到声明的借期");
    assert!(until(5, || e.aq(&["status", &h.id()]).status() == "reclaimed"), "到了声明的借期收回");
    assert!(reason_logged(&e, &h.id(), "held past its hold time"), "{}", e.aq_log());
    assert!(until(10, || e.sims().is_empty()), "一组两台一起收回删掉：{:?}", e.sims());
}

#[test]
fn bad_hold_time_rejected_nothing_held() {
    let e = Env::new();
    for v in ["0m", "-1h", "abc", "3", "2w"] {
        let r = e.aq(&["hold", "ios-sim", &format!("--for={v}")]);
        assert_eq!((r.code, r.one()["reason"].as_str()), (3, Some("usage")), "{v}: {}", r.stdout);
    }
    assert!(e.sims().is_empty(), "写错时什么都不借出");
}

#[test]
fn run_naming_device_keeps_hold() {
    let e = Env::new();
    e.env("AQ_T_IDLE_RECLAIM_S", "2");
    let h = e.aq(&["hold", "ios-sim"]);
    let udid = h.one()["devices"][0]["id"].as_str().unwrap().to_string();
    let dest = format!("platform=iOS Simulator,id={udid}");
    let run = e.spawn(&["run", "--wait", "30", "--", "sh", "-c", "sleep 4", &dest]);
    stays_held(&e, &h.id(), 4.2, "aq run 的参数带着 UDID，提交和运行期间都算在用");
    let r = parse(run.wait_with_output().unwrap());
    assert_eq!(r.status(), "ok", "{}", r.stdout);
    assert!(until(6, || e.aq(&["status", &h.id()]).status() == "reclaimed"), "命令结束后没人用，按闲置收回");
    assert!(reason_logged(&e, &h.id(), "idle past the limit"));
}

#[test]
fn android_serial_in_process_args_counts_as_use() {
    let e = Env::new();
    e.env("AQ_T_IDLE_RECLAIM_S", "2");
    let h = e.aq(&["hold", "android-emu"]);
    assert_eq!(h.status(), "held", "{}", h.stdout);
    let serial = h.one()["devices"][0]["id"].as_str().unwrap().to_string();
    let mut user = e.using_device(&serial);
    stays_held(&e, &h.id(), 4.5, "进程参数整段带着 serial");
    let _ = user.kill();
    let _ = user.wait();
    let t0 = Instant::now();
    assert!(until(8, || e.aq(&["status", &h.id()]).status() == "reclaimed"), "没人用了按闲置收回");
    assert!(t0.elapsed() >= Duration::from_secs(1), "停用之后才开始计闲置");
    assert!(reason_logged(&e, &h.id(), "idle past the limit"));
    assert!(until(10, || e.emus().is_empty()));
}

/// 跑一条列进程要多花 ms 毫秒的 aq 命令，不等。
fn slow_scan(e: &Env, ms: u64, args: &[&str]) -> std::process::Child {
    let mut c = e.command(args);
    c.env("AQ_TEST_SCAN_MS", ms.to_string()).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped());
    c.spawn().unwrap()
}

#[test]
fn slow_process_scan_does_not_hold_the_ledger_lock() {
    let e = Env::new();
    assert_eq!(e.aq(&["hold", "ios-sim"]).status(), "held");
    let scan = slow_scan(&e, 8000, &["status"]);
    std::thread::sleep(Duration::from_millis(1500));
    let t = Instant::now();
    let r = e.aq(&["run", "--", "true"]);
    assert_eq!(r.status(), "ok", "{}", r.stdout);
    let took = t.elapsed();
    assert_eq!(parse(scan.wait_with_output().unwrap()).code, 0);
    assert!(took < Duration::from_secs(5), "别人在慢慢列进程时，照样能提交：用了 {took:?}");
}

/// 列完进程要等很久才拿到写锁：等的时候设备可能又有人用了，这次不按闲置收回，下次检查再看。
#[test]
fn stale_process_scan_never_reclaims_as_idle() {
    let e = Env::new();
    e.env("AQ_T_IDLE_RECLAIM_S", "3");
    let h = e.aq(&["hold", "ios-sim"]);
    assert_eq!(h.status(), "held", "{}", h.stdout);
    let udid = h.one()["devices"][0]["id"].as_str().unwrap().to_string();
    let c = e.db();
    c.execute_batch("BEGIN IMMEDIATE").unwrap();
    let check = e.spawn(&["status", &h.id()]); // 列进程时没人用，然后等锁
    std::thread::sleep(Duration::from_secs(4));
    let mut user = e.using_device(&udid);
    std::thread::sleep(Duration::from_secs(3));
    c.execute_batch("ROLLBACK").unwrap();
    let r = parse(check.wait_with_output().unwrap());
    let now = e.aq(&["status", &h.id()]);
    let _ = user.kill();
    let _ = user.wait();
    assert_eq!((r.status(), now.status()), ("held", "held"), "{}", e.aq_log());
}

/// 列进程本身就花了很久：读过的进程之后可能又有新的人用，也不算数。
#[test]
fn user_arriving_during_a_slow_scan_is_not_missed() {
    let e = Env::new();
    e.env("AQ_T_IDLE_RECLAIM_S", "3");
    let h = e.aq(&["hold", "ios-sim"]);
    assert_eq!(h.status(), "held", "{}", h.stdout);
    let udid = h.one()["devices"][0]["id"].as_str().unwrap().to_string();
    let check = slow_scan(&e, 6000, &["status", &h.id()]);
    std::thread::sleep(Duration::from_secs(3));
    let mut user = e.using_device(&udid);
    let r = parse(check.wait_with_output().unwrap());
    let _ = user.kill();
    let _ = user.wait();
    assert_eq!(r.status(), "held", "{}", e.aq_log());
}

// P1 一次进程探测（列全部进程、标 aq 后代、判定一台设备）的耗时，只记录不断言；`-- --nocapture` 看输出
#[test]
fn probe_cost_is_recorded() {
    let mut best = Duration::MAX;
    let mut n = 0;
    for _ in 0..5 {
        let t = Instant::now();
        let mut procs = aq_sys::procs::list_all();
        aq_core::usage::mark_aq_descendants(&mut procs, &HashSet::new());
        let _ = aq_core::usage::devices_in_use(&procs, ["00000000-0000-0000-0000-000000000000"]);
        best = best.min(t.elapsed());
        n = procs.len();
    }
    eprintln!("P1: {n} processes, best of 5 = {} ms", best.as_millis());
    assert!(n > 10, "列得到本机进程");
}
