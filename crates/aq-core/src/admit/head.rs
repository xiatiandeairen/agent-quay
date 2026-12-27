//! 排头：队列里第一个放不下的，它缺的资源只留给它；以及久等的执行怎么越过它单独放行。

use std::collections::BTreeSet;

use super::{mem_lacking, touches, Demand, Item, Kind, Ledger, Need, SysSample};
use crate::capacity::Capacity;

pub(super) struct Head {
    pub id: String,
    /// 只留给它的资源。
    pub keep: BTreeSet<Kind>,
    /// 久等的执行可以越过它单独放行：借用；点名的、磁盘不够的执行（等人清理，点一次不该让别人一直轮不到）。
    pub lets_pass: bool,
}

impl Head {
    /// 这一项放不下时该不该当排头；什么都不用留的不占位置，由下一个放不下的接手。
    pub fn of(it: &Item, miss: BTreeSet<Kind>) -> Option<Head> {
        let lets_pass = matches!(it.demand, Demand::Hold(_)) || (it.named && miss.contains(&Kind::DiskFull));
        let keep = keep_for(miss);
        (!keep.is_empty()).then(|| Head { id: it.id.clone(), keep, lets_pass })
    }
}

/// 放不下的这一项要留住什么。
/// 磁盘不留：写下去不会还，后来者等着也帮不了它。编译槽被占着时什么都不留：槽空出来之前给它再多内存它也开不了工，
/// 槽一空它仍排在同一个槽的最前面。
fn keep_for(miss: BTreeSet<Kind>) -> BTreeSet<Kind> {
    if miss.iter().any(|k| matches!(k, Kind::BuildSlot(_))) {
        return BTreeSet::new();
    }
    miss.into_iter().filter(|k| *k != Kind::DiskFull).collect()
}

/// 最早久等的那条执行（下一个该轮到的，不一定是排头）把自己的槽占住：不然同一个槽的小任务一直插队，轮到它时槽总是忙的。
/// 只给一条留，免得几个槽一起空着；在等槽的、等人清理磁盘的不留，占着也开不了工。返回这一轮留过没有。
pub(super) fn keep_slot(it: &Item, miss: &BTreeSet<Kind>, l: &mut Ledger) -> bool {
    let next = it.overdue && !miss.iter().any(|k| matches!(k, Kind::DiskFull | Kind::BuildSlot(_)));
    if next {
        l.slots.extend(it.slot.clone());
    }
    next
}

/// 点名的执行只在等内存或重任务名额，迟早轮得到：后面的不越过它单独放行，哪怕排头是能越过的借用。
pub(super) fn has_turn(it: &Item, miss: &BTreeSet<Kind>) -> bool {
    it.named && matches!(it.demand, Demand::Exec(_)) && miss.iter().all(|k| k.is_mem() || *k == Kind::Heavy)
}

/// 执行只被内存类资源挡着（自己缺，或排头的借用预留）、已久等、前面没有别的执行当排头、aq 里没有非小任务在跑：单独放行。
/// 死等的根源是外部占用和压力信号，aq 管不了；这一条只保证「资源最终够用的执行一定能轮到」，同时最多一条。
/// 排头是借用时也放：借用自己不单独放行（用户裁决 1A），可能一直等到别人还设备，后面的执行不该陪着等。
/// 但前面有借用在等内存时，要等 aq 里连着一个门槛的时间没有非小任务在跑：这时压力还在，就不是 aq 自己的任务留下的，
/// 陪着等也没用；不到这个时间就放，执行会一条接一条地越过借用，把压力一直拖住（2026-12-26 模拟）。
pub(super) fn goes_alone(it: &Item, miss: &BTreeSet<Kind>, l: &Ledger, head: Option<&Head>) -> bool {
    let past_holds = head.is_none_or(|h| h.lets_pass) && !(l.just_ended && l.hold_wants_mem);
    matches!(it.demand, Demand::Exec(_)) && it.overdue && l.big == 0 && past_holds && miss.iter().all(Kind::is_mem)
}

/// 小任务按常规规则（看压力、实际余量、排头预留）会不会被挡：只为在 aq.log 里记下通道起了作用。
pub(super) fn lane_helped(n: &Need, l: &Ledger, cap: &Capacity, sys: &SysSample, head: Option<&Head>) -> bool {
    let normal = Need { heavy: n.heavy, mem: n.mem, ..Need::default() };
    let mut miss = BTreeSet::new();
    mem_lacking(&normal, l, cap, sys, &mut miss);
    !miss.is_empty() || head.is_some_and(|h| touches(&normal, &h.keep))
}
