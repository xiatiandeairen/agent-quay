//! 检查时探测借出的设备是否在用：列出本机进程交给 aq-core 的 usage 判定；
//! 浏览器、桌面会话不探测。

use std::collections::HashSet;
use std::fs::File;
use std::time::{Duration, Instant};

use aq_core::model::HoldStatus;
use aq_core::usage::{devices_in_use, mark_aq_descendants};
use aq_store::Conn;

use super::ctx::Ctx;
use super::error::AppResult;

/// 验收用：AQ_TEST_SCAN_MS 让列进程多花这么久，模拟机器被压到节能核上（实测最长 44.8 秒）。
fn slow_scan() {
    if let Some(ms) = std::env::var("AQ_TEST_SCAN_MS").ok().and_then(|v| v.parse().ok()) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// 开事务之前看好的：哪些借出的设备有人在用。
pub struct InUse {
    pub holds: HashSet<String>,
    /// 开始看的时刻：看到一半才来用的人可能漏掉，所以不从看完算。
    since: Instant,
    pub stale: bool,
}

/// 从开始看到拿到写锁超过这么久，没看到的就说不准了：这段时间里可能又有人用。
const STALE: Duration = Duration::from_secs(2);

impl InUse {
    /// 刚拿到写锁时调用，定下还算不算数。
    pub fn locked(mut self) -> InUse {
        self.stale = self.since.elapsed() > STALE;
        self
    }
}

/// 此刻在用的借用。没有借出的 iOS、Android 设备时不列进程。
/// 列全机进程平时约 10 毫秒，机器被压到节能核上时实测最长 44.8 秒：不能拿着写锁做，别人会一直等。
pub fn look(c: &Conn) -> AppResult<InUse> {
    let (holds, execs) = (aq_store::active_holds(c)?, aq_store::active_execs(c)?);
    let held: HashSet<&str> = holds.iter().filter(|h| h.status == HoldStatus::Held).map(|h| h.id.as_str()).collect();
    let mut devs = aq_store::devices(c)?;
    devs.retain(|d| d.dtype.usage_probed() && d.device.is_some() && held.contains(d.hold_id.as_str()));
    let mut out = InUse { holds: HashSet::new(), since: Instant::now(), stale: false };
    if devs.is_empty() {
        return Ok(out);
    }
    let known: HashSet<String> = execs.iter().map(|e| e.id.clone()).chain(holds.iter().map(|h| h.id.clone())).collect();
    let mut procs = aq_sys::procs::list_all();
    slow_scan();
    mark_aq_descendants(&mut procs, &known);
    let busy = devices_in_use(&procs, devs.iter().filter_map(|d| d.device.as_deref()));
    out.holds = devs.into_iter().filter(|d| d.device.as_ref().is_some_and(|id| busy.contains(id))).map(|d| d.hold_id).collect();
    Ok(out)
}

/// 把 holds/<id>.used 的修改时间改成现在。
pub fn mark_used(ctx: &Ctx, id: &str) {
    let path = ctx.dirs.used_file(id);
    if let Ok(f) = File::options().create(true).append(true).open(&path) {
        let _ = f.set_modified(std::time::SystemTime::now()); // 改不了时下次检查再改；最坏按闲置收回
    }
}
