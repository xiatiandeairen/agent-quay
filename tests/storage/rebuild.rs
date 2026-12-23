//! 结构版本对不上的账本整个清空、按 schema.sql 重建（规则 store/rebuild-on-schema-change）。

use aq_store::{Conn, Store};

/// 一个结构版本是 `version`、带一条执行和一条借用的旧账本。
fn old_ledger(dir: &std::path::Path, version: i64) -> std::path::PathBuf {
    let p = dir.join("aq.db");
    let c = Conn::open(&p).unwrap();
    c.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE executions (id TEXT PRIMARY KEY, old_only TEXT);
         INSERT INTO executions VALUES ('ex_old', 'x');
         CREATE TABLE holds (id TEXT PRIMARY KEY);
         CREATE TABLE hold_devices (hold_id TEXT NOT NULL REFERENCES holds(id), device TEXT);
         INSERT INTO holds VALUES ('hd_old');
         INSERT INTO hold_devices VALUES ('hd_old', 'SIM-1');",
    )
    .unwrap();
    c.pragma_update(None, "user_version", version).unwrap();
    p
}

fn assert_fresh(s: &Store) {
    let c = s.conn();
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, aq_store::SCHEMA_VERSION, "版本号换成当前的");
    let n: i64 = c.query_row("SELECT count(*) FROM executions", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0, "旧记录清空");
    assert!(aq_store::active_holds(c).unwrap().is_empty(), "旧借用清空");
    let mem = Conn::open_in_memory().unwrap();
    mem.execute_batch(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/crates/aq-store/schema.sql")).unwrap()).unwrap();
    assert_eq!(aq_store::schema_dump(c).unwrap(), aq_store::schema_dump(&mem).unwrap(), "按 schema.sql 重建，旧表一张不剩");
}

// 旧版本（含迁移时代的 1～5）的账本：清空重建，并告诉调用方
#[test]
fn av_rebuild_on_schema_change_older_ledger_is_rebuilt() {
    for v in [1, 3, 5] {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&old_ledger(d.path(), v)).unwrap();
        assert!(s.rebuilt(), "版本 {v}：报告重建了");
        assert_fresh(&s);
    }
}

// 版本号不同就重建，不分新旧
#[test]
fn av_rebuild_on_schema_change_other_version_is_rebuilt_too() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&old_ledger(d.path(), aq_store::SCHEMA_VERSION + 1)).unwrap();
    assert!(s.rebuilt());
    assert_fresh(&s);
}

// 新建的空库不算重建；版本对上的账本原样保留
#[test]
fn av_rebuild_on_schema_change_fresh_and_current_ledgers_are_kept() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("aq.db");
    let s = Store::open(&p).unwrap();
    assert!(!s.rebuilt(), "空库第一次建表不报重建");
    s.conn()
        .execute("INSERT INTO executions (id, status, cwd, argv, profile_key, submitted_at) VALUES ('keep','queued','/','[]','k',1)", [])
        .unwrap();
    drop(s);
    let s = Store::open(&p).unwrap();
    assert!(!s.rebuilt());
    let n: i64 = s.conn().query_row("SELECT count(*) FROM executions", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1, "当前版本的账本不动");
}

// 结构版本由 schema.sql 的内容决定：改了 schema.sql，版本号就变，下次打开就重建
#[test]
fn av_rebuild_on_schema_change_schema_version_follows_schema_sql() {
    let sql = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/crates/aq-store/schema.sql")).unwrap();
    let mut h: u32 = 0x811c_9dc5;
    for b in &sql {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    let want = match i64::from(h & 0x7fff_ffff) {
        0 => 1,
        v => v,
    };
    assert_eq!(aq_store::SCHEMA_VERSION, want, "SCHEMA_VERSION 应是 schema.sql 内容的 FNV-1a 低 31 位");
}
