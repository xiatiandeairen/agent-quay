//! 试跑和错开起步（配置 `trial_runs`，默认关）：分不出大小的命令被内存挡住时，不等，先跑起来看实际用量。
//! 数值都是在调度模拟里选的假设；开关关着时 [`Ledger::trial`] 是 None，这里的规则一条都不生效。

use std::collections::BTreeSet;

use super::{Demand, Item, Kind, Ledger, Need, Pressure, SysSample, SMALL_EST_S, SMALL_MEM_MB};
use crate::capacity::Capacity;
use crate::model::Resources;

/// 同时占着试跑名额的执行条数。
pub const SLOTS: i64 = 1;
/// 试跑满这么久（或已结束）就算看清了大小，名额让给下一条。
pub const TRIAL_MS: i64 = 30_000;
/// 可用内存不到物理内存的这个百分比时不试跑：内存已经吃紧还往上加，模拟里会整天卡死。
pub const MIN_AVAIL_PCT: i64 = 42;
/// 非小任务放行后这么久内算没看清：实际占用还没反映到可用内存里。
pub const STAGGER_MS: i64 = 30_000;
/// 每条没看清的非小任务另外留这么多内存，防它比估计的大得多。
pub const UNSEEN_MB: i64 = 6144;

/// 试跑用的账。
#[derive(Debug, Clone, Default)]
pub struct Trial {
    /// 占着试跑名额的执行条数。
    pub running: i64,
    /// 刚放行、实际占用还没看清的非小任务条数。
    pub fresh: i64,
    /// 本机历史上单条命令的最大用量，0 是还没有历史。
    pub largest_mb: i64,
}

/// 可以试跑：不是重任务、不是小任务，预计时长未知（首次见到）或不长。
pub fn eligible(r: &Resources, small: bool, est_s: Option<i64>) -> bool {
    !r.heavy && !small && est_s.is_none_or(|s| s <= SMALL_EST_S)
}

/// 试跑的执行记多少内存：实际没超过 1G 时最多记 1G，超过就按原来的估计（实测更大时按实测）。
pub fn booked_mb(est_mb: i64, used_mb: i64) -> i64 {
    if used_mb > SMALL_MEM_MB {
        est_mb.max(used_mb)
    } else {
        est_mb.min(SMALL_MEM_MB)
    }
}

/// 可用内存至少要有这么多才试跑：试到的万一是本机见过的最大那种命令也装得下；历史还少时靠百分比兜底。
fn floor_mb(t: &Trial, sys: &SysSample) -> i64 {
    t.largest_mb.max(sys.mem_total_mb * MIN_AVAIL_PCT / 100)
}

/// 只被内存类资源挡着（自己缺，或排头预留），有空的试跑名额，账面放得下，可用内存够，压力没到 critical。
pub(super) fn may_run(it: &Item, miss: &BTreeSet<Kind>, l: &Ledger, cap: &Capacity, sys: &SysSample) -> bool {
    let Some(t) = &l.trial else { return false };
    it.trial
        && t.running < SLOTS
        && sys.pressure != Pressure::Critical
        && l.mem_acct_mb + SMALL_MEM_MB <= cap.mem_mb
        && sys.mem_avail_mb >= floor_mb(t, sys)
        && miss.iter().all(Kind::is_mem)
}

/// 刚放行一条：非小任务的执行计入没看清的。
pub(super) fn note_admitted(n: &Need, trial: &mut Option<Trial>) {
    if let Some(t) = trial {
        t.fresh += i64::from(!n.small && n.devices.is_empty() && n.accounts.is_empty());
    }
}

/// 前面有没看清的非小任务，放了这一条就兜不住它们比估计的大：先等（错开起步）。
/// 还缺别的资源（名额、磁盘）的不归这里管，照常报它真正在等什么。
pub(super) fn must_stagger(it: &Item, n: &Need, miss: &BTreeSet<Kind>, l: &Ledger, sys: &SysSample) -> bool {
    let Some(t) = &l.trial else { return false };
    let spare = sys.mem_avail_mb - l.mem_unused_mb - n.mem;
    miss.iter().all(Kind::is_mem) && t.fresh > 0 && !n.small && matches!(it.demand, Demand::Exec(_)) && spare < UNSEEN_MB * t.fresh
}
