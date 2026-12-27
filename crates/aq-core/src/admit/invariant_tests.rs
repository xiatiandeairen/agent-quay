//! 放行不变量（规则 capacity/never-overcommit、lease/exclusive、lifecycle/progress）：随机的队列、已有占用和系统读数，
//! 跑一遍真实的 `admit`，再按放行结果独立记一遍账，核对不变量。起始占用本身满足不变量；
//! 队列里只放提交时不会被拒绝的项（`unschedulable` 为 None），和真实入队一致。

use proptest::prelude::*;

use super::*;
use crate::devspec::DeviceSpec;

const PHONES: [&str; 2] = ["p1", "p2"];
const DROIDS: [&str; 1] = ["d1"];
const ACCOUNTS: [&str; 2] = ["acc1", "acc2"];
const SLOTS: [&str; 2] = ["s1", "s2"];

fn arb_cap() -> impl Strategy<Value = Capacity> {
    (2_000i64..40_000, 0i64..3, 1i64..5).prop_map(|(mem, heavy, sims)| Capacity {
        heavy_slots: heavy,
        mem_mb: mem,
        physical_mem_mb: mem * 4 / 3,
        sim_slots: sims,
        ios_devices: PHONES.iter().map(|s| s.to_string()).collect(),
        android_devices: DROIDS.iter().map(|s| s.to_string()).collect(),
        ..Capacity::default()
    })
}

fn arb_sys(floor: i64) -> impl Strategy<Value = SysSample> {
    (0i64..40_000, 0u8..3, any::<bool>(), any::<bool>()).prop_map(move |(avail, p, swapping, low_disk)| SysSample {
        mem_total_mb: 48_000,
        mem_avail_mb: avail,
        disk_total_mb: 1_000_000,
        disk_free_mb: if low_disk { floor - 1 } else { floor + 1 },
        pressure: [Pressure::Normal, Pressure::Warn, Pressure::Critical][usize::from(p)],
        swapping,
    })
}

/// 起始占用：满足全部不变量的一个状态。
fn arb_ledger(cap: &Capacity) -> impl Strategy<Value = Ledger> {
    let c = cap.clone();
    (
        0..=c.heavy_slots,
        0..=c.mem_mb,
        0..=c.sim_slots,
        any::<bool>(),
        0i64..3,
        prop::sample::subsequence(PHONES.to_vec(), 0..=2),
        prop::sample::subsequence(ACCOUNTS.to_vec(), 0..=2),
        prop::sample::subsequence(SLOTS.to_vec(), 0..=2),
        prop::option::of((0..=trial::SLOTS, 0i64..3, 0i64..30_000)),
    )
        .prop_map(move |(heavy, mem, sims, creating, big, phones, accs, slots, tr)| Ledger {
            heavy,
            mem_acct_mb: mem,
            mem_unused_mb: mem / 2,
            devices: phones.into_iter().map(String::from).collect(),
            accounts: accs.into_iter().map(String::from).collect(),
            slots: slots.into_iter().map(String::from).collect(),
            creating: i64::from(creating && sims > 0),
            sims,
            big,
            just_ended: big == 0 && creating,
            hold_wants_mem: false,
            // 占名额的和没看清的都在运行中的非小任务里
            trial: tr.map(|(running, fresh, largest_mb)| Trial { running: running.min(big), fresh: fresh.min(big), largest_mb }),
        })
}

fn arb_item(i: usize, cap: &Capacity) -> impl Strategy<Value = Item> {
    let max_mem = cap.physical_mem_mb;
    let exec = (
        any::<bool>(),
        1i64..=max_mem.max(2),
        prop::option::of(1i64..120),
        any::<bool>(),
        prop::option::of(prop::sample::select(SLOTS.to_vec())),
    )
        .prop_map(move |(heavy, mem, est, overdue, slot)| {
            let slot = slot.map(String::from);
            let r = Resources { heavy, mem_mb: mem };
            let small = small(&r, est);
            Item {
                id: format!("e{i}"),
                small,
                trial: trial::eligible(&r, small, est),
                overdue,
                slot,
                named: false,
                demand: Demand::Exec(r),
            }
        });
    let types = prop::collection::vec(
        prop::sample::select(vec![
            DeviceType::IosSim,
            DeviceType::AndroidEmu,
            DeviceType::Browser,
            DeviceType::IosDevice,
            DeviceType::AndroidDevice,
        ]),
        1..4,
    );
    let hold = (types, prop::sample::subsequence(ACCOUNTS.to_vec(), 0..=2), prop::option::of(prop::sample::select(PHONES.to_vec())))
        .prop_map(move |(devices, accs, name)| {
            // 第一台 iOS 真机可以指定 id
            let specs = devices
                .iter()
                .enumerate()
                .map(|(k, t)| DeviceSpec {
                    id: (*t == DeviceType::IosDevice && k == 0).then(|| name.map(String::from)).flatten(),
                    ..DeviceSpec::default()
                })
                .collect();
            let req = HoldRequest { devices, accounts: accs.into_iter().map(String::from).collect(), exclude: vec![], specs, for_s: None };
            Item { id: format!("h{i}"), small: false, trial: false, overdue: false, slot: None, named: false, demand: Demand::Hold(req) }
        });
    prop_oneof![exec, hold]
}

fn arb_case() -> impl Strategy<Value = (Capacity, Ledger, SysSample, Vec<Item>)> {
    arb_cap().prop_flat_map(|cap| {
        let items = prop::collection::vec(0usize..1, 0..8).prop_flat_map({
            let cap = cap.clone();
            move |v| v.iter().enumerate().map(|(i, _)| arb_item(i, &cap)).collect::<Vec<_>>()
        });
        (Just(cap.clone()), arb_ledger(&cap), arb_sys(cap.disk_floor_mb), items)
    })
}

fn queued(cap: &Capacity, items: Vec<Item>) -> Vec<Item> {
    items.into_iter().filter(|it| unschedulable(&it.demand, cap).is_none()).collect()
}

fn item<'a>(items: &'a [Item], id: &str) -> &'a Item {
    items.iter().find(|i| i.id == id).unwrap_or_else(|| unreachable!("admitted an unknown id {id}"))
}

fn cold_count(d: &Demand) -> i64 {
    match d {
        Demand::Hold(h) => h.devices.iter().filter(|t| cold_boot(**t)).count() as i64,
        Demand::Exec(_) => 0,
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2_000, failure_persistence: None, ..ProptestConfig::default() })]

    /// capacity/never-overcommit：放行那一刻，账面内存、重任务名额、磁盘底线、冷启动、模拟器台数都不超。
    #[test]
    fn av_never_overcommit_admission_never_overcommits((cap, l0, sys, items) in arb_case()) {
        let items = queued(&cap, items);
        let r = admit(&items, l0.clone(), &cap, &sys);
        let (mut mem, mut heavy, mut sims) = (l0.mem_acct_mb, l0.heavy, l0.sims);
        let mut cold_groups = 0;
        let alone: Vec<&Admission> = r.admitted.iter().filter(|a| a.via == Via::Alone).collect();
        for a in &r.admitted {
            let it = item(&items, &a.id);
            match &it.demand {
                Demand::Exec(x) => {
                    // 试跑的先按最多 1G 记账
                    mem += if a.via == Via::Trial { trial::booked_mb(x.mem_mb, 0) } else { x.mem_mb };
                    heavy += i64::from(x.heavy);
                    prop_assert!(!(x.heavy && sys.disk_free_mb < cap.disk_floor_mb), "{}: heavy admitted below the disk floor", a.id);
                }
                Demand::Hold(h) => {
                    mem += h.devices.iter().map(|t| cap.sim_mem_mb(*t)).sum::<i64>();
                    let cold = cold_count(&it.demand);
                    sims += cold;
                    if cold > 0 {
                        cold_groups += 1;
                        prop_assert!(l0.creating == 0, "{}: cold boot admitted while another is creating", a.id);
                        prop_assert!(sys.disk_free_mb >= cap.disk_floor_mb, "{}: simulator admitted below the disk floor", a.id);
                    }
                }
            }
        }
        prop_assert!(heavy <= cap.heavy_slots, "heavy {heavy} > slots {}", cap.heavy_slots);
        prop_assert!(sims <= cap.sim_slots, "simulators {sims} > slots {}", cap.sim_slots);
        prop_assert!(cold_groups <= 1, "{cold_groups} groups cold-booting at once");
        let trials = r.admitted.iter().filter(|a| a.via == Via::Trial).count() as i64;
        match &l0.trial {
            Some(t) => prop_assert!(t.running + trials <= trial::SLOTS, "{trials} trials started with {} running", t.running),
            None => prop_assert!(trials == 0, "{trials} trials started with the switch off"),
        }
        let mut slots = l0.slots.clone();
        for a in &r.admitted {
            if let Some(s) = &item(&items, &a.id).slot {
                prop_assert!(slots.insert(s.clone()), "{}: admitted into the busy build slot {s}", a.id);
            }
        }
        prop_assert!(alone.len() <= 1, "{} admitted alone at once", alone.len());
        if let Some(a) = alone.first() {
            prop_assert!(l0.big == 0, "{} admitted alone while {} non-small tasks run", a.id, l0.big);
            let others = r.admitted.iter().filter(|b| b.id != a.id && !item(&items, &b.id).small && matches!(item(&items, &b.id).demand, Demand::Exec(_))).count();
            prop_assert!(others == 0, "{} admitted alone next to {others} other non-small executions", a.id);
        } else {
            prop_assert!(mem <= cap.mem_mb, "booked {mem} > capacity {} with nothing admitted alone", cap.mem_mb);
        }
    }

    /// lease/exclusive：一台真机、一个账号同一时刻只属于一组借用；一组要么整组借到要么一样不借；指定 id 的就借那一台。
    #[test]
    fn av_exclusive_devices_and_accounts_are_exclusive((cap, l0, sys, items) in arb_case()) {
        let items = queued(&cap, items);
        let r = admit(&items, l0.clone(), &cap, &sys);
        let mut taken_devs = l0.devices.clone();
        let mut taken_accs = l0.accounts.clone();
        for a in &r.admitted {
            let Demand::Hold(h) = &item(&items, &a.id).demand else { continue };
            prop_assert_eq!(a.devices.len(), h.devices.len(), "{}: the whole group, in request order", &a.id);
            for (k, ((t, picked), want)) in a.devices.iter().zip(&h.devices).enumerate() {
                prop_assert_eq!(t, want);
                match (t.is_virtual(), picked) {
                    (true, None) => {}
                    (false, Some(d)) => {
                        prop_assert!(cap.real_devices(*t).contains(d), "{}: {d} is not declared", &a.id);
                        prop_assert!(taken_devs.insert(d.clone()), "{}: {d} lent twice", &a.id);
                        if let Some(named) = h.spec(k).id {
                            prop_assert_eq!(&named, d, "{}: named phone not the one lent", &a.id);
                        }
                    }
                    _ => prop_assert!(false, "{}: device {k} picked {picked:?} for {t:?}", &a.id),
                }
            }
            for acc in &h.accounts {
                prop_assert!(taken_accs.insert(acc.clone()), "{}: account {acc} lent twice", &a.id);
            }
        }
    }

    /// lifecycle/progress：排头的执行等满门槛、aq 里没有非小任务在跑、磁盘没到底线、重任务名额够，
    /// 不论系统内存余量、压力、换出怎样（外部长期占用），这一轮一定放行它。借用不走这条（1A）。
    #[test]
    fn av_progress_overdue_head_exec_runs_once_nothing_big_runs(
        (cap, mut l0, mut sys, mut items) in arb_case(),
        heavy in any::<bool>(),
        mem_frac in 1i64..=100,
    ) {
        l0.big = 0;
        l0.trial = l0.trial.map(|t| Trial { largest_mb: t.largest_mb, ..Trial::default() });
        l0.heavy = 0;
        sys.disk_free_mb = cap.disk_floor_mb + 1;
        let r = Resources { heavy: heavy && cap.heavy_slots > 0, mem_mb: (cap.physical_mem_mb * mem_frac / 100).max(1) };
        items.insert(0, Item { id: "head".into(), small: false, trial: false, overdue: true, slot: None, named: false, demand: Demand::Exec(r) });
        let items = queued(&cap, items);
        prop_assume!(items.first().is_some_and(|i| i.id == "head"));
        let out = admit(&items, l0, &cap, &sys);
        prop_assert!(out.admitted.iter().any(|a| a.id == "head"), "overdue head never admitted: {:?}", out.waiting_for.get("head"));
    }

    /// lifecycle/progress：前面等着的只有借用时，等满门槛的执行也照上一条放行，不陪借用等。
    #[test]
    fn av_progress_overdue_exec_behind_waiting_holds_runs_once_nothing_big_runs(
        (cap, mut l0, mut sys, items) in arb_case(),
        mem_frac in 1i64..=100,
    ) {
        (l0.big, l0.just_ended) = (0, false);
        l0.trial = l0.trial.map(|t| Trial { largest_mb: t.largest_mb, ..Trial::default() });
        sys.disk_free_mb = cap.disk_floor_mb + 1;
        let r = Resources { heavy: false, mem_mb: (cap.physical_mem_mb * mem_frac / 100).max(1) };
        let mut items: Vec<Item> = queued(&cap, items).into_iter().filter(|i| matches!(i.demand, Demand::Hold(_))).collect();
        items.push(Item { id: "old".into(), small: false, trial: false, overdue: true, slot: None, named: false, demand: Demand::Exec(r) });
        let out = admit(&items, l0, &cap, &sys);
        prop_assert!(out.admitted.iter().any(|a| a.id == "old"), "overdue exec stuck behind holds: {:?}", out.waiting_for.get("old"));
    }
}
