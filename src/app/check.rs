//! 所有命令共用的「检查」在 app 层的落地：事务里采集探测 → core::plan → 执行动作。

use std::collections::HashMap;
use std::fs::File;
use std::time::Duration;

use aq_core::admit::{SysSample, SMALL_MEM_MB};
use aq_core::check::{plan, Action, Plan, Probes, Snapshot, TrialRuns};
use aq_core::model::{ExecStatus, HoldStatus, ReclaimReason};
use aq_core::ports::{Locks, Procs, SysRes};
use aq_store::Conn;
use aq_sys::lock::inheritable;

use super::ctx::{timed, Ctx};
use super::error::{AppError, AppResult};
use super::spawn;
use super::usage::InUse;

/// 检查结果；`self_id` 自己的锁不探测（自己持有）。
pub struct Checked {
    pub plan: Plan,
    /// 这次检查采到的整机读数。
    pub sys: SysSample,
}

pub(crate) fn mtime_ms(p: &std::path::Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    m.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as i64)
}

fn probe(ctx: &Ctx, s: &Snapshot, (self_id, seen): (Option<&str>, &InUse), guards: &mut HashMap<String, File>) -> AppResult<Probes> {
    let mut p = Probes { sys: ctx.sys.sample(), ..Probes::default() };
    ctx.track_pressure(p.sys.mem_tight());
    let mut try_runner = |id: &str| -> AppResult<bool> {
        if Some(id) == self_id {
            return Ok(false);
        }
        match ctx.locks.try_lock(id).map_err(AppError::Fatal)? {
            Some(f) => {
                guards.insert(id.to_string(), f);
                Ok(true)
            }
            None => Ok(false),
        }
    };
    for e in &s.execs {
        let gone = try_runner(&e.id)?;
        p.runner_gone.insert(e.id.clone(), gone);
        if let (ExecStatus::Running, Some(pg)) = (e.status, e.pgid) {
            p.group_mem_mb.insert(e.id.clone(), ctx.procs.group_mem_mb(pg.pid));
            if gone {
                p.group_alive.insert(e.id.clone(), ctx.procs.group_alive(pg));
            }
        }
    }
    for h in &s.holds {
        match h.status {
            HoldStatus::Held => {
                if h.owner != aq_core::model::ProcId::UNKNOWN {
                    p.owner_alive.insert(h.id.clone(), ctx.procs.alive(h.owner));
                    // 未识别的不核对
                }
                if let Some(t) = mtime_ms(&ctx.dirs.used_file(&h.id)) {
                    p.last_used_at.insert(h.id.clone(), t);
                }
            }
            HoldStatus::Waiting => {
                let gone = try_runner(&h.id)?;
                p.runner_gone.insert(h.id.clone(), gone);
            }
            _ => {}
        }
    }
    p.in_use = seen.holds.clone();
    p.in_use_stale = seen.stale;
    Ok(p)
}

fn apply(ctx: &Ctx, c: &Conn, a: &Action, guards: &mut HashMap<String, File>) -> AppResult<bool> {
    let now = ctx.now();
    match a {
        Action::Interrupt(id) => {
            if aq_store::interrupt(c, id, now)? {
                ctx.log_transition(id, "running", "interrupted", "runner and command are both gone");
            }
        }
        Action::RespawnExec(id) | Action::RespawnHold(id) => {
            if matches!(a, Action::RespawnHold(_)) {
                aq_store::clear_allocation(c, id)?; // 半成品模拟器由新 runner 启动时按 aq-<id>- 前缀删除
            }
            let Some(lock) = guards.remove(id) else { return Ok(false) };
            let fd = inheritable(&lock).map_err(AppError::Fatal)?;
            timed(&ctx.lock_spent.starting, || spawn::runner(ctx, id, fd))?;
            ctx.log_note(id, "runner was gone; restarted it, queue position kept");
        }
        Action::Reclaim(id, why) => {
            if aq_store::end_hold(c, id, HoldStatus::Reclaimed, now)? {
                ctx.clear_hold_files(id);
                let reason = match why {
                    ReclaimReason::OwnerExit => "holder process exited",
                    ReclaimReason::Idle => "idle past the limit",
                    ReclaimReason::Expired => "held past its hold time (--for, default 1h)",
                };
                ctx.log_transition(id, "held", "reclaimed", reason);
                return Ok(true);
            }
        }
        Action::MarkUsed(id) => super::usage::mark_used(ctx, id),
    }
    Ok(false)
}

/// 试跑的记录：运行中的执行里哪些是靠试跑放行的，和本机历史上单条命令的最大用量。
fn trial_runs(ctx: &Ctx, c: &Conn, s: &Snapshot) -> AppResult<TrialRuns> {
    let mut t = TrialRuns { largest_mb: aq_store::largest_peak_mb(c)?, ..TrialRuns::default() };
    for e in s.execs.iter().filter(|e| e.status == ExecStatus::Running) {
        let Ok(mark) = std::fs::read(ctx.dirs.trial_file(&e.id)) else { continue }; // 没有或读不了：按全额记账
        t.ids.insert(e.id.clone());
        if !mark.is_empty() {
            t.outgrown.insert(e.id.clone());
        }
    }
    Ok(t)
}

/// 没结束的执行各要用哪个编译槽。没有记录、读不了或没写完整（空的）：不等槽，由 agb 自己排。
fn slots(ctx: &Ctx, s: &Snapshot) -> HashMap<String, String> {
    let key = |id: &str| std::fs::read_to_string(ctx.dirs.slot_file(id)).ok().filter(|k| !k.is_empty());
    s.execs.iter().filter_map(|e| Some((e.id.clone(), key(&e.id)?))).collect()
}

/// 试跑的执行第一次被看到超过 1G 时记下来：编译这类命令用量会起落，回落时不能又按 1G 记。
fn note_outgrown(ctx: &Ctx, s: &Snapshot, p: &Probes) {
    let Some(t) = &s.trial else { return };
    for id in t.ids.difference(&t.outgrown).filter(|id| p.group_mem_mb.get(*id).is_some_and(|m| *m > SMALL_MEM_MB)) {
        let _ = std::fs::write(ctx.dirs.trial_file(id), b"outgrown"); // 写不进去下次检查再写
    }
}

/// 开一个要做检查的事务：先看好哪些设备有人在用，再拿写锁。
pub fn tx<T>(store: &mut aq_store::Store, f: impl FnOnce(&Conn, &InUse) -> AppResult<T>) -> AppResult<T> {
    let seen = super::usage::look(store.conn())?;
    store.tx(|c| f(c, &seen.locked()))
}

/// 在调用方已开的事务里做一次检查。
pub fn check_in(ctx: &Ctx, c: &Conn, seen: &InUse, self_id: Option<&str>) -> AppResult<Checked> {
    check_submitting(ctx, c, seen, self_id, &[])
}

/// 同 check_in；`submitting` 是同一事务里正要提交的 aq run 命令，参数带着借到的设备 id 时提交那一刻就算在用。
pub fn check_submitting(ctx: &Ctx, c: &Conn, seen: &InUse, self_id: Option<&str>, submitting: &[String]) -> AppResult<Checked> {
    let mut snapshot = aq_store::snapshot(c, ctx.now())?;
    snapshot.submitting = submitting.to_vec();
    if ctx.config.trial_runs {
        snapshot.trial = Some(trial_runs(ctx, c, &snapshot)?);
    }
    snapshot.slots = slots(ctx, &snapshot);
    let mut guards = HashMap::new();
    let probes = timed(&ctx.lock_spent.probing, || probe(ctx, &snapshot, (self_id, seen), &mut guards))?;
    note_outgrown(ctx, &snapshot, &probes);
    let plan = plan(&snapshot, &probes, &ctx.config.cap, &ctx.limits);
    let mut reclaimed = false;
    for a in &plan.actions {
        reclaimed |= apply(ctx, c, a, &mut guards)?;
    }
    if reclaimed || !aq_store::orphan_sim_rows(c)?.is_empty() || super::simgc::due(ctx) {
        timed(&ctx.lock_spent.starting, || super::simgc::kick(ctx))?;
    }
    Ok(Checked { plan, sys: probes.sys })
}

/// 已经等过一阵的前台命令，再拿写锁最多等这么久：加上之前等的，仍在 agent 单条命令的 2 分钟上限内。
const LATE_LOCK_WAIT: Duration = Duration::from_secs(5);

pub fn wait_less_from_now(ctx: &Ctx, store: &aq_store::Store) -> AppResult<()> {
    Ok(store.wait_for_lock(LATE_LOCK_WAIT.min(ctx.tuning.lock_wait))?)
}

/// 给出结果前再检查一次，只为说清在等什么；拿不到写锁返回 None，不能因此丢掉已经查到的结果。
pub fn check_late(ctx: &Ctx, store: &mut aq_store::Store) -> AppResult<Option<Checked>> {
    wait_less_from_now(ctx, store)?;
    match check(ctx, store) {
        Err(AppError::Busy) => Ok(None),
        r => r.map(Some),
    }
}

/// 单独开一个事务做检查（status、cancel、release 开头用）。
pub fn check(ctx: &Ctx, store: &mut aq_store::Store) -> AppResult<Checked> {
    tx(store, |c, seen| check_in(ctx, c, seen, None))
}
