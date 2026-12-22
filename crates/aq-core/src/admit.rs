//! 放行：资源记账 + 模拟器台数上限 + 内存压力闸门 + 模拟器冷启动串行 + 磁盘底线 + 先来先服务 + 排头保留
//! + 久等的排头单独放行。

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::capacity::Capacity;
use crate::model::{DeviceType, HoldRequest, Resources};

mod kind;
mod sys;
pub mod trial;
pub use kind::Kind;
pub use sys::{Pressure, SysSample};
use trial::Trial;

/// 冷启动要串行的设备：iOS 模拟器、Android 实例（建一台要 30 秒以上、占满 CPU 和磁盘）。浏览器会话 2 秒内起来，不算。
pub fn cold_boot(t: DeviceType) -> bool {
    matches!(t, DeviceType::IosSim | DeviceType::AndroidEmu)
}

/// 一个排队项要的东西。
#[derive(Debug, Clone, PartialEq)]
pub enum Demand {
    Exec(Resources),
    Hold(HoldRequest),
}

/// 当前占用（已放行的执行、已分配的借用）。
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    pub heavy: i64,
    pub mem_acct_mb: i64,
    /// Σ max(0, 记账 − 实际)：已记账但还没用上的内存，实际余量要先扣掉。
    pub mem_unused_mb: i64,
    pub devices: HashSet<String>,
    pub accounts: HashSet<String>,
    /// 已分配、还在创建的 iOS 模拟器和 Android 实例台数。
    pub creating: i64,
    /// 已分配的 iOS 模拟器和 Android 实例台数（含创建中、已归还还没删完的）。
    pub sims: i64,
    /// 运行中的非小任务条数（见 [`small`]）：为 0 时久等的排头才能单独放行。
    pub big: i64,
    /// 试跑用的账；None 是开关关着。
    pub trial: Option<Trial>,
}

impl Ledger {
    pub fn add_exec(&mut self, r: &Resources, used_mem_mb: i64) {
        self.heavy += i64::from(r.heavy);
        self.mem_acct_mb += r.mem_mb;
        self.mem_unused_mb += (r.mem_mb - used_mem_mb).max(0);
    }
    /// 虚拟设备按记账内存（实测或配置）记账；已建好的视为已用满，创建中的视为还没用，并计入冷启动台数。
    pub fn add_sim(&mut self, t: DeviceType, mem_mb: i64, created: bool) {
        self.mem_acct_mb += mem_mb;
        self.sims += i64::from(cold_boot(t));
        if !created {
            self.mem_unused_mb += mem_mb;
            self.creating += i64::from(cold_boot(t));
        }
    }
}

/// 小任务的记账内存上限。1G 是假设：模拟里 16G 机器在这组值下饿死、卡死都是 0；按上线后 aq.log 复核。
pub const SMALL_MEM_MB: i64 = 1024;
/// 小任务的预计时长上限（秒），与上一条同为假设。
pub const SMALL_EST_S: i64 = 60;

/// 小任务：记账 ≤ 1G、预计 ≤ 60 秒、不是重任务。预计时长未知（首次见到前的旧记录）不算小。
pub fn small(r: &Resources, est_s: Option<i64>) -> bool {
    !r.heavy && r.mem_mb <= SMALL_MEM_MB && est_s.is_some_and(|s| s <= SMALL_EST_S)
}

/// 这次放行走的是哪条路。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Via {
    #[default]
    Normal,
    /// 小任务走快命令通道，且按常规规则这一刻放不进（被压力、实际余量或排头预留挡着）。
    Lane,
    /// 排头等内存已久、aq 里没有别的非小任务：单独放行，不看内存。
    Alone,
    /// 被内存挡着，占一个试跑名额先跑起来，按实际占用记账（见 [`trial`]）。
    Trial,
}

/// 一次放行的结果：真机分到哪几台（按请求顺序，模拟器为 None）。
#[derive(Debug, Clone, PartialEq)]
pub struct Admission {
    pub id: String,
    pub devices: Vec<(DeviceType, Option<String>)>,
    pub via: Via,
}

#[derive(Debug)]
pub struct Item {
    pub id: String,
    pub demand: Demand,
    /// 执行是小任务（见 [`small`]）。借用恒为 false。
    pub small: bool,
    /// 执行可以试跑（见 [`trial::eligible`]）。借用恒为 false。
    pub trial: bool,
    /// 执行已排队超过单独放行的门槛（`Limits::alone_after_ms`）。借用恒为 false。
    pub overdue: bool,
}

struct Need {
    heavy: bool,
    mem: i64,
    devices: Vec<DeviceType>,
    /// 与 devices 一一对应：真机指定了借哪一台时为 Some。
    ids: Vec<Option<String>>,
    accounts: Vec<String>,
    exclude: Vec<String>,
    small: bool,
}

fn need_of(d: &Demand, cap: &Capacity) -> Need {
    match d {
        Demand::Exec(r) => {
            Need { heavy: r.heavy, mem: r.mem_mb, devices: vec![], ids: vec![], accounts: vec![], exclude: vec![], small: false }
        }
        Demand::Hold(h) => Need {
            small: false,
            heavy: false,
            mem: h.devices.iter().map(|t| cap.sim_mem_mb(*t)).sum(),
            devices: h.devices.clone(),
            ids: (0..h.devices.len()).map(|i| h.spec(i).id).collect(),
            accounts: h.accounts.clone(),
            exclude: h.exclude.clone(),
        },
    }
}

/// 可放行内存 = min(账面余量, 实际余量 − 已记账未用上的部分)。
fn mem_room(l: &Ledger, cap: &Capacity, sys: &SysSample) -> i64 {
    let book = cap.mem_mb - l.mem_acct_mb;
    let actual = sys.mem_avail_mb - l.mem_unused_mb;
    book.min(actual)
}

/// 低于磁盘底线时要挡的：重任务（编译一次可写十几 G）和新建 iOS 模拟器、Android 实例。
/// 轻任务、真机、浏览器会话写得少，照常放行，免得小任务陪着等人清理磁盘（2026-11-18 曾等 14、30 分钟）。
fn writes_much(n: &Need) -> bool {
    n.heavy || n.devices.iter().any(|t| cold_boot(*t))
}

/// 给每台真机挑一台：指定了 id 的先占那一台，其余按配置顺序挑空闲的（按请求顺序返回，虚拟设备为 None）。
/// 指定的那台被借着记 DeviceId，没指定的挑不到记 Device。
fn pick_real(n: &Need, l: &Ledger, cap: &Capacity, miss: &mut BTreeSet<Kind>) -> Vec<Option<String>> {
    let mut picked: Vec<Option<String>> = vec![None; n.devices.len()];
    let mut taken: HashSet<String> = HashSet::new();
    let free = |d: &String, taken: &HashSet<String>| !l.devices.contains(d) && !taken.contains(d) && !n.exclude.contains(d);
    let named = |i: usize| n.ids.get(i).cloned().flatten();
    for (i, _) in n.devices.iter().enumerate().filter(|(_, t)| !t.is_virtual()) {
        let Some(d) = named(i) else { continue };
        if free(&d, &taken) {
            taken.insert(d.clone());
            picked[i] = Some(d);
        } else {
            miss.insert(Kind::DeviceId(d));
        }
    }
    for (i, t) in n.devices.iter().enumerate().filter(|(i, t)| !t.is_virtual() && named(*i).is_none()) {
        match cap.real_devices(*t).iter().find(|d| free(d, &taken)) {
            Some(d) => {
                taken.insert(d.clone());
                picked[i] = Some(d.clone());
            }
            None => {
                miss.insert(Kind::Device(*t));
            }
        }
    }
    picked
}

/// 内存类缺口。小任务走快命令通道：只看账面余量，不看实际余量和压力信号——
/// 它们合计也不过几 G，陪大编译等压力回落是最常见的白等（2026-12 模拟：快命令等待超过 60 秒 62 → 40 条）。
fn mem_lacking(n: &Need, l: &Ledger, cap: &Capacity, sys: &SysSample, miss: &mut BTreeSet<Kind>) {
    if n.mem <= 0 {
        return;
    }
    let room = if n.small { cap.mem_mb - l.mem_acct_mb } else { mem_room(l, cap, sys) };
    if n.mem > room {
        miss.insert(Kind::Mem);
    }
    if !n.small && sys.mem_tight() {
        miss.insert(Kind::MemPressure);
    }
}

/// 返回缺的资源类；为空表示放得下。真机按配置顺序挑空闲的。
fn lacking(n: &Need, l: &Ledger, cap: &Capacity, sys: &SysSample) -> (BTreeSet<Kind>, Vec<Option<String>>) {
    let mut miss = BTreeSet::new();
    if n.heavy && l.heavy >= cap.heavy_slots {
        miss.insert(Kind::Heavy);
    }
    mem_lacking(n, l, cap, sys, &mut miss);
    let cold = n.devices.iter().filter(|t| cold_boot(**t)).count() as i64;
    if cold > 0 && l.creating > 0 {
        miss.insert(Kind::ColdStart);
    }
    if cold > 0 && l.sims + cold > cap.sim_slots {
        miss.insert(Kind::SimSlots);
    }
    if writes_much(n) && sys.disk_free_mb < cap.disk_floor_mb {
        miss.insert(Kind::DiskFull);
    }
    let picked = pick_real(n, l, cap, &mut miss);
    for a in &n.accounts {
        if l.accounts.contains(a) {
            miss.insert(Kind::Account(a.clone()));
        }
    }
    (miss, picked)
}

/// 后来者要不要排头留着的资源。小任务不受排头的内存预留约束。
fn touches(n: &Need, reserved: &BTreeSet<Kind>) -> bool {
    reserved.iter().any(|k| match k {
        Kind::Heavy => n.heavy,
        Kind::Mem | Kind::MemPressure => n.mem > 0 && !n.small,
        Kind::ColdStart | Kind::SimSlots => n.devices.iter().any(|t| cold_boot(*t)),
        Kind::DiskFull => false,
        Kind::Device(t) => n.devices.contains(t),
        Kind::DeviceId(d) => n.ids.iter().flatten().any(|x| x == d),
        Kind::Account(a) => n.accounts.contains(a),
    })
}

fn commit(n: &Need, picked: &[Option<String>], l: &mut Ledger, cap: &Capacity) {
    l.heavy += i64::from(n.heavy);
    l.big += i64::from(!n.small && n.devices.is_empty());
    trial::note_admitted(n, &mut l.trial);
    for (t, d) in n.devices.iter().zip(picked) {
        if let Some(d) = d {
            l.devices.insert(d.clone());
        } else if t.is_virtual() {
            l.add_sim(*t, cap.sim_mem_mb(*t), false);
        }
    }
    if n.devices.is_empty() {
        l.mem_acct_mb += n.mem;
        l.mem_unused_mb += n.mem;
    }
    for a in &n.accounts {
        l.accounts.insert(a.clone());
    }
}

/// 磁盘低于底线时的账：此刻剩余、保留底线（MB）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskGap {
    pub free_mb: i64,
    pub floor_mb: i64,
}

impl DiskGap {
    /// 还差多少才回到底线。
    pub fn short_mb(&self) -> i64 {
        self.floor_mb - self.free_mb
    }
}

/// 放行结果：谁能放行，每个没放行的项在等什么；只因排头预留而没放行的项被谁挡住；因磁盘底线没放行的项差多少。
#[derive(Debug, Clone, Default)]
pub struct AdmitResult {
    pub admitted: Vec<Admission>,
    pub waiting_for: HashMap<String, Vec<Kind>>,
    /// 自己放得下、只因排头预留没放行：项 → 排头。
    pub blocked_by: HashMap<String, String>,
    pub disk_full: HashMap<String, DiskGap>,
}

/// 小任务按常规规则（看压力、实际余量、排头预留）会不会被挡：只为在 aq.log 里记下通道起了作用。
fn lane_helped(n: &Need, l: &Ledger, cap: &Capacity, sys: &SysSample, reserved: Option<&(String, BTreeSet<Kind>)>) -> bool {
    let normal = Need { heavy: n.heavy, mem: n.mem, devices: vec![], ids: vec![], accounts: vec![], exclude: vec![], small: false };
    let mut miss = BTreeSet::new();
    mem_lacking(&normal, l, cap, sys, &mut miss);
    !miss.is_empty() || reserved.is_some_and(|(_, r)| touches(&normal, r))
}

/// 排头只缺内存类资源（账面、实际余量、压力）、已久等、aq 里没有非小任务在跑：单独放行。
/// 排头死等的根源是外部占用和压力信号，aq 管不了；这一条只保证「资源最终够用的请求一定能轮到」，同时最多一条。
fn goes_alone(it: &Item, miss: &BTreeSet<Kind>, l: &Ledger) -> bool {
    matches!(it.demand, Demand::Exec(_))
        && it.overdue
        && l.big == 0
        && !miss.is_empty()
        && miss.iter().all(|k| matches!(k, Kind::Mem | Kind::MemPressure))
}

fn admit_one(out: &mut AdmitResult, l: &mut Ledger, cap: &Capacity, it: &Item, n: &Need, picked: Vec<Option<String>>, via: Via) {
    commit(n, &picked, l, cap);
    let devices = n.devices.iter().copied().zip(picked).collect();
    out.admitted.push(Admission { id: it.id.clone(), devices, via });
}

/// 按到达顺序过一遍队列。`items` 必须已按到达时间排好。
/// 第一个放不下的是排头：它缺的资源只留给它。磁盘底线（disk_full）不预留——
/// 磁盘写下去不会还，后来者等着也帮不了排头；排头只缺这一样时不占排头位置，由下一个放不下的接手。
pub fn admit(items: &[Item], mut l: Ledger, cap: &Capacity, sys: &SysSample) -> AdmitResult {
    let mut out = AdmitResult::default();
    let mut reserved: Option<(String, BTreeSet<Kind>)> = None;
    // 这一轮不再试跑：前面有只缺内存、已等满单独放行门槛的（一直有试跑在跑，它就等不到），或已有一条单独放行
    let mut no_trials = false;
    for it in items {
        let mut n = need_of(&it.demand, cap);
        n.small = it.small;
        let (miss, picked) = lacking(&n, &l, cap, sys);
        if trial::must_stagger(it, &n, &miss, &l, sys) {
            // 照常占排头，不然后面小一点的命令一直插队
            no_trials |= it.overdue;
            reserved.get_or_insert_with(|| (it.id.clone(), BTreeSet::from([Kind::Mem])));
            out.waiting_for.insert(it.id.clone(), vec![Kind::Mem]);
            continue;
        }
        let head_blocks = reserved.as_ref().filter(|(_, r)| touches(&n, r));
        if miss.is_empty() && head_blocks.is_none() {
            let via = if n.small && lane_helped(&n, &l, cap, sys, reserved.as_ref()) { Via::Lane } else { Via::Normal };
            admit_one(&mut out, &mut l, cap, it, &n, picked, via);
            continue;
        }
        if !no_trials && trial::may_run(it, &miss, &l, cap, sys) {
            n.mem = trial::booked_mb(n.mem, 0);
            if let Some(t) = &mut l.trial {
                t.running += 1;
            }
            admit_one(&mut out, &mut l, cap, it, &n, picked, Via::Trial);
            continue;
        }
        if reserved.is_none() && goes_alone(it, &miss, &l) {
            no_trials = true;
            admit_one(&mut out, &mut l, cap, it, &n, picked, Via::Alone);
            continue;
        }
        no_trials |= it.overdue && !miss.is_empty() && miss.iter().all(Kind::is_mem);
        if miss.contains(&Kind::DiskFull) {
            out.disk_full.insert(it.id.clone(), DiskGap { free_mb: sys.disk_free_mb, floor_mb: cap.disk_floor_mb });
        }
        // 自己不缺：只能是被排头挡住，报排头占着的、这一项也要的那几类
        let why: Vec<Kind> = match head_blocks {
            Some((head, r)) if miss.is_empty() => {
                out.blocked_by.insert(it.id.clone(), head.clone());
                r.iter().filter(|k| touches(&n, &BTreeSet::from([(*k).clone()]))).cloned().collect()
            }
            _ => miss.iter().cloned().collect(),
        };
        if reserved.is_none() {
            let keep: BTreeSet<Kind> = miss.into_iter().filter(|k| *k != Kind::DiskFull).collect();
            if !keep.is_empty() {
                reserved = Some((it.id.clone(), keep));
            }
        }
        out.waiting_for.insert(it.id.clone(), why);
    }
    out
}

/// 永远满足不了的需求 → rejected unschedulable。
/// 执行只在超过物理内存时拒绝：超过 aq 容量（默认物理内存的 3/4）的排队，等满门槛后单独放行。
/// 借用没有单独放行，仍按容量判。真机比清单多、模拟器比台数上限多也拒绝。
pub fn unschedulable(d: &Demand, cap: &Capacity) -> Option<String> {
    let n = need_of(d, cap);
    let (limit, what) = match d {
        // 配置的 mem 比物理内存还大时按配置判
        Demand::Exec(_) if cap.physical_mem_mb > cap.mem_mb => (cap.physical_mem_mb, "the machine's physical memory"),
        _ => (cap.mem_mb, "the machine capacity"),
    };
    if n.mem > limit {
        return Some(format!("needs {}MB memory, more than {what} {limit}MB", n.mem));
    }
    let cold = n.devices.iter().filter(|t| cold_boot(**t)).count() as i64;
    if cold > cap.sim_slots {
        return Some(format!("needs {cold} simulators, more than the limit {}", cap.sim_slots));
    }
    if n.heavy && cap.heavy_slots < 1 {
        return Some("heavy slots are 0".into());
    }
    for t in DeviceType::ALL.iter().filter(|t| !t.is_virtual()) {
        let want = n.devices.iter().filter(|x| *x == t).count();
        let have = cap.real_devices(*t).len();
        if want > have {
            return Some(format!("needs {want} {t}, only {have} declared"));
        }
    }
    None
}

#[cfg(test)]
mod invariant_tests;
#[cfg(test)]
mod lane_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod trial_tests;
