//! 试跑和错开起步（开关打开）。

use proptest::prelude::*;

use super::*;

fn cap() -> Capacity {
    Capacity { heavy_slots: 2, mem_mb: 27_000, physical_mem_mb: 36_000, ..Capacity::default() }
}
fn sys(avail: i64) -> SysSample {
    SysSample { mem_total_mb: 36_000, mem_avail_mb: avail, disk_total_mb: 1_000_000, disk_free_mb: 500_000, ..SysSample::default() }
}
fn warn(avail: i64) -> SysSample {
    SysSample { pressure: Pressure::Warn, ..sys(avail) }
}
/// 没跑过的命令：预计时长未知，可以试跑。
fn unseen(id: &str, mem: i64) -> Item {
    Item {
        id: id.into(),
        demand: Demand::Exec(Resources { heavy: false, mem_mb: mem }),
        small: false,
        trial: true,
        overdue: false,
        slot: None,
        named: false,
    }
}
/// 已知的重编译，不能试跑。
fn build(id: &str, mem: i64) -> Item {
    Item { trial: false, demand: Demand::Exec(Resources { heavy: true, mem_mb: mem }), ..unseen(id, mem) }
}
fn on() -> Ledger {
    Ledger { trial: Some(Trial::default()), ..Ledger::default() }
}
fn got(r: &AdmitResult) -> Vec<(&str, Via)> {
    r.admitted.iter().map(|a| (a.id.as_str(), a.via)).collect()
}

#[test]
fn one_unseen_command_at_a_time_runs_on_trial_under_pressure() {
    let r = admit(&[unseen("a", 5_000), unseen("b", 5_000)], on(), &cap(), &warn(20_000));
    assert_eq!(got(&r), [("a", Via::Trial)]);
    let off = admit(&[unseen("a", 5_000)], Ledger::default(), &cap(), &warn(20_000));
    assert!(off.admitted.is_empty(), "开关关着照旧等压力回落");
}

#[test]
fn trial_passes_a_head_that_waits_for_memory() {
    let mut l = on();
    l.mem_acct_mb = 20_000;
    let r = admit(&[build("head", 10_000), unseen("a", 5_000)], l, &cap(), &sys(30_000));
    assert_eq!(got(&r), [("a", Via::Trial)]);
    assert_eq!(r.waiting_for["head"], vec![Kind::Mem]);
}

#[test]
fn floor_and_critical_pressure_stop_trials() {
    let go = |largest_mb, s: SysSample| {
        let l = Ledger { trial: Some(Trial { largest_mb, ..Trial::default() }), ..Ledger::default() };
        admit(&[unseen("a", 5_000)], l, &cap(), &s).admitted.len()
    };
    let pct = 36_000 * trial::MIN_AVAIL_PCT / 100;
    assert_eq!((go(0, warn(pct)), go(0, warn(pct - 1))), (1, 0), "可用内存的百分比底线");
    assert_eq!((go(18_000, warn(18_000)), go(18_000, warn(17_999))), (1, 0), "历史上最大的命令也要装得下");
    assert_eq!(go(0, SysSample { pressure: Pressure::Critical, ..sys(30_000) }), 0);
}

#[test]
fn trial_never_books_past_capacity_or_skips_other_shortages() {
    let l = Ledger { mem_acct_mb: 26_500, ..on() };
    assert!(admit(&[unseen("a", 5_000)], l, &cap(), &sys(30_000)).admitted.is_empty(), "账面放不下 1G");
    assert!(admit(&[build("a", 5_000)], on(), &cap(), &warn(30_000)).admitted.is_empty(), "重任务不试跑");
}

#[test]
fn big_commands_start_one_after_another_when_room_is_short() {
    // 各估 5G，可用 14G：全放得下，但第一条要是比估计大就兜不住
    let r = admit(&[build("a", 5_000), build("b", 5_000), build("c", 1_000)], on(), &cap(), &sys(14_000));
    assert_eq!(got(&r), [("a", Via::Normal)], "后来的小一点的也不插到先等的前面");
    assert_eq!(r.waiting_for["b"], vec![Kind::Mem]);
    let roomy = admit(&[build("a", 5_000), build("b", 5_000)], on(), &cap(), &sys(30_000));
    assert_eq!(roomy.admitted.len(), 2, "余量兜得住就不错开");
    let off = admit(&[build("a", 5_000), build("b", 5_000)], Ledger::default(), &cap(), &sys(14_000));
    assert_eq!(off.admitted.len(), 2, "开关关着照旧一起放");
}

#[test]
fn overdue_head_stops_new_trials_then_goes_alone() {
    let head = || Item { overdue: true, ..build("head", 30_000) };
    let mut busy = on();
    busy.big = 1;
    let r = admit(&[head(), unseen("a", 5_000)], busy.clone(), &cap(), &sys(30_000));
    assert!(r.admitted.is_empty(), "等满的排头前面不再插试跑：{:?}", got(&r));
    let young = admit(&[Item { overdue: false, ..head() }, unseen("a", 5_000)], busy, &cap(), &sys(30_000));
    assert_eq!(got(&young), [("a", Via::Trial)]);
    let r = admit(&[head()], on(), &cap(), &warn(30_000));
    assert_eq!(got(&r), [("head", Via::Alone)], "在跑的清空后单独放行");
}

#[test]
fn no_trial_starts_next_to_a_lone_command() {
    // 余量兜得住、名额空着：挡住试跑的只有「已有一条单独放行」
    let head = Item { overdue: true, ..build("head", 3_000) };
    let r = admit(&[head, unseen("a", 2_000)], on(), &cap(), &warn(30_000));
    assert_eq!(got(&r), [("head", Via::Alone)], "a trial was admitted next to a lone command");
    // 中间隔着一条新排头也一样
    let head = Item { overdue: true, ..build("head", 3_000) };
    let r = admit(&[head, build("next", 2_000), unseen("a", 2_000)], on(), &cap(), &warn(30_000));
    assert_eq!(got(&r), [("head", Via::Alone)], "a trial was admitted next to a lone command");
}

#[test]
fn overdue_command_behind_a_waiting_hold_also_stops_trials() {
    let req = HoldRequest { devices: vec![], accounts: vec!["acc".into()], exclude: vec![], specs: vec![], for_s: None };
    let hold = Item { id: "h".into(), demand: Demand::Hold(req), small: false, trial: false, overdue: false, slot: None, named: false };
    let mut l = on();
    l.accounts.insert("acc".into());
    l.big = 1;
    let r = admit(&[hold, Item { overdue: true, ..build("old", 30_000) }, unseen("a", 5_000)], l, &cap(), &warn(30_000));
    assert!(r.admitted.is_empty(), "{:?}", got(&r));
}

#[test]
fn staggered_overdue_head_stops_trials() {
    // old 放得下但要错开；a 小，不用错开、只被排头挡着
    let l = Ledger { trial: Some(Trial { fresh: 1, ..Trial::default() }), big: 1, ..Ledger::default() };
    let q = |overdue| [Item { overdue, ..build("old", 14_000) }, unseen("a", 1_000)];
    assert!(admit(&q(true), l.clone(), &cap(), &sys(20_000)).admitted.is_empty());
    assert_eq!(got(&admit(&q(false), l, &cap(), &sys(20_000))), [("a", Via::Trial)]);
}

#[test]
fn stagger_reserve_grows_with_unmeasured_commands() {
    let go = |fresh| {
        let l = Ledger { trial: Some(Trial { fresh, ..Trial::default() }), ..Ledger::default() };
        admit(&[build("a", 5_000)], l, &cap(), &sys(5_000 + trial::UNSEEN_MB)).admitted.len()
    };
    assert_eq!((go(1), go(2)), (1, 0));
}

#[test]
fn stagger_keeps_the_real_reason_and_blocks_nobody_else() {
    let light = |id: &str| Item { trial: false, ..unseen(id, 500) };
    let l = Ledger { heavy: 2, trial: Some(Trial { fresh: 1, ..Trial::default() }), ..Ledger::default() };
    let r = admit(&[build("a", 20_000), light("b")], l, &cap(), &sys(25_000));
    assert_eq!((got(&r), &r.waiting_for["a"]), (vec![("b", Via::Normal)], &vec![Kind::Heavy]));
    let l = Ledger { trial: Some(Trial { fresh: 1, ..Trial::default() }), ..Ledger::default() };
    let low = SysSample { disk_free_mb: 1, ..sys(25_000) };
    let r = admit(&[build("a", 20_000), light("b")], l, &cap(), &low);
    assert_eq!(got(&r), [("b", Via::Normal)], "磁盘底线不预留");
    assert!(r.disk_full.contains_key("a"));
}

#[test]
fn only_light_commands_not_known_to_be_long_are_eligible() {
    let r = |heavy| Resources { heavy, mem_mb: 5_000 };
    assert!(trial::eligible(&r(false), false, None) && trial::eligible(&r(false), false, Some(60)));
    assert!(!trial::eligible(&r(false), false, Some(61)), "已知要跑很久");
    assert!(!trial::eligible(&r(true), false, None), "重任务");
    assert!(!trial::eligible(&r(false), true, Some(5)), "小任务走快命令通道");
}

#[test]
fn booked_memory_follows_real_use() {
    assert_eq!(trial::booked_mb(5_000, 0), 1_024);
    assert_eq!(trial::booked_mb(5_000, 1_024), 1_024);
    assert_eq!(trial::booked_mb(5_000, 1_025), 5_000);
    assert_eq!(trial::booked_mb(5_000, 9_000), 9_000);
    assert_eq!(trial::booked_mb(300, 0), 300);
}

proptest! {
    /// 开关关着时，能不能试跑的标记不影响任何结果。
    #[test]
    fn switch_off_ignores_the_trial_flag(mems in prop::collection::vec(1i64..12_000, 0..8), avail in 0i64..36_000, tight in any::<bool>()) {
        let s = if tight { warn(avail) } else { sys(avail) };
        let run = |trial: bool| {
            let q: Vec<Item> = mems.iter().enumerate().map(|(i, m)| Item { trial, ..unseen(&i.to_string(), *m) }).collect();
            let r = admit(&q, Ledger::default(), &cap(), &s);
            (r.admitted, r.waiting_for, r.blocked_by)
        };
        prop_assert_eq!(run(true), run(false));
    }
}

#[test]
fn overdue_command_kept_out_only_by_a_holds_reservation_also_stops_trials() {
    // 借用要 6G、账面剩 5G；久等的 4G 自己放得下，只是被借用的预留挡着
    let req = HoldRequest { devices: vec![DeviceType::IosSim; 2], accounts: vec![], exclude: vec![], specs: vec![], for_s: None };
    let hold =
        || Item { id: "h".into(), demand: Demand::Hold(req.clone()), small: false, trial: false, overdue: false, slot: None, named: false };
    let c = Capacity { mem_mb: 27_000, ..cap() };
    let l = || Ledger { big: 1, mem_acct_mb: 22_000, trial: Some(Trial::default()), ..Ledger::default() };
    let q = |overdue| [hold(), Item { overdue, trial: false, ..build("old", 4_000) }, unseen("a", 5_000)];
    assert_eq!(got(&admit(&q(false), l(), &c, &sys(30_000))), [("a", Via::Trial)]);
    assert!(admit(&q(true), l(), &c, &sys(30_000)).admitted.is_empty(), "试跑一直有在跑，久等的就轮不到单独放行");
}
