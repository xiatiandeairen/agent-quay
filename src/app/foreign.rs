//! 默认账本清理别的账本留下的 iOS 模拟器（CASE-RECLAIM-15）。
//! 别的账本（演示、测试用的临时状态目录）不再运行后，它借出的模拟器没人收回。默认账本对账时看这些模拟器有没有人在用，
//! 连续闲置到闲置阈值就删：建它的账本若还在运行，按同一条闲置规则也会收回它。闲置起点记在 `foreign/<UDID>` 的修改时间里。
//! 只看 iOS 模拟器：Android 实例的 AVD 在各自的状态目录里，别的账本的看不到；浏览器会话探测不到使用。

use std::collections::HashSet;
use std::path::Path;

use aq_core::devname::{foreign_step, other_ledger_hold, ForeignStep};
use aq_core::ports::Simulator;
use aq_core::usage::{devices_in_use, mark_aq_descendants};
use aq_store::Store;

use super::check::mtime_ms;
use super::ctx::Ctx;
use super::error::AppResult;

/// `list`：对账时列出的 `aq-` 开头的模拟器（名字, UDID）。
pub fn sweep(ctx: &Ctx, store: &Store, sim: &dyn Simulator, list: &[(String, String)]) -> AppResult<()> {
    let dir = ctx.dirs.state.join("foreign");
    let foreign: Vec<(&str, &str, String)> =
        list.iter().filter_map(|(n, u)| other_ledger_hold(n, &ctx.ledger).map(|h| (n.as_str(), u.as_str(), h))).collect();
    forget_gone(&dir, &foreign);
    if foreign.is_empty() {
        return Ok(());
    }
    let busy = in_use(store, foreign.iter().map(|f| f.1))?;
    let (now, idle_ms) = (ctx.now(), ctx.limits.idle_reclaim_ms);
    for (name, udid, hold) in foreign {
        let mark = dir.join(udid);
        match foreign_step(busy.contains(udid), mtime_ms(&mark), now, idle_ms) {
            ForeignStep::InUse => {
                let _ = std::fs::remove_file(&mark); // 本来就没有也无妨
            }
            ForeignStep::StartIdle => {
                let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&mark, b""));
                // 写不进去下次再记
            }
            ForeignStep::Wait => {}
            ForeignStep::Delete => match sim.delete(udid) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&mark);
                    let mins = idle_ms / 60_000;
                    ctx.log_note(&hold, &format!("another aq's simulator {name} ({udid}) unused for {mins} minutes; deleted"));
                }
                Err(e) => ctx.log_note(&hold, &format!("deleting another aq's simulator {name} ({udid}) failed: {e}; will retry")),
            },
        }
    }
    Ok(())
}

/// 此刻有进程在用的 UDID。本账本自己的执行、借用的 runner 及其后代不算（与借用的在用判定一致，design.md 3.3）。
fn in_use<'a>(store: &Store, udids: impl IntoIterator<Item = &'a str>) -> AppResult<HashSet<String>> {
    let execs = aq_store::active_execs(store.conn())?.into_iter().map(|e| e.id);
    let known: HashSet<String> = execs.chain(aq_store::active_holds(store.conn())?.into_iter().map(|h| h.id)).collect();
    let mut procs = aq_sys::procs::list_all();
    mark_aq_descendants(&mut procs, &known);
    Ok(devices_in_use(&procs, udids))
}

/// 已经不在列表里的模拟器（被删掉、被别的账本收回）不再记闲置起点。
fn forget_gone(dir: &Path, foreign: &[(&str, &str, String)]) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let live: HashSet<&str> = foreign.iter().map(|f| f.1).collect();
    for e in rd.flatten() {
        if !live.contains(e.file_name().to_string_lossy().as_ref()) {
            let _ = std::fs::remove_file(e.path()); // 删不掉下次再删
        }
    }
}
