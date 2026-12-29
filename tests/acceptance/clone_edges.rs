//! 配置 `clone_sims` 的边界：种子坏了、丢了、副本串数据、simctl 卡住或半途失败。每种都要借得到，而且不能借出有问题的副本。

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use crate::clone::*;
use crate::support::*;

fn copied(e: &Env, udid: &str) -> bool {
    e.path("sim/cloned").join(udid).exists()
}

fn inject(e: &Env, what: &str) {
    std::fs::write(e.path("sim").join(what), "").unwrap();
}

fn seed_data(e: &Env) -> PathBuf {
    e.state().join("sim-seeds/devices").join(&seeds(e)[0]).join("data")
}

/// 做种子的那台曾经的设备目录。
fn origin_dir(e: &Env) -> PathBuf {
    let r: serde_json::Value = serde_json::from_slice(&std::fs::read(&records(e)[0]).unwrap()).unwrap();
    e.path("Library/Developer/CoreSimulator/Devices").join(r["origin"].as_str().unwrap())
}

#[test]
fn a_set_of_two_shares_one_seed() {
    let e = env();
    let r = e.aq(&["hold", "ios-sim", "ios-sim"]);
    assert_eq!(r.status(), "held", "{}", r.stdout);
    for d in r.one()["devices"].as_array().unwrap() {
        assert!(copied(&e, d["id"].as_str().unwrap()));
    }
    assert_eq!((calls(&e, "create"), seeds(&e).len(), e.sims().len()), (1, 1, 2));
}

#[test]
fn a_lost_or_damaged_seed_is_made_again_at_once() {
    for lost in ["devices", "data", "record"] {
        let e = env();
        hold(&e, "ios-sim");
        match lost {
            "devices" => std::fs::remove_dir_all(e.state().join("sim-seeds/devices")).unwrap(),
            "data" => std::fs::remove_dir_all(seed_data(&e)).unwrap(),
            _ => std::fs::write(&records(&e)[0], "{\"old\":1").unwrap(),
        }
        let (_, u) = hold(&e, "ios-sim");
        assert!(copied(&e, &u), "{lost}: {}", e.aq_log());
        assert_eq!((calls(&e, "create"), seeds(&e).len()), (2, 1), "{lost}：重做一台，坏的不留");
    }
}

/// 找不到一处 UDID：系统换了写法，或数据没复制全。不能当成"没有要换的"。
#[test]
fn a_seed_that_names_nothing_is_not_used() {
    let e = env();
    inject(&e, "no_udid");
    let (_, u) = hold(&e, "ios-sim");
    assert!(!copied(&e, &u) && e.aq_log().contains("nothing in the seed names"), "{}", e.aq_log());
}

#[test]
fn releasing_while_the_seed_is_made_leaves_no_broken_seed() {
    let e = env();
    e.env("FAKE_SIM_CLONE_SECS", "3");
    let r = e.aq(&["hold", "ios-sim", "--wait", "0"]);
    assert!(until(20, || calls(&e, "clone") == 1));
    e.aq(&["release", &r.id()]);
    assert!(until(20, || e.aq_log().contains("not copied from a seed")), "{}", e.aq_log());
    e.env("FAKE_SIM_CLONE_SECS", "0");
    assert!(swept(&e, || e.sims().is_empty() && seeds(&e).is_empty()), "{:?} {:?}", e.sims(), seeds(&e));
    let (_, u) = hold(&e, "ios-sim");
    assert!(copied(&e, &u), "下一次重做并用上：{}", e.aq_log());
}

#[test]
fn a_seed_whose_copies_share_data_is_set_aside_and_cleaned_up() {
    let e = env();
    let (first, _) = hold(&e, "ios-sim");
    let leak = origin_dir(&e);
    assert!(!leak.exists());
    std::fs::create_dir_all(leak.join("data")).unwrap();
    let (_, u) = hold(&e, "ios-sim");
    assert!(!copied(&e, &u) && e.aq_log().contains("its copies share data"), "{}", e.aq_log());
    assert!(leak.exists(), "借出去的副本可能还在用");
    e.aq(&["release", &first]);
    age(&e, 1);
    assert!(swept(&e, || !leak.exists() && seeds(&e).is_empty()));
}

/// 没人再借时，由定期清理发现；真设备（有 device.plist）的目录不碰。
#[test]
fn the_sweep_notices_shared_data_but_never_touches_a_real_device() {
    let e = env();
    hold(&e, "ios-sim");
    let dir = origin_dir(&e);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("device.plist"), "").unwrap();
    assert!(!swept_for(&e, 3, "set aside"));
    std::fs::remove_file(dir.join("device.plist")).unwrap();
    assert!(swept_for(&e, 20, "set aside for a day: its copies share data"), "{}", e.aq_log());
}

fn swept_for(e: &Env, secs: u64, note: &str) -> bool {
    until(secs, || {
        e.aq(&["status"]);
        std::thread::sleep(std::time::Duration::from_millis(200));
        e.aq_log().contains(note)
    })
}

#[test]
fn half_done_or_stuck_copies_leave_nothing() {
    for (what, why) in [("fail_clone_half", "no space left"), ("stuck", "did not return within 2s"), ("bad_wal", "sqlite3")] {
        let e = env();
        if what == "stuck" {
            e.env("FAKE_SIM_CLONE_SECS", "60").env("AQ_T_SIMCTL_S", "2");
        } else {
            inject(&e, what);
        }
        let (_, u) = hold(&e, "ios-sim");
        assert!(!copied(&e, &u), "{what}");
        let log = e.aq_log();
        assert!(log.contains("not copied from a seed") && log.contains(why), "{what}: {log}");
        assert!(swept(&e, || seeds(&e).is_empty() && e.sims().len() == 1), "{what}: {:?} {:?}", seeds(&e), e.sims());
    }
}

/// 种子是好的，坏在复制给借用方那一步：建了一半的副本名字和借出的一样，也要清掉。
#[test]
fn a_half_made_copy_next_to_the_lent_one_is_removed() {
    let e = env();
    hold(&e, "ios-sim");
    inject(&e, "fail_clone_half");
    let (_, u) = hold(&e, "ios-sim");
    assert!(swept(&e, || e.sims().len() == 2), "{:?}", e.sims());
    assert!(e.path("sim/devices").join(&u).exists() && !copied(&e, &u), "留下的是借出的那台");
}

#[test]
fn unwritable_places_lend_a_new_one() {
    let e = env();
    hold(&e, "ios-sim");
    std::fs::set_permissions(seed_data(&e).join("plain.db"), std::fs::Permissions::from_mode(0o444)).unwrap();
    let (_, u) = hold(&e, "ios-sim");
    assert!(!copied(&e, &u) && e.aq_log().contains("cannot update"), "{}", e.aq_log());
    assert_eq!(e.sims().len(), 2);

    let e = env();
    e.aq(&["status"]);
    let root = e.state().join("sim-seeds");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o500)).unwrap();
    let (_, u) = hold(&e, "ios-sim");
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!copied(&e, &u), "{}", e.aq_log());
}
