//! 用户点名排到最前（aq first）时的放行先后。

use super::tests::{ex, hold, probes};
use super::*;
use crate::model::{DeviceType, Resources};

/// 排队的重任务：内存够不够由 mem_mb 定。
fn queued(id: &str, at: i64, mem_mb: i64, first_at: Option<i64>) -> ExecView {
    ExecView { res: Some(Resources { heavy: true, mem_mb }), first_at, ..ex(id, ExecStatus::Queued, at) }
}

fn admitted(s: &Snapshot, p: &Probes, cap: &Capacity) -> Vec<String> {
    plan(s, p, cap, &Limits::default()).admit.admitted.into_iter().map(|a| a.id).collect()
}

#[test]
fn av_first_named_takes_the_next_slot_within_capacity() {
    let cap = Capacity { heavy_slots: 1, ..Capacity::default() };
    let s = Snapshot {
        execs: vec![queued("a", 1, 100, None), queued("b", 2, 100, Some(9)), queued("c", 3, 100, Some(8))],
        ..Snapshot::default()
    };
    assert_eq!(admitted(&s, &probes(), &cap), ["b"], "点名的先走，名额还是只有一个");
}

#[test]
fn av_first_named_blocks_only_who_needs_the_same() {
    let cap = Capacity { mem_mb: 1000, ..Capacity::default() };
    let mut phone = hold("h", HoldStatus::Waiting, vec![DeviceType::Browser]);
    phone.request.devices = vec![];
    let run = ExecView { res: Some(Resources { heavy: true, mem_mb: 900 }), ..ex("r", ExecStatus::Running, 0) };
    let s =
        Snapshot { execs: vec![run, queued("big", 5, 500, Some(9)), queued("a", 1, 100, None)], holds: vec![phone], ..Snapshot::default() };
    assert_eq!(admitted(&s, &probes(), &cap), ["h"], "只要账号的借用不等内存，照常拿到；要内存的排在点名的后面");
}

#[test]
fn av_first_everyone_still_gets_a_turn_under_pressure() {
    let lim = Limits::default();
    let mut p = probes();
    p.sys.pressure = crate::admit::Pressure::Critical;
    let mut s = Snapshot {
        now_ms: lim.alone_after_ms + 2,
        execs: vec![queued("old", 1, 2000, None), queued("named", lim.alone_after_ms, 2000, Some(9))],
        ..Snapshot::default()
    };
    let cap = Capacity::default();
    assert!(admitted(&s, &p, &cap).is_empty(), "点名的不因为插队就免等门槛");
    s.now_ms = 2 * lim.alone_after_ms;
    assert_eq!(admitted(&s, &p, &cap), ["named"], "等满门槛单独放行，一次一条");
    s.execs.pop();
    assert_eq!(admitted(&s, &p, &cap), ["old"], "点名的走了，轮到等得最久的");
}

#[test]
fn av_first_a_named_hold_does_not_keep_the_overdue_from_its_turn() {
    let lim = Limits::default();
    let mut p = probes();
    p.sys.pressure = crate::admit::Pressure::Critical;
    let sim = |id: &str, first_at| HoldView { first_at, requested_at: 5, ..hold(id, HoldStatus::Waiting, vec![DeviceType::IosSim]) };
    let mut s = Snapshot {
        now_ms: 2 * lim.alone_after_ms,
        execs: vec![queued("old", 1, 2000, None), queued("next", 2, 2000, None)],
        holds: vec![sim("h", Some(9))],
        ..Snapshot::default()
    };
    let cap = Capacity::default();
    assert_eq!(admitted(&s, &p, &cap), ["old"], "点名的借用不能单独放行，也不挡久等的；同时仍只有一条");
    // 借用后面还点名了一条执行：它等内存迟早轮得到，久等的不越过它
    s.execs.push(queued("named", lim.alone_after_ms + 1, 2000, Some(8)));
    assert!(admitted(&s, &p, &cap).is_empty());
    // 点名的执行卡在磁盘上：要等人清理，不挡久等的（久等的是轻任务，不受磁盘底线管）
    s.holds.clear();
    p.sys.disk_free_mb = 0;
    s.execs[0].res = Some(Resources { heavy: false, mem_mb: 2000 });
    assert_eq!(admitted(&s, &p, &cap), ["old"]);
}
