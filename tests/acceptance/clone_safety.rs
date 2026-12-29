//! 从种子复制的模拟器出了问题，借用方不会蒙在鼓里：能选新建的、看得出是副本、串了数据会在结果里说、新种子先自检再借出。

use std::path::PathBuf;

use crate::clone::*;
use crate::support::*;

fn flag(r: &Res, key: &str) -> bool {
    r.one()["devices"][0][key].as_bool().unwrap_or(false)
}

fn message(r: &Res) -> &str {
    r.one()["message"].as_str().unwrap_or_default()
}

/// 有副本照着没换掉的 UDID 在写：做种子那台的旧目录又出现了。
fn leak(e: &Env) -> PathBuf {
    let r: serde_json::Value = serde_json::from_slice(&std::fs::read(&records(e)[0]).unwrap()).unwrap();
    let dir = e.path("Library/Developer/CoreSimulator/Devices").join(r["origin"].as_str().unwrap()).join("data");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn copies_are_marked_and_fresh_ones_are_created() {
    let e = env();
    let r = e.aq(&["hold", "ios-sim"]);
    assert!(flag(&r, "cloned") && message(&r).is_empty(), "{}", r.stdout);
    assert!(flag(&e.aq(&["status", &r.id()]), "cloned"));
    let human = String::from_utf8_lossy(&e.command(&["status", "--human"]).output().unwrap().stdout).into_owned();
    assert!(human.contains("(cloned)"), "{human}");
    let mark = e.state().join(format!("holds/{}.cloned", r.id()));
    assert!(mark.exists());
    let (made, clones) = (calls(&e, "create"), calls(&e, "clone"));
    for dev in ["ios-sim+fresh", "ios-sim+stock+fresh@26.2:iPhone 16 Pro"] {
        let f = e.aq(&["hold", dev]);
        assert_eq!(f.status(), "held", "{dev}: {}", f.stdout);
        assert!(!flag(&f, "cloned"), "{dev}: {}", f.stdout);
    }
    assert_eq!((calls(&e, "create"), calls(&e, "clone")), (made + 2, clones), "新建两台，不碰种子");
    e.aq(&["release", &r.id()]);
    assert!(!mark.exists(), "归还后不留记录");
    assert_eq!(e.aq(&["hold", "android-emu+fresh"]).code, 3);
}

#[test]
fn fresh_is_accepted_when_nothing_is_cloned() {
    let e = Env::new();
    let r = e.aq(&["hold", "ios-sim+fresh"]);
    assert!(r.status() == "held" && !flag(&r, "cloned"), "{}", r.stdout);
}

#[test]
fn a_fresh_slim_one_is_still_slim() {
    let e = Env::with_config(&format!("clone_sims = true\nslim_sims = true\n{DEFAULT_CONFIG}"));
    let r = e.aq(&["hold", "ios-sim+fresh"]);
    assert!(flag(&r, "slim") && !flag(&r, "cloned"), "{}", r.stdout);
}

/// agent 借到后不一定再查借用的状态：用这台设备跑的命令、归还时，都要看得到。
#[test]
fn shared_data_is_told_where_the_borrower_looks() {
    let e = env();
    let r = e.aq(&["hold", "ios-sim"]);
    let udid = r.one()["devices"][0]["id"].as_str().unwrap().to_string();
    let using = format!("id={udid}");
    let clean = e.aq(&["run", "--", "echo", &using]);
    assert!(clean.status() == "ok" && message(&clean).is_empty(), "没串时不说：{}", clean.stdout);
    leak(&e);
    let failed = e.aq(&["run", "--", "sh", "-c", "exit 1", &using]);
    for (what, got) in [("ok", e.aq(&["run", "--", "echo", &using])), ("failed", failed)] {
        assert_eq!(got.status(), what);
        assert!(got.one()["data_shared"] == true && message(&got).contains("ios-sim+fresh"), "{}", got.stdout);
    }
    let other = e.aq(&["run", "--", "echo", "unrelated"]);
    assert!(message(&other).is_empty(), "不用这台设备的命令不受影响：{}", other.stdout);
    let s = e.aq(&["status", &r.id()]);
    assert!(flag(&s, "data_shared") && message(&s).contains("may be wrong"), "{}", s.stdout);
    let back = e.aq(&["release", &r.id()]);
    assert_eq!(back.status(), "released");
    assert!(back.one()["data_shared"] == true && message(&back).contains("ios-sim+fresh"), "{}", back.stdout);
}

#[test]
fn shared_data_is_said_first_on_a_slim_one() {
    let e = Env::with_config(&format!("clone_sims = true\nslim_sims = true\n{DEFAULT_CONFIG}"));
    let r = e.aq(&["hold", "ios-sim"]);
    leak(&e);
    let s = e.aq(&["status", &r.id()]);
    assert!(message(&s).starts_with("This simulator is a copy") && message(&s).contains("Slim simulator:"), "{}", s.stdout);
}

/// aq 认不出的写法：换不掉，自检时试的那台会写到旧目录，这台种子就不能借给人。
#[test]
fn a_new_seed_is_tried_before_anyone_gets_a_copy() {
    let e = env();
    std::fs::write(e.path("sim/odd_udid"), "").unwrap();
    for n in 1..=2 {
        let r = e.aq(&["hold", "ios-sim"]);
        assert!(r.status() == "held" && !flag(&r, "cloned"), "{}", r.stdout);
        assert_eq!(e.sims().len(), n, "试的那台已删");
    }
    let log = e.aq_log();
    assert!(log.contains("its copies share data") && log.contains("set aside for a day"), "一次就停用，不再重做：{log}");
    assert_eq!(calls(&e, "clone"), 2, "做种子一次、试一次");
    assert_eq!(names(e.path("Library/Developer/CoreSimulator/Devices")).len(), 2, "旧目录已清掉，只剩借出的两台");
}

#[test]
fn a_seed_that_cannot_be_tried_is_not_used() {
    let e = env();
    std::fs::write(e.path("sim/fail_launch"), "").unwrap();
    let r = e.aq(&["hold", "ios-sim"]);
    assert!(r.status() == "held" && !flag(&r, "cloned"), "{}", r.stdout);
    assert!(e.aq_log().contains("could not open an app"), "{}", e.aq_log());
    assert_eq!(e.sims().len(), 1);
    std::fs::remove_file(e.path("sim/fail_launch")).unwrap();
    assert!(flag(&e.aq(&["hold", "ios-sim"]), "cloned"), "下一次重做并用上：{}", e.aq_log());
}

#[test]
fn a_copy_that_cannot_be_recorded_is_not_lent() {
    use std::os::unix::fs::PermissionsExt;
    let e = env();
    hold(&e, "ios-sim");
    let holds = e.state().join("holds");
    std::fs::set_permissions(&holds, std::fs::Permissions::from_mode(0o500)).unwrap();
    let r = e.aq(&["hold", "ios-sim"]);
    std::fs::set_permissions(&holds, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(r.status() == "held" && !flag(&r, "cloned"), "{}", r.stdout);
    assert!(!e.path("sim/cloned").join(r.one()["devices"][0]["id"].as_str().unwrap()).exists(), "借出的是新建的");
    assert!(e.aq_log().contains("copy not lent"), "{}", e.aq_log());
}

/// 刚归还就再借，常碰上清理正占着锁：等一下，不退回新建。
#[test]
fn a_busy_lock_is_waited_for() {
    let e = env();
    hold(&e, "ios-sim");
    let f = std::fs::File::options().write(true).open(e.state().join("sim-seeds/lock")).unwrap();
    f.lock().unwrap();
    let r = e.aq(&["hold", "ios-sim", "--wait", "0"]);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    drop(f);
    let done = e.wait_status(&r.id(), 20, &["held"]);
    assert!(flag(&done, "cloned"), "{}", e.aq_log());
}

/// 副本还借着时，清理不删它正在写的旧目录；归还后再删，提示照样在。
#[test]
fn a_folder_still_written_by_a_borrowed_copy_is_kept() {
    let e = env();
    let r = e.aq(&["hold", "ios-sim"]);
    let using = format!("id={}", r.one()["devices"][0]["id"].as_str().unwrap());
    let dir = leak(&e);
    e.write_config(DEFAULT_CONFIG); // 关掉开关：种子都该删
    assert!(e.command(&["__simgc"]).status().unwrap().success());
    assert!(dir.exists() && flag(&e.aq(&["status", &r.id()]), "data_shared"), "{}", e.aq_log());
    assert_eq!(e.aq(&["release", &r.id()]).one()["data_shared"], true);
    assert!(swept(&e, || !dir.exists()), "{}", e.aq_log());
    let late = e.aq(&["run", "--", "echo", &using]);
    assert_eq!(late.one()["data_shared"], true, "归还、清理之后再看结果也要说：{}", late.stdout);
    let again = e.aq(&["release", &r.id()]);
    assert_eq!(again.one()["data_shared"], true, "自动收回后再归还同理：{}", again.stdout);
    assert_eq!(e.aq(&["status", &r.id()]).one()["data_shared"], true);
}

/// 第一个 App 已经写进旧目录，后面的打不开：结论是会串，不当成一次偶发失败。
#[test]
fn sharing_seen_before_an_app_fails_still_counts() {
    let e = env();
    std::fs::write(e.path("sim/odd_udid"), "").unwrap();
    std::fs::write(e.path("sim/fail_launch"), "").unwrap();
    let r = e.aq(&["hold", "ios-sim"]);
    assert!(r.status() == "held" && !flag(&r, "cloned"), "{}", r.stdout);
    assert!(e.aq_log().contains("its copies share data"), "{}", e.aq_log());
    assert_eq!(names(e.path("Library/Developer/CoreSimulator/Devices")).len(), 1, "旧目录已清掉");
}
