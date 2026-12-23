//! 同一台机器上的多个账本（不同 XDG_STATE_HOME）共用模拟器、浏览器会话：设备名带账本标识，各自只清理自己的。
//! 两个 Env 共用一个假 simctl 目录，模拟同一台机器的 CoreSimulator。

use crate::support::*;

/// 和 a 共用假 simctl、假 agent-browser 目录的第二个账本。
fn second_ledger(a: &Env) -> Env {
    let b = Env::new();
    b.env("FAKE_SIM_DIR", &a.path("sim").to_string_lossy());
    b.env("FAKE_BROWSER_DIR", &a.path("browser").to_string_lossy());
    b
}

/// 触发一次对账（AQ_T_SIMGC_S=1：距上次超过 1 秒才会再跑）。
fn reconcile(e: &Env) {
    std::thread::sleep(std::time::Duration::from_millis(1100));
    e.aq(&["status"]);
}

#[test]
fn av_devices_two_ledgers_never_delete_each_others_devices() {
    let a = Env::new();
    let b = second_ledger(&a);
    assert_ne!(a.ledger(), b.ledger());
    let ha = a.aq(&["hold", "ios-sim", "browser"]);
    let hb = b.aq(&["hold", "ios-sim", "browser"]);
    assert_eq!((ha.status(), hb.status()), ("held", "held"), "{} {}", ha.stdout, hb.stdout);
    // A 的半成品：建好了但没记进账本（创建后崩溃）
    std::fs::write(a.path("sim/devices/HALF-MADE-A"), a.dev_name("hd_crashed", 1)).unwrap();
    for _ in 0..2 {
        reconcile(&a);
        reconcile(&b);
    }
    let sims = a.sims();
    for n in [a.dev_name(&ha.id(), 1), b.dev_name(&hb.id(), 1)] {
        assert!(sims.contains(&n), "两边借出的模拟器都还在：{n} 不在 {sims:?}");
    }
    assert!(!sims.contains(&a.dev_name("hd_crashed", 1)), "A 自己的半成品被 A 删掉：{sims:?}");
    assert_eq!(a.browsers().len(), 2, "两边借出的浏览器会话都还在：{:?}", a.browsers());
    a.aq(&["release", &ha.id()]);
    assert!(until(10, || {
        a.aq(&["status"]);
        a.sims() == vec![b.dev_name(&hb.id(), 1)]
    }));
    b.aq(&["release", &hb.id()]);
    assert!(until(10, || {
        b.aq(&["status"]);
        a.sims().is_empty() && a.browsers().is_empty()
    }));
}

#[test]
fn av_devices_legacy_names_reclaimed_only_by_default_ledger() {
    let other = Env::new();
    let default = second_ledger(&other);
    // 默认账本：状态目录在 $HOME/.local/state/aq
    default.env("XDG_STATE_HOME", &default.path(".local/state").to_string_lossy());
    std::fs::create_dir_all(other.path("sim/devices")).unwrap();
    std::fs::write(other.path("sim/devices/LEGACY-1"), "aq-hd_old-1").unwrap();
    reconcile(&other);
    reconcile(&other);
    assert_eq!(other.sims(), vec!["aq-hd_old-1".to_string()], "非默认账本不动旧格式名字");
    reconcile(&default);
    assert!(until(10, || other.sims().is_empty()), "默认账本删掉旧格式的残留：{:?}", other.sims());
}

#[test]
fn av_devices_default_ledger_deletes_other_ledgers_idle_simulators_only() {
    let other = Env::new();
    let default = second_ledger(&other);
    default.env("XDG_STATE_HOME", &default.path(".local/state").to_string_lossy());
    default.env("AQ_T_IDLE_RECLAIM_S", "2");
    let h = other.aq(&["hold", "ios-sim", "ios-sim"]);
    assert_eq!(h.status(), "held", "{}", h.stdout);
    let ids: Vec<String> = h.one()["devices"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap().to_string()).collect();
    std::fs::write(other.path("sim/devices/MY-OWN"), "my-sim").unwrap();
    let idle = other.dev_name(&h.id(), 1);
    reconcile(&default);
    assert!(other.sims().contains(&idle), "第一次看到只记闲置起点，不删：{:?}", other.sims());
    // 第二台：先闲置被记下起点，随后有人用，闲置起点作废
    let mut user = other.using_device(&ids[1]);
    assert!(
        until(10, || {
            reconcile(&default);
            !other.sims().contains(&idle)
        }),
        "连续闲置到阈值后删掉：{:?}",
        other.sims()
    );
    let sims = other.sims();
    assert!(sims.contains(&other.dev_name(&h.id(), 2)), "有进程在用的不删：{sims:?}");
    assert!(sims.contains(&"my-sim".to_string()), "不是 aq 起名的不动：{sims:?}");
    let log = std::fs::read_to_string(default.path(".local/state/aq/aq.log")).unwrap_or_default();
    assert!(log.contains("another aq's simulator"), "删除写进默认账本的日志：{log}");
    let _ = user.kill();
    let _ = user.wait();
}

#[test]
fn av_devices_non_default_ledgers_never_delete_other_ledgers_simulators() {
    let a = Env::new();
    let b = second_ledger(&a);
    b.env("AQ_T_IDLE_RECLAIM_S", "1");
    let h = a.aq(&["hold", "ios-sim"]);
    assert_eq!(h.status(), "held", "{}", h.stdout);
    for _ in 0..3 {
        reconcile(&b);
    }
    assert_eq!(a.sims(), vec![a.dev_name(&h.id(), 1)], "只有默认账本清理别的账本的闲置模拟器");
}

#[test]
fn held_device_deleted_outside_aq_is_reported_missing() {
    let e = Env::new();
    let h = e.aq(&["hold", "ios-sim"]);
    assert_eq!(h.status(), "held", "{}", h.stdout);
    let udid = h.one()["devices"][0]["id"].as_str().unwrap().to_string();
    assert!(e.aq(&["status", &h.id()]).one().get("missing").is_none(), "设备在时没有 missing");
    std::fs::remove_file(e.path("sim/devices").join(&udid)).unwrap();
    let s = e.aq(&["status", &h.id()]);
    assert_eq!(s.status(), "held", "状态不变，由调用方决定归还重借");
    assert_eq!(s.one()["missing"], serde_json::json!([udid]), "{}", s.stdout);
    assert!(e.aq_log().contains("held devices are gone"));
}

/// 默认账本，加一个和它同一个 HOME（同一台机器同一个用户）、共用假 simctl、假 Android、假 agent-browser 的临时账本。
fn default_and_temp() -> (Env, Env) {
    let default = Env::new();
    default.env("XDG_STATE_HOME", &default.path(".local/state").to_string_lossy());
    let temp = Env::new();
    let home = default.dir.path().to_string_lossy().into_owned();
    temp.env("HOME", &home);
    for (k, d) in [("FAKE_SIM_DIR", "sim"), ("FAKE_BROWSER_DIR", "browser"), ("FAKE_EMU_DIR", "emu")] {
        temp.env(k, &default.path(d).to_string_lossy());
    }
    (default, temp)
}

/// 正在跑的假 Android 实例（端口）。
fn running_emus(e: &Env) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(e.path("emu/running")) else { return vec![] };
    rd.flatten().map(|x| x.file_name().to_string_lossy().into_owned()).collect()
}

#[test]
fn av_devices_default_ledger_reclaims_other_ledgers_devices_when_holder_exits() {
    let (default, temp) = default_and_temp();
    let out = temp.path("out");
    let mut agent = temp.as_process(
        "fakeagent",
        &[("CLAUDECODE", "1"), ("AQ_T_AGENT_ARGV0", "fakeagent")],
        &format!("{AQ} hold ios-sim android-emu browser --for 1h > {}; sleep 300", out.display()),
    );
    assert!(until(20, || std::fs::read_to_string(&out).is_ok_and(|s| s.contains("\"held\""))), "临时账本借到三台");
    std::fs::write(default.path("sim/devices/MY-OWN"), "my-sim").unwrap();
    reconcile(&default);
    assert_eq!(default.sims().len(), 2, "借用者还在、借期没到：不动 {:?}", default.sims());
    assert_eq!((running_emus(&default).len(), default.browsers().len()), (1, 1));
    agent.kill().unwrap();
    let _ = agent.wait();
    assert!(
        until(10, || {
            reconcile(&default);
            default.sims() == vec!["my-sim".to_string()] && running_emus(&default).is_empty() && default.browsers().is_empty()
        }),
        "借用者退出后三类都收回：{:?} {:?} {:?}",
        default.sims(),
        running_emus(&default),
        default.browsers()
    );
    assert!(temp.aq_avds().is_empty(), "建它的账本目录里的 AVD 一并删掉：{:?}", temp.aq_avds());
    let log = std::fs::read_to_string(default.path(".local/state/aq/aq.log")).unwrap_or_default();
    for noun in ["simulator", "Android emulator", "browser session"] {
        assert!(log.contains(&format!("another aq's {noun}")) && log.contains("its holder exited"), "{noun}：{log}");
    }
}

#[test]
fn av_devices_default_ledger_reclaims_other_ledgers_devices_after_hold_time() {
    let (default, temp) = default_and_temp();
    let h = temp.aq(&["hold", "android-emu", "browser", "--for", "3s"]);
    assert_eq!(h.status(), "held", "{}", h.stdout);
    reconcile(&default);
    assert_eq!((running_emus(&default).len(), default.browsers().len()), (1, 1), "借用者未识别：借期没到不动");
    assert!(
        until(10, || {
            reconcile(&default);
            running_emus(&default).is_empty() && default.browsers().is_empty()
        }),
        "借期到了收回"
    );
    let log = std::fs::read_to_string(default.path(".local/state/aq/aq.log")).unwrap_or_default();
    assert!(log.contains("its hold time is up"), "{log}");
    assert!(!default.path(".local/state/aq/owners").read_dir().is_ok_and(|mut d| d.next().is_some()), "收回后主人信息清掉");
}

#[test]
fn av_devices_non_default_ledgers_never_reclaim_by_owner() {
    let (default, temp) = default_and_temp();
    let other = Env::new();
    other.env("HOME", &default.dir.path().to_string_lossy());
    for (k, d) in [("FAKE_SIM_DIR", "sim"), ("FAKE_BROWSER_DIR", "browser"), ("FAKE_EMU_DIR", "emu")] {
        other.env(k, &default.path(d).to_string_lossy());
    }
    let h = temp.aq(&["hold", "browser", "--for", "1s"]);
    assert_eq!(h.status(), "held", "{}", h.stdout);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    for _ in 0..2 {
        reconcile(&other);
    }
    assert_eq!(default.browsers().len(), 1, "只有默认账本按主人信息收回");
}
