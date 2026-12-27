//! 久等的执行前面只有借用在等时，也能单独放行（借用自己不单独放行，用户裁决 1A）。

use super::*;

fn cap() -> Capacity {
    Capacity { heavy_slots: 2, mem_mb: 27_000, physical_mem_mb: 36_000, sim_slots: 4, ..Capacity::default() }
}
/// 系统报内存压力，磁盘够。
fn tight() -> SysSample {
    SysSample {
        mem_total_mb: 36_000,
        mem_avail_mb: 14_000,
        disk_total_mb: 1_000_000,
        disk_free_mb: 500_000,
        pressure: Pressure::Warn,
        ..SysSample::default()
    }
}
fn ex(id: &str, mem_mb: i64, overdue: bool) -> Item {
    Item {
        id: id.into(),
        demand: Demand::Exec(Resources { heavy: false, mem_mb }),
        small: false,
        trial: false,
        overdue,
        slot: None,
        named: false,
    }
}
fn hold(id: &str, devices: Vec<DeviceType>) -> Item {
    let req = HoldRequest { devices, accounts: vec![], exclude: vec![], specs: vec![], for_s: None };
    Item { id: id.into(), demand: Demand::Hold(req), small: false, trial: false, overdue: false, slot: None, named: false }
}
fn ids(r: &AdmitResult) -> Vec<&str> {
    r.admitted.iter().map(|a| a.id.as_str()).collect()
}

#[test]
fn overdue_exec_goes_alone_past_holds_waiting_for_memory() {
    let items = [hold("h1", vec![DeviceType::IosSim]), hold("h2", vec![DeviceType::IosSim]), ex("e1", 5_000, true), ex("e2", 5_000, true)];
    let r = admit(&items, Ledger::default(), &cap(), &tight());
    assert_eq!(ids(&r), ["e1"], "只放最早的一条，借用照旧等：{:?}", r.waiting_for);
    assert_eq!(r.admitted[0].via, Via::Alone);
}

#[test]
fn overdue_exec_goes_alone_past_a_hold_waiting_for_something_else() {
    let l = Ledger { sims: 4, ..Ledger::default() };
    let r = admit(&[hold("h", vec![DeviceType::IosSim]), ex("e", 5_000, true)], l, &cap(), &tight());
    assert_eq!(ids(&r), ["e"], "排头的借用等的是台数，执行只缺内存：{:?}", r.waiting_for);
}

#[test]
fn overdue_exec_that_fits_is_not_kept_waiting_by_a_holds_reservation() {
    // 账面还剩 5G：两台模拟器（6G）放不下，执行（4G）放得下，只是被借用的预留挡着
    let l = Ledger { mem_acct_mb: 22_000, sims: 2, ..Ledger::default() };
    let sys = SysSample { pressure: Pressure::Normal, mem_avail_mb: 30_000, ..tight() };
    let queue = |overdue| [hold("h", vec![DeviceType::IosSim; 2]), ex("e", 4_000, overdue)];
    assert_eq!(ids(&admit(&queue(false), l.clone(), &cap(), &sys)), [""; 0], "没等满：留给排头");
    assert_eq!(ids(&admit(&queue(true), l, &cap(), &sys)), ["e"]);
}

#[test]
fn past_a_hold_the_other_conditions_still_apply() {
    let sys = tight();
    let q = |overdue| [hold("h", vec![DeviceType::IosSim]), ex("e", 5_000, overdue)];
    assert!(admit(&q(false), Ledger::default(), &cap(), &sys).admitted.is_empty(), "没等满门槛");
    let busy = Ledger { big: 1, ..Ledger::default() };
    assert!(admit(&q(true), busy, &cap(), &sys).admitted.is_empty(), "aq 里还有别的非小任务");
    let behind_exec = [ex("first", 5_000, false), ex("e", 5_000, true)];
    assert!(admit(&behind_exec, Ledger::default(), &cap(), &sys).admitted.is_empty(), "前面等着的是执行：照旧等它");
}

#[test]
fn a_hold_waiting_for_memory_gets_the_first_go_after_a_big_command_ends() {
    // 上一条大任务留下的压力要过一会儿才回落：马上又放一条的话，借用会被一条接一条地越过
    let just_ended = || Ledger { just_ended: true, ..Ledger::default() };
    let q = [hold("h", vec![DeviceType::IosSim]), ex("e", 5_000, true)];
    assert!(admit(&q, just_ended(), &cap(), &tight()).admitted.is_empty());
    assert_eq!(ids(&admit(&q, Ledger::default(), &cap(), &tight())), ["e"], "过了这一会儿压力还在，就不再等它");
    let mut acct = hold("acct", vec![]);
    acct.demand = Demand::Hold(HoldRequest { accounts: vec!["a".into()], ..HoldRequest::default() });
    let l = Ledger { accounts: HashSet::from(["a".to_string()]), ..just_ended() };
    let q3 = [acct, hold("h", vec![DeviceType::IosSim]), ex("e", 5_000, true)];
    assert!(admit(&q3, l, &cap(), &tight()).admitted.is_empty(), "等内存的借用不是排头也一样");
    let l = Ledger { sims: 4, ..just_ended() };
    let calm = SysSample { pressure: Pressure::Normal, mem_avail_mb: 30_000, ..tight() };
    assert_eq!(
        ids(&admit(&[hold("h", vec![DeviceType::IosSim]), ex("e", 28_000, true)], l, &cap(), &calm)),
        ["e"],
        "借用等的不是内存，等压力回落帮不了它"
    );
    assert_eq!(ids(&admit(&[ex("e", 5_000, true)], just_ended(), &cap(), &tight())), ["e"], "前面没有借用：照旧");
}
