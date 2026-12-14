//! 默认账本清理别的账本留下的虚拟设备。别的账本（演示、测试用的临时状态目录）不再运行后，它借出的设备没人收回。
//! - 按主人收回：iOS 模拟器、Android 实例、浏览器会话，别的账本借出时留了主人信息（见 owners），
//!   借用者已退出或借期已到就删；Android 连同建它的账本目录里的 AVD 一起删。
//! - 按闲置收回：iOS 模拟器另外看有没有人在用，连续闲置到闲置阈值就删，没有主人信息的（旧版 aq 借出的）也管得到。
//!   闲置起点记在 `foreign/<UDID>` 的修改时间里。没有主人信息的 Android 实例和浏览器会话判断不了，不动。

use std::collections::HashSet;
use std::path::Path;

use aq_core::devname::{foreign_step, other_ledger_hold, owner_step, ForeignStep, OwnerStep};
use aq_core::model::DeviceType;
use aq_core::ports::{Procs, Simulator};
use aq_core::usage::{devices_in_use, mark_aq_descendants};
use aq_store::Store;

use super::check::mtime_ms;
use super::ctx::Ctx;
use super::error::AppResult;
use super::owners::{self, OwnerInfo};

/// `list`：对账时列出的这类设备（名字, 设备 id）。只由默认账本调用。
pub fn sweep(ctx: &Ctx, store: &Store, t: DeviceType, sim: &dyn Simulator, list: &[(String, String)]) -> AppResult<()> {
    let gone = by_owner(ctx, t, sim, list);
    if t == DeviceType::IosSim {
        let rest: Vec<(String, String)> = list.iter().filter(|(_, id)| !gone.contains(id)).cloned().collect();
        by_idle(ctx, store, sim, &rest)?;
    }
    Ok(())
}

/// 按主人信息收回，返回删掉的设备 id。本账本认得的名字不动（设备 id 可能被本账本复用过）。
fn by_owner(ctx: &Ctx, t: DeviceType, sim: &dyn Simulator, list: &[(String, String)]) -> HashSet<String> {
    let infos = owners::read(t, list);
    let mut gone = HashSet::new();
    for (name, id) in list {
        let Some(o) = infos.get(id) else { continue };
        // Android 实例的名字记在建它的账本目录里，这里列出来是 aq-unknown-0，只能按设备 id 认
        if ctx.my_hold_of(name).is_some() || (t != DeviceType::AndroidEmu && *name != o.name) {
            continue;
        }
        let alive = (o.holder.pid != 0).then(|| ctx.procs.alive(o.holder));
        let why = match owner_step(alive, ctx.now(), o.expires_at_ms) {
            OwnerStep::Keep => continue,
            OwnerStep::HolderGone => "its holder exited",
            OwnerStep::Expired => "its hold time is up",
        };
        let noun = super::simgc::device_noun(t);
        match sim.delete(id) {
            Ok(()) => {
                remove_avd(t, o);
                owners::forget(id);
                gone.insert(id.clone());
                ctx.log_note(&o.hold, &format!("another aq's {noun} {} ({id}): {why}; deleted", o.name));
            }
            Err(e) => ctx.log_note(&o.hold, &format!("deleting another aq's {noun} {} ({id}) failed: {e}; will retry", o.name)),
        }
    }
    gone
}

/// Android 实例停掉后，删建它的账本目录里的 AVD 和端口名字记录；删不掉的留着，只占磁盘几 KB。
fn remove_avd(t: DeviceType, o: &OwnerInfo) {
    if t != DeviceType::AndroidEmu {
        return;
    }
    let emu = Path::new(&o.emu_dir);
    let _ = aq_sys::avd::remove(&emu.join("avd"), &o.name);
    if let Some(port) = o.device.strip_prefix("emulator-") {
        let _ = std::fs::remove_file(emu.join(format!("{port}.name")));
    }
}

/// 按闲置收回别的账本的 iOS 模拟器。
fn by_idle(ctx: &Ctx, store: &Store, sim: &dyn Simulator, list: &[(String, String)]) -> AppResult<()> {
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

/// 此刻有进程在用的 UDID。本账本自己的执行、借用的 runner 及其后代不算（与借用的在用判定一致）。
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
