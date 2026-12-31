//! aq-store：SQLite 账本。
//! 每个连接：busy_timeout 打开时是 5000，之后由调用方按前台、后台改（`wait_for_lock`）；foreign_keys = ON；建库时：journal_mode = WAL、synchronous = NORMAL。
//! 查询约定：列出进行中的执行分两次等值查询（先 running 再 queued），不写 status IN (...)。

mod exec;
mod hold;
mod retention;
mod snapshot;

use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode, TransactionBehavior};

pub use exec::{ExecRow, Finish, NewExec};
pub use hold::{HoldRow, NewHold};
pub use rusqlite::types::{FromSql, FromSqlResult, ValueRef};
pub use rusqlite::Connection as Conn;
pub use rusqlite::ToSql;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// 到时限还没拿到写锁：reason=busy，数据未改。
    #[error("database busy: could not get the write lock in time")]
    Busy,
    #[error("database error: {0}")]
    Sql(String),
    #[error("database corrupt: {0}")]
    Corrupt(String),
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        match e.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy) | Some(ErrorCode::DatabaseLocked) => StoreError::Busy,
            _ => StoreError::Sql(e.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// 当前结构的唯一来源。改了它，下次打开时旧账本整个清空、按它重建（还没有外部用户，不写迁移）。
const SCHEMA_SQL: &str = include_str!("../schema.sql");

/// 结构版本（PRAGMA user_version）：schema.sql 内容的 FNV-1a 哈希取低 31 位，避开空库的 0。
pub const SCHEMA_VERSION: i64 = schema_hash(SCHEMA_SQL.as_bytes());

const fn schema_hash(b: &[u8]) -> i64 {
    let mut h: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < b.len() {
        h ^= b[i] as u32;
        h = h.wrapping_mul(0x0100_0193);
        i += 1;
    }
    let v = (h & 0x7fff_ffff) as i64;
    if v == 0 {
        1
    } else {
        v
    }
}

pub struct Store {
    conn: Connection,
    rebuilt: bool,
    on_unlock: Option<OnUnlock>,
}

/// 每次放开写锁后调用，参数是这次占了多久。
type OnUnlock = Box<dyn Fn(Duration)>;

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let mut rebuilt = false;
        if !Self::ready(&conn)? {
            // 多个进程同时第一次打开：用库旁边的文件锁排队，设 WAL 和建表都在锁里
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path.with_extension("db.init.lock"))
                .map_err(|e| StoreError::Sql(format!("cannot open the init lock: {e}")))?;
            lock.lock().map_err(|e| StoreError::Sql(format!("cannot take the init lock: {e}")))?;
            let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
            if !mode.eq_ignore_ascii_case("wal") {
                return Err(StoreError::Sql(format!("cannot set journal_mode: {mode}")));
            }
            rebuilt = Self::rebuild(&mut conn)?;
        }
        Ok(Store { conn, rebuilt, on_unlock: None })
    }

    /// 已是 WAL 且结构是当前版本：直接用。
    fn ready(conn: &Connection) -> Result<bool> {
        let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Ok(mode.eq_ignore_ascii_case("wal") && v == SCHEMA_VERSION)
    }

    /// 结构不是当前版本：在一个 IMMEDIATE 事务里删光所有表、按 schema.sql 重建。被强杀就整体回滚。
    /// 返回是否清掉了一个有表的旧账本（空库第一次建表不算）。
    fn rebuild(conn: &mut Connection) -> Result<bool> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let v: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v == SCHEMA_VERSION {
            return Ok(false);
        }
        let tables: Vec<String> = {
            let mut q = tx.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?;
            let rows = q.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // 表之间有外键，删表顺序不定：外键检查推迟到提交时，那时表都已删完重建
        tx.pragma_update(None, "defer_foreign_keys", "ON")?;
        for t in &tables {
            tx.execute_batch(&format!("DROP TABLE \"{}\"", t.replace('"', "\"\"")))?;
        }
        tx.execute_batch(SCHEMA_SQL)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
        Ok(!tables.is_empty())
    }

    /// 这次打开是否因为结构变了清空重建了旧账本。
    pub fn rebuilt(&self) -> bool {
        self.rebuilt
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// 之后拿写锁最多等这么久，到时报 `Busy`。
    pub fn wait_for_lock(&self, max: Duration) -> Result<()> {
        Ok(self.conn.busy_timeout(max)?)
    }

    pub fn on_unlock(&mut self, f: impl Fn(Duration) + 'static) {
        self.on_unlock = Some(Box::new(f));
    }

    /// 一个 BEGIN IMMEDIATE 事务：开事务 → 读快照 → 算动作 → 执行 → 提交。出错整体回滚。
    pub fn tx<T, E: From<StoreError>>(&mut self, f: impl FnOnce(&Connection) -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(StoreError::from)?;
        let locked = Instant::now();
        let out = f(&tx).and_then(|v| tx.commit().map(|()| v).map_err(|e| StoreError::from(e).into()));
        if let Some(report) = &self.on_unlock {
            report(locked.elapsed());
        }
        out
    }
}

/// 库里的结构（建表语句），测试用来核对建出来的库。
pub fn schema_dump(conn: &Connection) -> Result<Vec<String>> {
    let mut st = conn.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type, name")?;
    let rows = st.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

pub use exec::{
    active_execs, big_ended_at, family_history, family_measured_before, get_exec, history, largest_peak_mb, machine_history,
    measured_before,
};
pub use exec::{
    cancel_queued, cancel_running, finish, insert_exec, interrupt, mark_heavy, mark_running, reject_exec, request_cancel, set_estimate,
    set_exec_first,
};
pub use hold::{
    accounts, active_holds, allocate, clear_allocation, devices, end_hold, get_hold, insert_hold, mark_held, set_device, set_hold_first,
};
pub use hold::{delete_device_row, orphan_sim_rows, reject_hold};
pub use retention::prune;
pub use snapshot::snapshot;
