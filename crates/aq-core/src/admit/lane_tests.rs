//! 快命令通道（CASE-QUEUE-14）和久等的排头单独放行（CASE-QUEUE-15）。

use super::*;

fn cap() -> Capacity {
    Capacity::default()
}
fn sys() -> SysSample {
    SysSample { mem_total_mb: 36_000, mem_avail_mb: 30_000, disk_total_mb: 1_000_000, disk_free_mb: 500_000, ..SysSample::default() }
}
fn ex(id: &str, heavy: bool, mem: i64) -> Item {
    Item { id: id.into(), demand: Demand::Exec(Resources { heavy, mem_mb: mem }), small: false, overdue: false }
}
fn hold(id: &str, devices: Vec<DeviceType>) -> Item {
    let demand = Demand::Hold(HoldRequest { devices, accounts: vec![], exclude: vec![], specs: vec![], for_s: None });
    Item { id: id.into(), demand, small: false, overdue: false }
}
fn ids(r: &AdmitResult) -> Vec<&str> {
    r.admitted.iter().map(|a| a.id.as_str()).collect()
}
fn overdue(mut it: Item) -> Item {
    it.overdue = true;
    it
}
fn small_ex(id: &str, mem: i64) -> Item {
    Item { small: true, ..ex(id, false, mem) }
}

// CASE-QUEUE-15
#[test]
fn overdue_head_short_of_memory_goes_alone_when_only_small_tasks_run() {
    let s = SysSample { pressure: Pressure::Warn, ..sys() };
    let mut l = Ledger::default();
    l.add_exec(&Resources { heavy: false, mem_mb: 300 }, 300); // 只有小任务在跑，big 为 0
    let r = admit(&[overdue(ex("head", true, 10_000)), ex("next", true, 1_000)], l, &cap(), &s);
    assert_eq!(ids(&r), vec!["head"]);
    assert_eq!(r.admitted[0].via, Via::Alone);
    // 单独运行的这一条本身是非小任务，后面的不能再单独放行
    assert_eq!(r.waiting_for["next"], vec![Kind::MemPressure]);
}

// CASE-QUEUE-15
#[test]
fn head_not_overdue_or_big_task_running_keeps_waiting() {
    let s = SysSample { pressure: Pressure::Warn, ..sys() };
    let r = admit(&[ex("head", true, 10_000)], Ledger::default(), &cap(), &s);
    assert!(r.admitted.is_empty(), "等不满门槛不单独放行");
    let l = Ledger { big: 1, ..Ledger::default() };
    let r = admit(&[overdue(ex("head", true, 10_000))], l, &cap(), &s);
    assert!(r.admitted.is_empty(), "有非小任务在跑不单独放行");
}

// CASE-QUEUE-15
#[test]
fn alone_ignores_book_capacity_but_not_slots_or_disk() {
    // 超过容量（R3）：等满后单独放行
    let c = Capacity { mem_mb: 12_288, physical_mem_mb: 16_384, ..cap() };
    let r = admit(&[overdue(ex("big", true, 12_900))], Ledger::default(), &c, &sys());
    assert_eq!(ids(&r), vec!["big"]);
    // 还缺重任务名额、磁盘：不单独放行
    let l = Ledger { heavy: 2, ..Ledger::default() };
    assert!(admit(&[overdue(ex("h", true, 40_000))], l, &cap(), &sys()).admitted.is_empty());
    let low = SysSample { disk_free_mb: 1, pressure: Pressure::Warn, ..sys() };
    assert!(admit(&[overdue(ex("d", true, 1_000))], Ledger::default(), &cap(), &low).admitted.is_empty());
}

// CASE-QUEUE-15
#[test]
fn only_the_head_goes_alone_and_holds_never_do() {
    let s = SysSample { pressure: Pressure::Warn, ..sys() };
    let r = admit(&[ex("head", true, 1_000), overdue(ex("later", true, 1_000))], Ledger::default(), &cap(), &s);
    assert!(r.admitted.is_empty(), "排头之后的不单独放行");
    let h = Item { overdue: true, ..hold("h", vec![DeviceType::IosSim]) };
    assert!(admit(&[h], Ledger::default(), &cap(), &s).admitted.is_empty());
}

// CASE-QUEUE-15
#[test]
fn small_tasks_do_not_count_as_big() {
    // 同一轮先放行的小任务不挡单独放行；非小任务挡
    let r = admit(&[small_ex("s", 100), overdue(ex("head", true, 40_000))], Ledger::default(), &cap(), &sys());
    assert_eq!(ids(&r), vec!["s", "head"]);
    let r = admit(&[ex("b", false, 100), overdue(ex("head", true, 40_000))], Ledger::default(), &cap(), &sys());
    assert_eq!(ids(&r), vec!["b"]);
    assert!(small(&Resources { heavy: false, mem_mb: 1024 }, Some(60)));
    assert!(!small(&Resources { heavy: false, mem_mb: 1025 }, Some(60)));
    assert!(!small(&Resources { heavy: false, mem_mb: 100 }, Some(61)));
    assert!(!small(&Resources { heavy: true, mem_mb: 100 }, Some(5)));
    assert!(!small(&Resources { heavy: false, mem_mb: 100 }, None), "预计时长未知不算小");
}

// CASE-QUEUE-14
#[test]
fn small_task_skips_pressure_but_others_wait() {
    let s = SysSample { pressure: Pressure::Warn, ..sys() };
    let r = admit(&[small_ex("lint", 300), ex("build", false, 3_000)], Ledger::default(), &cap(), &s);
    assert_eq!(ids(&r), vec!["lint"]);
    assert_eq!(r.admitted[0].via, Via::Lane);
    assert_eq!(r.waiting_for["build"], vec![Kind::MemPressure]);
}

// CASE-QUEUE-14
#[test]
fn small_task_not_held_by_head_reservation_or_actual_room() {
    let items = vec![ex("head", false, 29_000), small_ex("s", 300), ex("m", false, 100)];
    let r = admit(&items, Ledger::default(), &cap(), &sys());
    assert_eq!(ids(&r), vec!["s"], "小任务不受排头的内存预留约束，非小的照旧");
    assert_eq!(r.blocked_by.get("m").map(String::as_str), Some("head"));
    let low = SysSample { mem_avail_mb: 200, ..sys() };
    let r = admit(&[small_ex("s", 300), ex("m", false, 100)], Ledger::default(), &cap(), &low);
    assert_eq!(ids(&r), vec!["s"], "实际余量不足：小任务照常，非小的等");
}

// CASE-QUEUE-14
#[test]
fn small_task_still_bounded_by_book_capacity() {
    let l = Ledger { mem_acct_mb: Capacity::default().mem_mb - 100, ..Ledger::default() };
    let r = admit(&[small_ex("s", 300)], l, &cap(), &sys());
    assert_eq!(r.waiting_for["s"], vec![Kind::Mem]);
    let r = admit(&[small_ex("s", 50)], Ledger::default(), &cap(), &sys());
    assert_eq!(r.admitted[0].via, Via::Normal, "常规规则也放得下时不记通道");
}
