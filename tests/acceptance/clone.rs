//! 配置 `clone_sims`：第一次借某个机型和系统版本时留一台种子，之后从它复制；副本不再指向种子；任何一步没做成都照常新建。

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::support::*;

pub fn env() -> Env {
    Env::with_config(&format!("clone_sims = true\n{DEFAULT_CONFIG}"))
}

pub fn calls(e: &Env, what: &str) -> usize {
    std::fs::read_to_string(e.path("sim/calls.log")).unwrap_or_default().lines().filter(|l| l.contains(what)).count()
}

pub fn hold(e: &Env, dev: &str) -> (String, String) {
    let r = e.aq(&["hold", dev]);
    assert_eq!(r.status(), "held", "{}", r.stdout);
    (r.id(), r.one()["devices"][0]["id"].as_str().unwrap().to_string())
}

pub fn data(e: &Env, udid: &str) -> PathBuf {
    e.path("Library/Developer/CoreSimulator/Devices").join(udid).join("data")
}

pub fn names(dir: PathBuf) -> Vec<String> {
    std::fs::read_dir(dir).map(|d| d.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

pub fn seeds(e: &Env) -> Vec<String> {
    names(e.state().join("sim-seeds/devices"))
}

pub fn records(e: &Env) -> Vec<PathBuf> {
    let root = e.state().join("sim-seeds");
    names(root.clone()).into_iter().filter(|n| n.ends_with(".json")).map(|n| root.join(n)).collect()
}

/// 把种子说明的修改时间往回拨。
pub fn age(e: &Env, days: u64) {
    for p in records(e) {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 3600 + 60)).unwrap();
    }
}

/// 让清理跑一轮（每秒最多一次），等到条件成立。
pub fn swept(e: &Env, mut done: impl FnMut() -> bool) -> bool {
    until(20, || {
        e.aq(&["status"]);
        std::thread::sleep(Duration::from_millis(200));
        done()
    })
}

#[test]
fn off_by_default() {
    let e = Env::new();
    hold(&e, "ios-sim");
    assert_eq!(calls(&e, "clone"), 0);
    assert!(!e.state().join("sim-seeds").exists());
}

#[test]
fn first_hold_makes_a_seed_and_the_next_ones_only_copy() {
    let e = env();
    let (_, a) = hold(&e, "ios-sim");
    assert_eq!(
        (calls(&e, "create"), calls(&e, "clone"), seeds(&e).len(), e.sims().len()),
        (1, 3, 1, 1),
        "做种子、试用、借出各复制一次；做种子和试用的已删"
    );
    assert!(e.aq_log().contains("made a seed simulator for iPhone 17 Pro on iOS 27.2"), "{}", e.aq_log());
    let (_, b) = hold(&e, "ios-sim");
    assert_eq!((calls(&e, "create"), calls(&e, "clone"), seeds(&e).len(), e.sims().len()), (1, 4, 1, 2));
    assert_ne!(a, b);
    hold(&e, "ios-sim@26.2:iPhone 16 Pro");
    assert_eq!((calls(&e, "create"), seeds(&e).len()), (2, 2), "别的机型和版本各有自己的种子");
}

#[test]
fn copies_name_themselves_and_are_deleted_on_release() {
    let e = env();
    std::fs::write(e.path("sim/with_wal"), "").unwrap();
    for _ in 0..2 {
        let (id, u) = hold(&e, "ios-sim");
        let d = data(&e, &u);
        assert_eq!(std::fs::read_to_string(d.join("plain.db")).unwrap(), format!("path=/Devices/{u}/data/x\n"));
        let wide: Vec<u8> = format!("/Devices/{u}/").encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(std::fs::read(d.join("wide.db")).unwrap(), wide);
        assert!(std::fs::read_link(d.join("link")).unwrap().to_string_lossy().contains(&u));
        assert!(!d.join("var/db/lsd/com.apple.LaunchServices-1.csstore").exists(), "带校验和，改不了，让系统重建");
        let o = std::process::Command::new("/usr/bin/sqlite3").arg(d.join("v.db")).arg("SELECT p FROM t").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), format!("/Devices/{u}/\n"), "还在 WAL 里的数据没丢，也换了");
        assert_eq!(e.aq(&["release", &id]).status(), "released");
        assert!(until(15, || e.sims().is_empty()));
    }
    assert_eq!((calls(&e, "create"), seeds(&e).len()), (1, 1), "归还只删副本");
}

#[test]
fn slim_and_stock_copies_share_one_seed() {
    let e = Env::with_config(&format!("clone_sims = true\nslim_sims = true\n{DEFAULT_CONFIG}"));
    for (dev, off) in [("ios-sim", 105), ("ios-sim+stock", 0)] {
        let r = e.aq(&["hold", dev]);
        let d = &r.one()["devices"][0];
        assert_eq!(d["slim"].as_bool().unwrap_or(false), off > 0, "{}", r.stdout);
        let got = std::fs::read_to_string(e.path("sim/off").join(d["id"].as_str().unwrap())).unwrap_or_default().lines().count();
        assert_eq!(got, off, "每个副本自己写名单");
    }
    assert_eq!((calls(&e, "create"), seeds(&e).len()), (1, 1));
}

#[test]
fn any_failure_lends_a_new_one_and_two_in_a_row_stop_the_tries_for_a_day() {
    for (inject, why) in [("fail_clone", "clone failed"), ("fail_copy_boot", "copy boot failed")] {
        let e = env();
        std::fs::write(e.path("sim").join(inject), "").unwrap();
        for n in 1..=2 {
            let (_, u) = hold(&e, "ios-sim");
            assert_eq!(e.sims().len(), n, "{inject}：半成品已删");
            assert!(!e.path("sim/cloned").join(&u).exists(), "{inject}：借出的是新建的");
        }
        let log = e.aq_log();
        assert!(log.contains("not copied from a seed") && log.contains(why), "{inject}: {log}");
        assert!(!log.contains("set aside"), "{inject}：一次失败不停用：{log}");
        let clones = calls(&e, "clone");
        std::fs::remove_file(e.path("sim").join(inject)).unwrap();
        hold(&e, "ios-sim");
        assert_eq!(calls(&e, "clone"), clones, "{inject}：一天内直接新建");
        assert!(e.aq_log().contains("set aside for a day"), "{}", e.aq_log());
        age(&e, 1);
        assert!(swept(&e, || records(&e).is_empty() && seeds(&e).is_empty()), "{inject}：{:?}", seeds(&e));
        hold(&e, "ios-sim");
        assert_eq!(seeds(&e).len(), 1, "{inject}：一天后重做");
    }
}

/// 创建途中取消，设备会被清理进程删掉、那一步随之失败：不是种子的错。
#[test]
fn releasing_half_way_does_not_retire_the_seed() {
    let e = env();
    hold(&e, "ios-sim");
    let old = seeds(&e);
    let before = calls(&e, "clone");
    e.env("FAKE_SIM_CLONE_SECS", "3");
    let r = e.aq(&["hold", "ios-sim", "--wait", "0"]);
    assert!(until(20, || calls(&e, "clone") > before));
    e.aq(&["release", &r.id()]);
    assert!(until(20, || e.aq_log().contains("not copied from a seed") || e.sims().len() == 1));
    e.env("FAKE_SIM_CLONE_SECS", "0");
    assert!(swept(&e, || e.sims().len() == 1), "{:?}", e.sims());
    let (_, u) = hold(&e, "ios-sim");
    assert!(e.path("sim/cloned").join(&u).exists() && seeds(&e) == old, "{}", e.aq_log());
}

#[test]
fn a_list_that_does_not_take_only_affects_slim_ones() {
    let e = Env::with_config(&format!("clone_sims = true\nslim_sims = true\n{DEFAULT_CONFIG}"));
    std::fs::write(e.path("sim/partial_slim"), "").unwrap();
    for _ in 0..3 {
        let (_, u) = hold(&e, "ios-sim");
        assert!(e.path("sim/cloned").join(&u).exists(), "换的那台完整的仍从种子复制：{}", e.aq_log());
    }
    assert!(!e.aq_log().contains("set aside"), "{}", e.aq_log());
}

#[test]
fn unused_seeds_and_seeds_of_an_old_build_are_removed() {
    let e = env();
    hold(&e, "ios-sim");
    let old = seeds(&e);
    age(&e, 13);
    e.aq(&["status"]);
    std::thread::sleep(Duration::from_secs(2));
    e.aq(&["status"]);
    assert_eq!(seeds(&e), old, "没到 14 天");
    e.env("FAKE_SIM_BUILD", "24B9999");
    hold(&e, "ios-sim");
    assert!(seeds(&e).len() == 1 && seeds(&e) != old, "系统换了构建就重做，旧的删掉");
    age(&e, 14);
    assert!(swept(&e, || seeds(&e).is_empty()));
    assert!(e.aq_log().contains("unused for 14 days"), "{}", e.aq_log());
}

#[test]
fn seeds_go_when_the_disk_is_low_or_the_switch_is_off() {
    let e = env();
    hold(&e, "ios-sim");
    e.set_sys(30_000, 40_000);
    assert!(swept(&e, || seeds(&e).is_empty() && records(&e).is_empty()), "低于 disk_floor");
    e.set_sys(30_000, 500_000);
    hold(&e, "ios-sim");
    assert_eq!(seeds(&e).len(), 1);
    e.write_config(DEFAULT_CONFIG);
    assert!(swept(&e, || seeds(&e).is_empty()), "开关关了");
    assert_eq!(e.sims().len(), 2, "借出去的副本不受影响");
}

/// 复制到一半杀掉 aq 的 runner：之后不留半成品，下一次借用照常。
#[test]
fn killed_half_way_leaves_nothing_behind() {
    for nth in [1, 2] {
        let e = env();
        if nth == 2 {
            let (id, _) = hold(&e, "ios-sim"); // 已有种子，这次杀在复制给借用方的时候
            e.aq(&["release", &id]);
            assert!(until(15, || e.sims().is_empty()));
        }
        let before = calls(&e, "clone");
        e.env("FAKE_SIM_CLONE_SECS", "3");
        let r = e.aq(&["hold", "ios-sim", "--wait", "0"]);
        assert!(until(20, || calls(&e, "clone") > before));
        let o = std::process::Command::new("/usr/bin/pgrep").args(["-f", &format!("__runner {}", r.id())]).output().unwrap();
        let pids = String::from_utf8_lossy(&o.stdout).into_owned();
        assert!(!pids.trim().is_empty(), "没找到 runner");
        for p in pids.split_whitespace() {
            std::process::Command::new("/bin/kill").args(["-9", p]).status().unwrap();
        }
        e.aq(&["status"]); // 马上有人接手，这时被丢下的 simctl 还在复制
        e.env("FAKE_SIM_CLONE_SECS", "0");
        let done = e.wait_status(&r.id(), 20, &["held"]);
        assert_eq!(done.status(), "held", "接手的 runner 做完：{}", done.stdout);
        assert_eq!(e.aq(&["release", &r.id()]).status(), "released");
        assert!(swept(&e, || e.sims().is_empty() && seeds(&e).len() <= 1), "第 {nth} 种：{:?} {:?}", e.sims(), seeds(&e));
        let known: String = records(&e).iter().map(|p| std::fs::read_to_string(p).unwrap()).collect();
        assert!(seeds(&e).iter().all(|s| known.contains(s)), "第 {nth} 种：没有说明指着的种子要清掉");
    }
}
