//! 配置 `slim_sims`：借出的 iOS 模拟器在第一次启动前写好关停名单；启动后读回对不上就换一台完整的；借用方知道哪台是精简的。
//! 假 simctl 只认启动那一刻已经写好的名单，和真的一样。

use crate::support::*;

fn env() -> Env {
    Env::with_config(&format!("slim_sims = true\n{DEFAULT_CONFIG}"))
}

fn calls(e: &Env, what: &str) -> usize {
    std::fs::read_to_string(e.path("sim/calls.log")).unwrap_or_default().lines().filter(|l| l.starts_with(what)).count()
}

/// 这台启动时关掉了几个服务。
fn off(e: &Env, udid: &str) -> usize {
    std::fs::read_to_string(e.path("sim/off").join(udid)).unwrap_or_default().lines().count()
}

fn dev(r: &Res, i: usize) -> (String, bool) {
    let d = &r.one()["devices"][i];
    (d["id"].as_str().unwrap_or_default().to_string(), d["slim"].as_bool().unwrap_or(false))
}

fn message(r: &Res) -> &str {
    r.one()["message"].as_str().unwrap_or_default()
}

#[test]
fn switch_off_by_default_and_stock_is_accepted_anyway() {
    let e = Env::new();
    for arg in ["ios-sim", "ios-sim+stock"] {
        let r = e.aq(&["hold", arg]);
        assert_eq!(r.status(), "held", "{arg}: {}", r.stdout);
        assert!(!dev(&r, 0).1 && r.one().get("message").is_none(), "{arg}: {}", r.stdout);
    }
    assert!(!e.path("simroot").exists(), "不写名单");
    assert_eq!(calls(&e, "spawn"), 0, "不多调 simctl");
}

#[test]
fn slim_simulator_is_told_in_hold_and_status() {
    let e = env();
    let r = e.aq(&["hold", "ios-sim"]);
    assert_eq!(r.status(), "held", "{}", r.stdout);
    let (udid, slim) = dev(&r, 0);
    assert!(slim, "{}", r.stdout);
    assert_eq!(off(&e, &udid), 105, "名单在启动前就写好");
    assert_eq!(calls(&e, "create"), 1);
    for want in
        ["EventKit reminders", "widgets", "Live Activities", "Spotlight", "HealthKit", "WatchConnectivity", "photo", "ios-sim+stock"]
    {
        assert!(message(&r).contains(want), "缺 {want}：{}", r.stdout);
    }
    let one = e.aq(&["status", &r.id()]);
    assert!(dev(&one, 0).1 && message(&one) == message(&r), "{}", one.stdout);
    let all = e.aq(&["status"]);
    let line = all.lines.iter().find(|l| l["id"] == r.id().as_str()).unwrap();
    assert!(line["devices"][0]["slim"] == true && line.get("message").is_none(), "列全机时只标出来：{}", all.stdout);
    let human = String::from_utf8_lossy(&e.command(&["status", "--human"]).output().unwrap().stdout).into_owned();
    assert!(human.contains(&format!("{udid} (slim)")), "{human}");
    let mark = e.state().join(format!("holds/{}.slim", r.id()));
    assert!(mark.exists());
    assert_eq!(e.aq(&["release", &r.id()]).status(), "released");
    assert!(!mark.exists(), "归还后不留记录");
}

#[test]
fn stock_is_per_device_and_combines_with_version_and_model() {
    let e = env();
    let r = e.aq(&["hold", "ios-sim+stock@26.2:iPhone 16 Pro", "ios-sim@26.2"]);
    assert_eq!(r.status(), "held", "{}", r.stdout);
    let ((a, a_slim), (b, b_slim)) = (dev(&r, 0), dev(&r, 1));
    assert!(!a_slim && b_slim, "{}", r.stdout);
    assert_eq!((off(&e, &a), off(&e, &b)), (0, 105));
    let made = std::fs::read_to_string(e.path("sim/created.log")).unwrap();
    assert!(made.lines().next().unwrap_or_default().contains("iPhone 16 Pro com.apple.CoreSimulator.SimRuntime.iOS-26-2"), "{made}");
    let r = e.aq(&["hold", "ios-sim+stock"]);
    assert!(!dev(&r, 0).1 && message(&r).is_empty(), "只写 +stock 也要记进账本、到创建时还认得：{}", r.stdout);
    for bad in ["android-emu+stock", "ios-sim+slim"] {
        assert_eq!(e.aq(&["hold", bad]).code, 3, "{bad}");
    }
}

#[test]
fn stock_replaces_a_device_that_cannot_be_confirmed_slim() {
    for (inject, why) in [
        ("ignore_slim", "105 of 105 services are not reported as switched off"),
        ("partial_slim", "1 of 105 services are not reported as switched off"),
        ("fail_slim_boot", "slim boot failed"),
    ] {
        let e = env();
        std::fs::write(e.path("sim").join(inject), "").unwrap();
        let r = e.aq(&["hold", "ios-sim"]);
        assert_eq!(r.status(), "held", "{inject}: {}", r.stdout);
        let (udid, slim) = dev(&r, 0);
        assert!(!slim && message(&r).is_empty(), "{inject}：没确认就不能说它精简：{}", r.stdout);
        assert_eq!((off(&e, &udid), e.sims().len()), (0, 1), "{inject}：借出的是完整的，第一台已删");
        let log = e.aq_log();
        assert!(log.contains(why) && log.contains(&format!("lending a stock one, {udid}")), "{inject}: {log}");
        let one = e.aq(&["status", &r.id()]);
        assert!(!dev(&one, 0).1 && message(&one).is_empty(), "{}", one.stdout);
    }
}

#[test]
fn both_attempts_failing_rejects_the_hold_and_leaves_nothing() {
    let e = env();
    std::fs::write(e.path("sim/fail_boot"), "").unwrap();
    let r = e.aq(&["hold", "ios-sim"]);
    assert_eq!((r.status(), r.one()["reason"].as_str()), ("rejected", Some("device_error")), "{}", r.stdout);
    assert!(e.sims().is_empty(), "{:?}", e.sims());
    assert_eq!(e.q_i64("SELECT count(*) FROM hold_devices"), 0);
}

#[test]
fn slim_simulators_are_booked_like_stock_ones() {
    let mem_pct = |cfg: &str| {
        let e = Env::with_config(&format!("{cfg}{DEFAULT_CONFIG}"));
        assert_eq!(e.aq(&["hold", "ios-sim", "ios-sim", "ios-sim"]).status(), "held");
        e.aq(&["status"]).one()["mem_pct"].as_i64()
    };
    assert_eq!(mem_pct("slim_sims = true\n"), mem_pct(""));
}

/// 状态目录里放借用记录的目录改成只读：精简这件事记不下来。
fn holds_writable(e: &Env, yes: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if yes { 0o700 } else { 0o500 };
    std::fs::set_permissions(e.state().join("holds"), std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn stock_replaces_a_slim_device_that_cannot_be_recorded() {
    let e = env();
    e.aq(&["status"]); // 先把状态目录建好
    holds_writable(&e, false);
    let r = e.aq(&["hold", "ios-sim@26.2:iPhone 16 Pro"]);
    holds_writable(&e, true);
    assert_eq!(r.status(), "held", "{}", r.stdout);
    let (udid, slim) = dev(&r, 0);
    assert!(!slim && message(&r).is_empty(), "{}", r.stdout);
    assert_eq!(off(&e, &udid), 0, "借用方不知道它精简，就不能借精简的");
    assert_eq!(e.sims().len(), 1, "记不下来的那台已删");
    let made = std::fs::read_to_string(e.path("sim/created.log")).unwrap();
    assert_eq!(made.matches("iPhone 16 Pro com.apple.CoreSimulator.SimRuntime.iOS-26-2").count(), 2, "换的那台版本、机型不变：{made}");
    let log = e.aq_log();
    assert!(log.contains("cannot record that") && log.contains(&format!("lending a stock one, {udid}")), "{log}");
}

#[test]
fn record_of_slim_devices_is_removed_when_the_set_is_rolled_back() {
    let e = env();
    e.env("FAKE_SIM_MAX", "1");
    let r = e.aq(&["hold", "ios-sim", "ios-sim"]);
    assert_eq!(r.status(), "rejected", "{}", r.stdout);
    assert!(e.sims().is_empty(), "{:?}", e.sims());
    let left: Vec<_> = std::fs::read_dir(e.state().join("holds")).unwrap().flatten().map(|f| f.file_name()).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// 这台的关停名单；系统把这个目录留在删掉的设备后面，aq 只收自己写的名单。
fn list(e: &Env, udid: &str) -> std::path::PathBuf {
    e.path("simroot").join(format!("com.apple.CoreSimulator.SimDevice.{udid}/disabled.plist"))
}

#[test]
fn list_goes_with_the_device_and_nothing_else_does() {
    let e = env();
    let r = e.aq(&["hold", "ios-sim", "ios-sim", "ios-sim+stock"]);
    assert_eq!(r.status(), "held", "{}", r.stdout);
    let [a, b, stock] = [0, 1, 2].map(|i| list(&e, &dev(&r, i).0));
    let ours = std::fs::read(&a).unwrap();
    let log = a.with_file_name("launchd.log");
    std::fs::write(&log, "x").unwrap();
    std::fs::write(&b, "changed by somebody else").unwrap();
    std::fs::create_dir_all(stock.parent().unwrap()).unwrap();
    std::fs::write(&stock, "written by the system").unwrap();
    let other = list(&e, "00000000-0000-0000-0000-000000000000"); // 不是 aq 的设备
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::write(&other, &ours).unwrap();
    e.write_config(DEFAULT_CONFIG); // 借出后关掉开关，名单照样收
    assert_eq!(e.aq(&["release", &r.id()]).status(), "released");
    assert!(until(15, || !a.exists()), "aq 写的名单跟着设备走");
    assert!(until(15, || e.sims().is_empty()), "{:?}", e.sims());
    assert!(log.exists() && b.exists() && stock.exists() && other.exists(), "目录、被改过的、系统写的、别的设备的都不动");
}

#[test]
fn list_of_a_device_that_was_replaced_is_removed() {
    let e = env();
    std::fs::write(e.path("sim/ignore_slim"), "").unwrap();
    assert_eq!(e.aq(&["hold", "ios-sim"]).status(), "held");
    let left: Vec<_> =
        std::fs::read_dir(e.path("simroot")).unwrap().flatten().filter(|d| d.path().join("disabled.plist").exists()).collect();
    assert!(left.is_empty(), "{left:?}");
}
