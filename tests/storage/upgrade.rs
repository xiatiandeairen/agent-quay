//! 各发布版本的账本升级（规则 store/durable-upgradable）。夹具 tests/storage/fixtures/vN/ 写下后冻结。

use aq_store::{Conn, Store};

fn open_fixture(dir: &std::path::Path, version: &str, user_version: i64) -> std::path::PathBuf {
    let p = dir.join("aq.db");
    let c = Conn::open(&p).unwrap();
    c.execute_batch(&std::fs::read_to_string(format!("{}/tests/storage/fixtures/{version}/aq.sql", env!("CARGO_MANIFEST_DIR"))).unwrap())
        .unwrap();
    c.pragma_update(None, "user_version", user_version).unwrap();
    p
}

/// 一个发布过的结构版本的账本升级到当前版本：排队、运行中的执行和借用照常接着走。
fn released_ledger_upgrades(version: &str, user_version: i64) {
    let t = &version[1..];
    let id = |s: &str| s.replace("_vN_", &format!("_v{t}_"));
    let d = tempfile::tempdir().unwrap();
    let p = open_fixture(d.path(), version, user_version);
    let s = Store::open(&p).unwrap();
    let c = s.conn();
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, aq_store::SCHEMA_VERSION, "{version}");
    let n: i64 = c.query_row("SELECT count(*) FROM executions", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 5, "{version}：旧执行一条不少");
    let mut active: Vec<String> = aq_store::active_execs(c).unwrap().into_iter().map(|e| e.id).collect();
    active.sort();
    assert_eq!(active, [id("ex_vN_queued"), id("ex_vN_running")], "{version}：排队和运行中的执行读得出来");
    let holds = aq_store::active_holds(c).unwrap();
    let held = holds.iter().find(|h| h.id == id("hd_vN_held")).expect("held 的借用读得出来");
    assert_eq!(held.request.devices.len(), 2);
    let waiting = holds.iter().find(|h| h.id == id("hd_vN_waiting")).expect("waiting 的借用读得出来");
    assert_eq!(waiting.request.exclude, ["emulator-5554"]);
    assert_eq!(aq_store::accounts(c).unwrap().len(), 1, "{version}：借出的账号还在");
    assert_eq!(aq_store::devices(c).unwrap().len(), 2, "{version}：借出的设备还在");
    let peak: i64 = c.query_row(&format!("SELECT peak_mem_mb FROM executions WHERE id='{}'", id("ex_vN_ok")), [], |r| r.get(0)).unwrap();
    assert_eq!(peak, 8800, "{version}：实测保留");
    let nulls: i64 = c.query_row("SELECT count(*) FROM executions WHERE family IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(nulls, 0, "{version}：旧执行都补上了同类归类");
    let odd: String = c.query_row(&format!("SELECT family FROM executions WHERE id='{}'", id("ex_vN_odd")), [], |r| r.get(0)).unwrap();
    assert_eq!(odd, "?");
    let fam: String = c.query_row(&format!("SELECT family FROM executions WHERE id='{}'", id("ex_vN_ok")), [], |r| r.get(0)).unwrap();
    assert_eq!(fam, "xcodebuild build");
}

// 0.2.0～0.3.0 发布的账本（结构版本 2）
#[test]
fn released_v2_ledger_upgrades_keeping_inflight_work() {
    released_ledger_upgrades("v2", 2);
}

// 0.4.0～0.6.0 发布的账本（结构版本 3）
#[test]
fn released_v3_ledger_upgrades_keeping_inflight_work() {
    released_ledger_upgrades("v3", 3);
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&open_fixture(d.path(), "v3", 3)).unwrap();
    let wt: String = s.conn().query_row("SELECT worktree FROM executions WHERE id='ex_v3_ok'", [], |r| r.get(0)).unwrap();
    assert_eq!(wt, "/fixture/wt-a", "版本 3 的实测字段保留");
}

// 比本版 aq 新的账本不动它、报错
#[test]
fn newer_ledger_is_refused_untouched() {
    let d = tempfile::tempdir().unwrap();
    let p = open_fixture(d.path(), "v3", aq_store::SCHEMA_VERSION + 1);
    assert!(Store::open(&p).is_err(), "更新版本的账本应报错");
    let c = Conn::open(&p).unwrap();
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, aq_store::SCHEMA_VERSION + 1, "版本号没被改写");
    drop(c);
    let n: i64 = Conn::open(&p).unwrap().query_row("SELECT count(*) FROM executions", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 5, "数据没被动过");
}
