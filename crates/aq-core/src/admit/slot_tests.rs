//! 同一个编译槽同时只放一条；等槽的不占名额、不记内存，也不挡后面的。

use super::*;

fn cap() -> Capacity {
    Capacity { heavy_slots: 2, mem_mb: 27_000, physical_mem_mb: 36_000, ..Capacity::default() }
}
fn sys() -> SysSample {
    SysSample { mem_total_mb: 36_000, mem_avail_mb: 30_000, disk_total_mb: 1_000_000, disk_free_mb: 500_000, ..SysSample::default() }
}
/// 重任务的编译，要用编译槽 `slot`。
fn build(id: &str, slot: &str, mem_mb: i64) -> Item {
    let demand = Demand::Exec(Resources { heavy: true, mem_mb });
    Item { id: id.into(), demand, small: false, trial: false, overdue: false, slot: Some(slot.into()), named: false }
}
fn small_build(id: &str, slot: &str) -> Item {
    Item { small: true, demand: Demand::Exec(Resources { heavy: false, mem_mb: 100 }), ..build(id, slot, 0) }
}
/// 正有一条编译占着槽 `slot`。
fn running(slot: &str) -> Ledger {
    let mut l = Ledger { big: 1, slots: HashSet::from([slot.to_string()]), ..Ledger::default() };
    l.add_exec(&Resources { heavy: true, mem_mb: 8_000 }, 8_000);
    l
}
fn ids(r: &AdmitResult) -> Vec<&str> {
    r.admitted.iter().map(|a| a.id.as_str()).collect()
}
fn slot(s: &str) -> Kind {
    Kind::BuildSlot(s.into())
}

#[test]
fn waiting_for_the_slot_leaves_the_heavy_slot_to_other_projects() {
    let r = admit(&[build("ios2", "ios", 8_000), build("rust", "rust", 8_000)], running("ios"), &cap(), &sys());
    assert_eq!(ids(&r), ["rust"], "同项目的等槽，名额给别的项目");
    assert_eq!(r.waiting_for["ios2"], [slot("ios")]);
    assert!(r.blocked_by.is_empty());
}

#[test]
fn two_builds_of_one_project_start_one_at_a_time_in_order() {
    let q = [build("a", "ios", 5_000), build("b", "ios", 5_000), small_build("c", "ios")];
    let r = admit(&q, Ledger::default(), &cap(), &sys());
    assert_eq!(ids(&r), ["a"]);
    assert_eq!((&r.waiting_for["b"], &r.waiting_for["c"]), (&vec![slot("ios")], &vec![slot("ios")]));
}

#[test]
fn waiting_for_the_slot_reserves_nothing_even_when_memory_is_short_too() {
    // a 缺槽也缺内存：槽空之前给它内存没用，不让它挡着放得下的 b
    let r = admit(&[build("a", "ios", 25_000), build("b", "rust", 8_000)], running("ios"), &cap(), &sys());
    assert_eq!(ids(&r), ["b"]);
    assert_eq!(r.waiting_for["a"], [Kind::Mem, slot("ios")]);
}

#[test]
fn an_overdue_head_keeps_its_slot_from_small_builds() {
    // 排头缺内存、槽空着：等满门槛后，同一个槽的小任务不再插队占槽
    let mut l = Ledger { big: 1, ..Ledger::default() };
    l.add_exec(&Resources { heavy: false, mem_mb: 20_000 }, 20_000);
    let q = |overdue| [Item { overdue, ..build("head", "ios", 10_000) }, small_build("s", "ios"), small_build("other", "rust")];
    assert_eq!(ids(&admit(&q(false), l.clone(), &cap(), &sys())), ["s", "other"]);
    let r = admit(&q(true), l, &cap(), &sys());
    assert_eq!(ids(&r), ["other"]);
    assert_eq!(r.waiting_for["s"], [slot("ios")]);
}

#[test]
fn an_overdue_build_behind_a_waiting_hold_keeps_its_slot_too() {
    // 排头是等内存的借用，后面久等的编译留不住内存，但同一个槽的小任务不能一直插它的队
    let l = Ledger { big: 1, ..Ledger::default() };
    let tight = SysSample { pressure: Pressure::Warn, ..sys() };
    let req = HoldRequest { devices: vec![DeviceType::IosSim], accounts: vec![], exclude: vec![], specs: vec![], for_s: None };
    let q = |overdue| {
        let h = Item { id: "h".into(), demand: Demand::Hold(req.clone()), slot: None, named: false, ..build("h", "", 0) };
        [h, Item { overdue, ..build("e", "ios", 6_000) }, small_build("s", "ios"), small_build("other", "rust")]
    };
    assert_eq!(ids(&admit(&q(false), l.clone(), &cap(), &tight)), ["s", "other"]);
    assert_eq!(ids(&admit(&q(true), l.clone(), &cap(), &tight)), ["other"]);
    // 只给最早久等的那条留：后面的也留的话，几个槽一起空着等
    let [h, e, s, other] = q(true);
    let first = Item { overdue: true, ..build("first", "web", 6_000) };
    assert_eq!(ids(&admit(&[h, first, e, s, other, small_build("w", "web")], l, &cap(), &tight)), ["s", "other"]);
}

#[test]
fn an_overdue_build_waiting_for_its_slot_does_not_go_alone() {
    let l = Ledger { slots: HashSet::from(["ios".to_string()]), ..Ledger::default() };
    let tight = SysSample { pressure: Pressure::Warn, ..sys() };
    let q = [Item { overdue: true, ..build("a", "ios", 5_000) }, Item { overdue: true, ..build("b", "rust", 5_000) }];
    assert_eq!(ids(&admit(&q, l, &cap(), &tight)), ["b"], "a 等槽；b 只缺内存，不陪着等");
}
