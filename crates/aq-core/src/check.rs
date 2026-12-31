//! 所有命令共用的「检查」：plan(快照, 探测结果) → 动作。
//! 同样的输入永远得到同样的输出；IO 由 app 层按动作执行。

use std::collections::{HashMap, HashSet};

use crate::admit::trial::{self, Trial};
use crate::admit::{admit, small, AdmitResult, Demand, Item, Ledger, SysSample};
use crate::capacity::{Capacity, Limits};
use crate::model::{AccountRow, DeviceRow, ExecStatus, ExecView, HoldStatus, HoldView, ReclaimReason, Resources};
use crate::order::Waiter;

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub now_ms: i64,
    pub execs: Vec<ExecView>,
    pub holds: Vec<HoldView>,
    pub devices: Vec<DeviceRow>,
    pub accounts: Vec<AccountRow>,
    /// 这次检查同一事务里正要提交的 `aq run` 命令（没有时为空）：参数带着借到的设备 id 时提交那一刻就算在用。
    pub submitting: Vec<String>,
    /// 试跑的记录；None 是开关关着。
    pub trial: Option<TrialRuns>,
    /// 经 agb 编译的执行各要用哪个编译槽：执行 id → 槽的标识。没记下的不等槽，照常放行，由 agb 自己排。
    pub slots: HashMap<String, String>,
    /// 最近一条非小任务的结束时刻；没有借用在等时不查，为 None。
    pub big_ended_at: Option<i64>,
}

/// 过了借期后，最多再等点名它的排队命令多久：1 小时。假设：12-19 到 12-26 开始过的 2220 条命令里，排队超过 1 小时的只有 4 条。
const AWAIT_QUEUED_MS: i64 = 3600 * 1000;

/// 试跑的记录（app 层在事务里读出）。
#[derive(Debug, Clone, Default)]
pub struct TrialRuns {
    /// 靠试跑放行的执行 id。记录丢了的按原估计全额记账。
    pub ids: HashSet<String>,
    /// 其中实际用量超过过 1G 的：之后回落了也按原估计全额记账。
    pub outgrown: HashSet<String>,
    /// 本机历史上单条命令的最大用量（MB）。
    pub largest_mb: i64,
}

/// 探测结果（app 层采集；除了 in_use 都在事务里）。缺省视为「还活着/还在用」，宁可不收回也不误收回。
#[derive(Debug, Clone, Default)]
pub struct Probes {
    /// runner 的锁拿得到 = runner 已不在。key 是执行或借用 id。
    pub runner_gone: HashMap<String, bool>,
    /// 执行的进程组是否还有进程（只对 runner 已不在的 running 执行有意义）。
    pub group_alive: HashMap<String, bool>,
    /// 运行中执行的进程组当前内存（MB）。
    pub group_mem_mb: HashMap<String, i64>,
    /// 借用者进程是否还在（进程号 + 启动时间都对得上）。
    pub owner_alive: HashMap<String, bool>,
    /// holds/<id>.used 的修改时间；没有文件时用 acquired_at。
    pub last_used_at: HashMap<String, i64>,
    /// 此刻探测到有 aq 之外的进程在用的借用 id（usage 模块判定）。
    pub in_use: HashSet<String>,
    /// in_use 看得太早（看得慢，或之后等写锁等了很久）：没列在里面的说不准，这次不按闲置收回。
    pub in_use_stale: bool,
    pub sys: SysSample,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// runner 不在、命令进程也没了 → interrupted。
    Interrupt(String),
    /// 排队中的执行 runner 消失 → 重新拉起，保持排队位置。
    RespawnExec(String),
    /// 等待中的借用 runner 消失 → 先删半成品模拟器和已分配的行，再重新拉起。
    RespawnHold(String),
    Reclaim(String, ReclaimReason),
    /// 借用此刻在用：把 holds/<id>.used 改成现在。
    MarkUsed(String),
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub actions: Vec<Action>,
    pub admit: AdmitResult,
}

fn gone(p: &Probes, id: &str) -> bool {
    p.runner_gone.get(id).copied().unwrap_or(false)
}

fn recover_execs(s: &Snapshot, p: &Probes, out: &mut Vec<Action>) {
    for e in &s.execs {
        if !gone(p, &e.id) {
            continue;
        }
        match e.status {
            ExecStatus::Running if !p.group_alive.get(&e.id).copied().unwrap_or(true) => {
                out.push(Action::Interrupt(e.id.clone()));
            }
            ExecStatus::Queued => out.push(Action::RespawnExec(e.id.clone())),
            _ => {}
        }
    }
}

/// 这组借用的设备 id 出现在排队、运行中或正要提交的 aq run 参数里。
fn named_by_run(s: &Snapshot, ids: &[&str]) -> bool {
    let live = s.execs.iter().filter(|e| !e.status.is_terminal()).map(|e| e.argv.as_slice());
    std::iter::once(s.submitting.as_slice()).chain(live).any(|argv| ids.iter().any(|id| crate::usage::argv_mentions(argv, id)))
}

/// 这组借用提出之后、到期之前提交的 aq run 点名了它的设备、还没结束：等它们跑完再收，不然排到时设备已经删了。
/// 等得有尽头：到期后才提交的不算；还在排队的最多再等 1 小时（它可能正等着别人，别人又等这台设备）；
/// 在跑的有超时，超时由 runner 执行，所以 runner 不在了的不算。
fn awaited(h: &HoldView, ids: &[&str], (s, p): (&Snapshot, &Probes), expired_at: i64) -> bool {
    let waits = |e: &&ExecView| match e.status {
        ExecStatus::Queued => s.now_ms < expired_at + AWAIT_QUEUED_MS, // runner 不在的这次检查就会重新拉起
        ExecStatus::Running => !gone(p, &e.id),
        _ => false,
    };
    let mut during = s.execs.iter().filter(waits).filter(|e| (h.requested_at..expired_at).contains(&e.submitted_at));
    during.any(|e| ids.iter().any(|id| crate::usage::argv_mentions(&e.argv, id)))
}

/// 收回原因，按「借用者退出 → 到了借期 → 闲置」取第一个。
fn reclaim_reason(h: &HoldView, ids: &[&str], (s, p): (&Snapshot, &Probes), lim: &Limits, used: bool) -> Option<ReclaimReason> {
    if !p.owner_alive.get(&h.id).copied().unwrap_or(true) {
        return Some(ReclaimReason::OwnerExit);
    }
    let acquired = h.acquired_at.unwrap_or(s.now_ms);
    let expired_at = acquired + h.request.hold_ms(lim.default_hold_ms);
    if s.now_ms >= expired_at && !awaited(h, ids, (s, p), expired_at) {
        return Some(ReclaimReason::Expired);
    }
    // 只有浏览器、桌面会话的借用探测不到使用，不按闲置收回
    let probed = s.devices.iter().any(|d| d.hold_id == h.id && d.dtype.usage_probed());
    let last = p.last_used_at.get(&h.id).copied().unwrap_or(acquired);
    (probed && !used && !p.in_use_stale && s.now_ms - last >= lim.idle_reclaim_ms).then_some(ReclaimReason::Idle)
}

fn reclaim_holds(s: &Snapshot, p: &Probes, lim: &Limits, out: &mut Vec<Action>) {
    for h in &s.holds {
        match h.status {
            HoldStatus::Held => {
                let ids: Vec<&str> = s.devices.iter().filter(|d| d.hold_id == h.id).filter_map(|d| d.device.as_deref()).collect();
                let used = p.in_use.contains(&h.id) || named_by_run(s, &ids);
                match reclaim_reason(h, &ids, (s, p), lim, used) {
                    Some(why) => out.push(Action::Reclaim(h.id.clone(), why)),
                    None if used => out.push(Action::MarkUsed(h.id.clone())),
                    None => {}
                }
            }
            HoldStatus::Waiting if gone(p, &h.id) => out.push(Action::RespawnHold(h.id.clone())),
            _ => {}
        }
    }
}

/// 运行中的执行此刻按多少记账；开着试跑时顺带记下它占不占试跑名额、看清了没有。
fn book_running(e: &ExecView, r: &Resources, used_mb: i64, big: bool, (s, p): (&Snapshot, &Probes), l: &mut Ledger) -> Resources {
    let (Some(runs), Some(t)) = (&s.trial, &mut l.trial) else { return *r };
    let age_ms = s.now_ms - e.started_at.unwrap_or(s.now_ms);
    t.fresh += i64::from(big && age_ms < trial::STAGGER_MS);
    // runner 不在的没人盯着，按原估计全额记
    if !runs.ids.contains(&e.id) || gone(p, &e.id) {
        return *r;
    }
    t.running += i64::from(age_ms < trial::TRIAL_MS);
    let mem_mb = if runs.outgrown.contains(&e.id) { r.mem_mb.max(used_mb) } else { trial::booked_mb(r.mem_mb, used_mb) };
    Resources { mem_mb, ..*r }
}

/// 当前占用：运行中的执行 + 已分配借用的设备和账号（本轮被收回的借用只释放账号和真机，模拟器删完前仍计内存）。
fn ledger((s, p): (&Snapshot, &Probes), actions: &[Action], cap: &Capacity, lim: &Limits) -> Ledger {
    let reclaimed: Vec<&str> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Reclaim(id, _) | Action::RespawnHold(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let interrupted: Vec<&str> =
        actions.iter().filter_map(|a| if let Action::Interrupt(id) = a { Some(id.as_str()) } else { None }).collect();
    let trial = s.trial.as_ref().map(|t| Trial { largest_mb: t.largest_mb, ..Trial::default() });
    let just_ended = s.big_ended_at.is_some_and(|t| s.now_ms - t < lim.alone_after_ms);
    let mut l = Ledger { trial, just_ended, ..Ledger::default() };
    for e in s.execs.iter().filter(|e| e.status == ExecStatus::Running && !interrupted.contains(&e.id.as_str())) {
        if let Some(r) = &e.res {
            let used = p.group_mem_mb.get(&e.id).copied().unwrap_or(0);
            // 大小按原估计判断：试跑中记账降到 1G，不等于它是小任务
            let big = !small(r, e.est_s);
            l.big += i64::from(big);
            let booked = book_running(e, r, used, big, (s, p), &mut l);
            l.add_exec(&booked, used);
        }
        l.slots.extend(s.slots.get(&e.id).cloned());
    }
    for d in &s.devices {
        let freed = reclaimed.contains(&d.hold_id.as_str());
        if d.dtype.is_virtual() {
            if !(freed && d.device.is_none()) {
                l.add_sim(d.dtype, cap.sim_mem_mb(d.dtype), d.device.is_some());
            }
        } else if let (Some(dev), false) = (&d.device, freed) {
            l.devices.insert(dev.clone());
        }
    }
    for a in s.accounts.iter().filter(|a| !reclaimed.contains(&a.hold_id.as_str())) {
        l.accounts.insert(a.account.clone());
    }
    l
}

/// 排队项：已评估的 queued 执行 + 还没分配的 waiting 借用，先后见 [`crate::order`]。
/// 执行的已等时长从提交时刻算。
fn queue(s: &Snapshot, actions: &[Action], lim: &Limits) -> Vec<Item> {
    let mut v: Vec<(Waiter, Item)> = vec![];
    let waiter = |id: &str, at, first_at| Waiter { id: id.into(), at, first_at };
    for e in s.execs.iter().filter(|e| e.status == ExecStatus::Queued) {
        if let Some(r) = e.res {
            let overdue = s.now_ms - e.submitted_at >= lim.alone_after_ms;
            let small = small(&r, e.est_s);
            let trial = trial::eligible(&r, small, e.est_s);
            let (slot, named) = (s.slots.get(&e.id).cloned(), e.first_at.is_some());
            let item = Item { id: e.id.clone(), demand: Demand::Exec(r), small, trial, overdue, slot, named };
            v.push((waiter(&e.id, e.submitted_at, e.first_at), item));
        }
    }
    let allocated: Vec<&str> = s.devices.iter().map(|d| d.hold_id.as_str()).collect();
    for h in s.holds.iter().filter(|h| h.status == HoldStatus::Waiting) {
        let respawn = actions.contains(&Action::RespawnHold(h.id.clone()));
        if respawn || !allocated.contains(&h.id.as_str()) {
            let (demand, named) = (Demand::Hold(h.request.clone()), h.first_at.is_some());
            let item = Item { id: h.id.clone(), demand, small: false, trial: false, overdue: false, slot: None, named };
            v.push((waiter(&h.id, h.requested_at, h.first_at), item));
        }
    }
    v.sort_by(|a, b| a.0.rank().cmp(&b.0.rank()));
    v.into_iter().map(|(_, it)| it).collect()
}

pub fn plan(s: &Snapshot, p: &Probes, cap: &Capacity, lim: &Limits) -> Plan {
    let mut actions = vec![];
    recover_execs(s, p, &mut actions);
    reclaim_holds(s, p, lim, &mut actions);
    let l = ledger((s, p), &actions, cap, lim);
    let admit = admit(&queue(s, &actions, lim), l, cap, &p.sys);
    Plan { actions, admit }
}

#[cfg(test)]
mod first_tests;
#[cfg(test)]
mod tests;
