//! 资源评估：有实测按实测，否则按首次见到（轻任务、全机实测中位数）。

use crate::capacity::Limits;
use crate::model::Resources;

/// 一次已结束执行的实测（只取终态执行，见 CASE-EST-5）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub peak_mem_mb: i64,
    pub duration_s: i64,
    pub cpu_avg_cores: f64,
    /// 中断、撤销的记录不参与时长估计。
    pub usable_for_duration: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Measured,
    FirstSeen,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Measured => "measurements",
            Source::FirstSeen => "first seen (booked as light)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub res: Resources,
    pub est_s: i64,
    pub timeout_s: i64,
    pub source: Source,
}

impl Estimate {
    /// 有实测可依的预计时长；首次见到时是全机中位数，不代表这条命令，不写进账本（判小任务用，CASE-QUEUE-14）。
    pub fn known_est_s(&self) -> Option<i64> {
        (self.source != Source::FirstSeen).then_some(self.est_s)
    }
}

const HISTORY: usize = 20;
/// 平均占用不低于这么多核算重任务（估计与运行中纠正共用）。
pub const HEAVY_CORES: f64 = 2.0;
const DECAY: f64 = 0.8;

/// 加权分位数：按值排序后累计权重，第一个累计 ≥ q × 总权重的值。
pub fn weighted_quantile(pairs: &[(f64, f64)], q: f64) -> Option<f64> {
    let mut v: Vec<(f64, f64)> = pairs.iter().copied().filter(|(_, w)| *w > 0.0).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: f64 = v.iter().map(|p| p.1).sum();
    let mut acc = 0.0;
    for (x, w) in &v {
        acc += w;
        if acc >= q * total - 1e-9 {
            return Some(*x);
        }
    }
    v.last().map(|p| p.0)
}

/// 第 k 新（k 从 0 起）的权重 0.8^k。
fn weighted<F: Fn(&Sample) -> f64>(newest_first: &[Sample], f: F) -> Vec<(f64, f64)> {
    newest_first.iter().take(HISTORY).enumerate().map(|(k, s)| (f(s), DECAY.powi(k as i32))).collect()
}

/// 内存：1 次取峰值 × 1.2；≥ 2 次取加权 p90 × 1.1。
fn upper(newest_first: &[Sample], f: impl Fn(&Sample) -> f64) -> i64 {
    let vals: Vec<f64> = newest_first.iter().take(HISTORY).map(f).collect();
    upper_of(&vals)
}

fn upper_of(newest_first: &[f64]) -> i64 {
    let v = match newest_first {
        [] => 0.0,
        [x] => x * 1.2,
        _ => {
            let pairs: Vec<(f64, f64)> = newest_first.iter().enumerate().map(|(k, x)| (*x, DECAY.powi(k as i32))).collect();
            weighted_quantile(&pairs, 0.9).unwrap_or(0.0) * 1.1
        }
    };
    v.ceil() as i64
}

/// 加权后 ≥ 2 核的执行占总权重一半以上。
fn is_heavy(newest_first: &[Sample]) -> bool {
    let w = weighted(newest_first, |s| s.cpu_avg_cores);
    let total: f64 = w.iter().map(|p| p.1).sum();
    let heavy: f64 = w.iter().filter(|p| p.0 >= HEAVY_CORES).map(|p| p.1).sum();
    total > 0.0 && heavy > total / 2.0
}

/// 时长：加权中位数；排除中断、撤销和不到中位数 10% 的快速失败（CASE-EST-5）。
fn duration(newest_first: &[Sample]) -> Option<i64> {
    let usable: Vec<Sample> = newest_first.iter().take(HISTORY).copied().filter(|s| s.usable_for_duration).collect();
    let all = weighted(&usable, |s| s.duration_s as f64);
    let median = weighted_quantile(&all, 0.5)?;
    let kept: Vec<(f64, f64)> = all.into_iter().filter(|(d, _)| *d >= median * 0.1).collect();
    weighted_quantile(&kept, 0.5).map(|d| d.round() as i64)
}

pub fn timeout_for(est_s: i64, lim: &Limits) -> i64 {
    (est_s.saturating_mul(3)).clamp(lim.timeout_min_s, lim.timeout_max_s)
}

/// 有至少 1 次实测就用实测。
pub fn from_history(newest_first: &[Sample], lim: &Limits) -> Option<Estimate> {
    if newest_first.is_empty() {
        return None;
    }
    // 重任务：加权后多数次执行平均 ≥ 2 核。判轻实重（如增量为主的命令这次是全量）由运行中纠正兜住，
    // 见 cpu_watch；不取 p90，免得一次全量就让之后的增量编译都去排重任务名额（CASE-EST-10、CASE-EST-11）。
    let heavy = is_heavy(newest_first);
    let est_s = duration(newest_first).unwrap_or(lim.timeout_max_s / 3);
    Some(Estimate {
        res: Resources { heavy, mem_mb: upper(newest_first, |s| s.peak_mem_mb as f64).max(1) },
        est_s,
        timeout_s: timeout_for(est_s, lim),
        source: Source::Measured,
    })
}

/// 本机所有命令的实测（首次见到的命令用）。
#[derive(Debug, Clone, Default)]
pub struct MachineHistory {
    pub peaks_mb: Vec<i64>,
    pub durations_s: Vec<i64>,
}

fn quantile(v: &[i64], q: f64) -> Option<i64> {
    let pairs: Vec<(f64, f64)> = v.iter().map(|x| (*x as f64, 1.0)).collect();
    weighted_quantile(&pairs, q).map(|x| x as i64)
}

/// 本机还没有任何实测时，首次见到的命令按这么多内存记账。
pub const FIRST_SEEN_MEM_MB: i64 = 1024;
/// 首次见到时内存估计的下限。
const MIN_MEM_MB: i64 = 256;

/// 首次见到的命令：立即按轻任务放行（CASE-EST-13）。内存、时长取全机实测中位数，
/// 没有历史时内存 1G；超时取上限。判轻实重由运行中纠正兜住（CASE-EST-10），跑完一次之后按实测（CASE-EST-5）。
/// 之前是「AI 同步评估，失败退回保守默认（重任务、容量 1/4）」：实测首次多等 7–74 秒，AI 常把百 MB 级的命令估成 6–12G，
/// 高负载时一条 3 秒的测试因此排队 100 秒（agent-verify 实测 2026-11-17）。
pub fn first_seen(h: &MachineHistory, lim: &Limits) -> Estimate {
    let est_s = quantile(&h.durations_s, 0.5).unwrap_or(lim.timeout_max_s / 3).max(1);
    Estimate {
        res: Resources { heavy: false, mem_mb: quantile(&h.peaks_mb, 0.5).unwrap_or(FIRST_SEEN_MEM_MB).max(MIN_MEM_MB) },
        est_s,
        timeout_s: lim.timeout_max_s,
        source: Source::FirstSeen,
    }
}

#[cfg(test)]
mod tests;
