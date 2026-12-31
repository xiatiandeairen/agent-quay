use super::*;
use crate::model::{DeviceType, HoldRequest, ProcId, Resources};

pub(super) fn ex(id: &str, status: ExecStatus, at: i64) -> ExecView {
    ExecView {
        id: id.into(),
        status,
        submitted_at: at,
        started_at: None,
        res: Some(Resources { heavy: true, mem_mb: 1000 }),
        timeout_s: Some(1800),
        est_s: Some(600),
        pgid: None,
        argv: vec![],
        first_at: None,
    }
}
pub(super) fn hold(id: &str, status: HoldStatus, devices: Vec<DeviceType>) -> HoldView {
    HoldView {
        id: id.into(),
        status,
        requested_at: 1,
        acquired_at: Some(1),
        request: HoldRequest { devices, accounts: vec!["a".into()], exclude: vec![], specs: vec![], for_s: None },
        owner: ProcId { pid: 1, started_at: 1 },
        first_at: None,
    }
}
pub(super) fn probes() -> Probes {
    Probes {
        sys: SysSample {
            mem_total_mb: 36_000,
            mem_avail_mb: 30_000,
            disk_total_mb: 1_000_000,
            disk_free_mb: 500_000,
            ..SysSample::default()
        },
        ..Probes::default()
    }
}

#[test]
fn runner_gone_command_alive_keeps_running() {
    let s = Snapshot { execs: vec![ex("e", ExecStatus::Running, 1)], ..Snapshot::default() };
    let mut p = probes();
    p.runner_gone.insert("e".into(), true);
    p.group_alive.insert("e".into(), true);
    assert!(plan(&s, &p, &Capacity::default(), &Limits::default()).actions.is_empty());
    p.group_alive.insert("e".into(), false);
    let pl = plan(&s, &p, &Capacity::default(), &Limits::default());
    assert_eq!(pl.actions, vec![Action::Interrupt("e".into())]);
}

#[test]
fn runner_alive_never_interrupted() {
    let s = Snapshot { execs: vec![ex("e", ExecStatus::Running, 1)], ..Snapshot::default() };
    let mut p = probes();
    p.group_alive.insert("e".into(), false);
    assert!(plan(&s, &p, &Capacity::default(), &Limits::default()).actions.is_empty());
}

#[test]
fn queued_runner_gone_respawns_and_keeps_position() {
    let s = Snapshot { execs: vec![ex("a", ExecStatus::Queued, 1), ex("b", ExecStatus::Queued, 2)], ..Snapshot::default() };
    let mut p = probes();
    p.runner_gone.insert("a".into(), true);
    let pl = plan(&s, &p, &Capacity::default(), &Limits::default());
    assert_eq!(pl.actions, vec![Action::RespawnExec("a".into())]);
    assert_eq!(pl.admit.admitted[0].id, "a");
}

const MIN: i64 = 60_000;

/// 一组 held 的借用：一台设备，acquired_at = 0。
fn held_with(id: &str, dtype: DeviceType) -> (HoldView, DeviceRow) {
    let mut h = hold(id, HoldStatus::Held, vec![dtype]);
    h.acquired_at = Some(0);
    (h, DeviceRow { hold_id: id.into(), seq: 0, dtype, device: Some(format!("DEV-{id}")) })
}

fn one(now_ms: i64, h: (HoldView, DeviceRow)) -> Snapshot {
    Snapshot { now_ms, holds: vec![h.0], devices: vec![h.1], ..Snapshot::default() }
}

fn actions(s: &Snapshot, p: &Probes) -> Vec<Action> {
    plan(s, p, &Capacity::default(), &Limits::default()).actions
}

fn in_use(id: &str) -> Probes {
    let mut p = probes();
    p.in_use.insert(id.into());
    p
}

#[test]
fn av_leases_bounded_owner_exit_reclaims_even_in_use() {
    let mut p = in_use("h");
    p.owner_alive.insert("h".into(), false);
    assert_eq!(actions(&one(MIN, held_with("h", DeviceType::IosSim)), &p), [Action::Reclaim("h".into(), ReclaimReason::OwnerExit)]);
}

#[test]
fn av_leases_bounded_never_used_idle_at_threshold() {
    let h = || held_with("h", DeviceType::IosSim);
    assert!(actions(&one(29 * MIN, h()), &probes()).is_empty(), "29 分不收");
    assert_eq!(actions(&one(30 * MIN, h()), &probes()), [Action::Reclaim("h".into(), ReclaimReason::Idle)], "30 分收（闲置）");
}

#[test]
fn stale_scan_skips_idle_but_not_expiry() {
    let p = Probes { in_use_stale: true, ..probes() };
    assert!(actions(&one(50 * MIN, held_with("h", DeviceType::IosSim)), &p).is_empty(), "说不准有没有人用");
    let due = actions(&one(60 * MIN, held_with("h", DeviceType::IosSim)), &p);
    assert_eq!(due, [Action::Reclaim("h".into(), ReclaimReason::Expired)], "到了借期照收");
}

#[test]
fn u3_idle_counts_from_last_use() {
    let mut p = probes();
    p.last_used_at.insert("h".into(), 20 * MIN);
    assert!(actions(&one(30 * MIN, held_with("h", DeviceType::IosSim)), &p).is_empty(), "10 分钟前有人用");
    assert_eq!(actions(&one(51 * MIN, held_with("h", DeviceType::IosSim)), &p), [Action::Reclaim("h".into(), ReclaimReason::Idle)]);
}

#[test]
fn in_use_marks_used_and_is_not_idle() {
    let mut p = in_use("h");
    p.last_used_at.insert("h".into(), 0);
    assert_eq!(actions(&one(50 * MIN, held_with("h", DeviceType::AndroidEmu)), &p), [Action::MarkUsed("h".into())]);
}

#[test]
fn av_leases_bounded_default_hold_time_reclaims_in_use() {
    assert_eq!(
        actions(&one(60 * MIN, held_with("h", DeviceType::IosSim)), &in_use("h")),
        [Action::Reclaim("h".into(), ReclaimReason::Expired)]
    );
}

#[test]
fn u5_just_under_default_hold_time_kept() {
    assert_eq!(actions(&one(59 * MIN, held_with("h", DeviceType::IosSim)), &in_use("h")), [Action::MarkUsed("h".into())]);
}

#[test]
fn av_leases_bounded_declared_hold_time_replaces_default() {
    let three_h = || {
        let (mut h, d) = held_with("h", DeviceType::IosSim);
        h.request.for_s = Some(3 * 3600);
        (h, d)
    };
    assert_eq!(actions(&one(179 * MIN, three_h()), &in_use("h")), [Action::MarkUsed("h".into())], "没到声明的借期");
    assert_eq!(actions(&one(180 * MIN, three_h()), &in_use("h")), [Action::Reclaim("h".into(), ReclaimReason::Expired)]);
    assert_eq!(actions(&one(30 * MIN, three_h()), &probes()), [Action::Reclaim("h".into(), ReclaimReason::Idle)], "借期长也照样按闲置收回");
}

#[test]
fn hold_time_counts_from_acquired_not_requested() {
    let queued_40_min = || {
        let (mut h, d) = held_with("h", DeviceType::IosSim);
        h.requested_at = 0;
        h.acquired_at = Some(40 * MIN);
        (h, d)
    };
    assert_eq!(actions(&one(99 * MIN, queued_40_min()), &in_use("h")), [Action::MarkUsed("h".into())], "排队的 40 分钟不算借期");
    assert_eq!(actions(&one(100 * MIN, queued_40_min()), &in_use("h")), [Action::Reclaim("h".into(), ReclaimReason::Expired)]);
}

#[test]
fn u6_unknown_owner_skips_owner_layer_only() {
    let unknown = || {
        let (mut h, d) = held_with("h", DeviceType::IosSim);
        h.owner = ProcId::UNKNOWN;
        (h, d)
    };
    // 未识别的借用者不做退出核对：app 层不写 owner_alive
    assert!(actions(&one(MIN, unknown()), &probes()).is_empty());
    assert_eq!(actions(&one(30 * MIN, unknown()), &probes()), [Action::Reclaim("h".into(), ReclaimReason::Idle)]);
    assert_eq!(actions(&one(60 * MIN, unknown()), &in_use("h")), [Action::Reclaim("h".into(), ReclaimReason::Expired)]);
}

#[test]
fn u7_owner_exit_and_expired_single_action() {
    let mut p = in_use("h");
    p.owner_alive.insert("h".into(), false);
    assert_eq!(actions(&one(300 * MIN, held_with("h", DeviceType::IosSim)), &p), [Action::Reclaim("h".into(), ReclaimReason::OwnerExit)]);
}

#[test]
fn run_args_naming_device_mark_used() {
    for st in [ExecStatus::Queued, ExecStatus::Running] {
        let mut s = one(50 * MIN, held_with("h", DeviceType::IosSim));
        let mut e = ex("e", st, 1);
        e.argv = vec!["xcodebuild".into(), "-destination".into(), "platform=iOS Simulator,id=DEV-h".into()];
        s.execs = vec![e];
        assert_eq!(actions(&s, &probes()), [Action::MarkUsed("h".into())], "{st:?}");
    }
    let mut s = one(50 * MIN, held_with("h", DeviceType::IosSim));
    s.submitting = vec!["xcodebuild".into(), "id=DEV-h".into()];
    assert_eq!(actions(&s, &probes()), [Action::MarkUsed("h".into())], "正要提交的也算");
    s.submitting = vec!["xcodebuild".into(), "id=DEV-hx".into()];
    assert_eq!(actions(&s, &probes()), [Action::Reclaim("h".into(), ReclaimReason::Idle)], "不整段匹配不算");
}

#[test]
fn browser_only_hold_not_idle_but_expires() {
    assert!(actions(&one(50 * MIN, held_with("h", DeviceType::Browser)), &probes()).is_empty());
    assert!(actions(&one(50 * MIN, held_with("h", DeviceType::Desktop)), &probes()).is_empty());
    assert_eq!(
        actions(&one(60 * MIN, held_with("h", DeviceType::Browser)), &probes()),
        [Action::Reclaim("h".into(), ReclaimReason::Expired)]
    );
}

#[test]
fn reclaimed_account_and_phone_free_immediately() {
    let cap = Capacity { ios_devices: vec!["p1".into()], ..Capacity::default() };
    let mut old = hold("old", HoldStatus::Held, vec![DeviceType::IosDevice]);
    old.owner = ProcId { pid: 9, started_at: 9 };
    let mut new = hold("new", HoldStatus::Waiting, vec![DeviceType::IosDevice]);
    new.requested_at = 5;
    let s = Snapshot {
        holds: vec![old, new],
        devices: vec![DeviceRow { hold_id: "old".into(), seq: 0, dtype: DeviceType::IosDevice, device: Some("p1".into()) }],
        accounts: vec![AccountRow { account: "a".into(), hold_id: "old".into() }],
        ..Snapshot::default()
    };
    let mut p = probes();
    p.owner_alive.insert("old".into(), false);
    let pl = plan(&s, &p, &cap, &Limits::default());
    assert_eq!(pl.admit.admitted.len(), 1);
    assert_eq!(pl.admit.admitted[0].id, "new");
}

#[test]
fn unevaluated_queued_exec_not_admitted() {
    let mut e = ex("e", ExecStatus::Queued, 1);
    e.res = None;
    let s = Snapshot { execs: vec![e], ..Snapshot::default() };
    assert!(plan(&s, &probes(), &Capacity::default(), &Limits::default()).admit.admitted.is_empty());
}

#[test]
fn allocated_waiting_hold_counts_sim_memory_not_requeued() {
    let cap = Capacity { mem_mb: 4000, ..Capacity::default() };
    let creating = hold("c", HoldStatus::Waiting, vec![DeviceType::IosSim]);
    let mut next = hold("n", HoldStatus::Waiting, vec![DeviceType::IosSim]);
    next.request.accounts = vec![];
    next.requested_at = 2;
    let s = Snapshot {
        holds: vec![creating, next],
        devices: vec![DeviceRow { hold_id: "c".into(), seq: 0, dtype: DeviceType::IosSim, device: None }],
        ..Snapshot::default()
    };
    let pl = plan(&s, &probes(), &cap, &Limits::default());
    assert!(pl.admit.admitted.is_empty());
}

mod trial_runs {
    use super::*;
    use crate::admit::trial::TRIAL_MS;
    use crate::admit::{Pressure, Via};

    const NOW: i64 = 1_000_000;

    fn light(id: &str, status: ExecStatus, started_at: Option<i64>, est_s: Option<i64>) -> ExecView {
        let res = Some(Resources { heavy: false, mem_mb: 5_000 });
        ExecView { res, est_s, started_at, ..ex(id, status, NOW - 60_000) }
    }
    fn go(marked: bool, started_at: i64, used_mb: i64) -> Option<Via> {
        let execs = vec![light("t", ExecStatus::Running, Some(started_at), Some(5)), light("q", ExecStatus::Queued, None, None)];
        let ids = if marked { HashSet::from(["t".to_string()]) } else { HashSet::new() };
        let s = Snapshot { now_ms: NOW, execs, trial: Some(TrialRuns { ids, ..TrialRuns::default() }), ..Snapshot::default() };
        let mut p = probes();
        p.sys.pressure = Pressure::Warn;
        p.group_mem_mb.insert("t".into(), used_mb);
        // 容量 5.5G：t 按 1G 记时还放得下一条试跑，按 5G 全额再加 1G 就超了
        let cap = Capacity { mem_mb: 5_500, physical_mem_mb: 36_000, ..Capacity::default() };
        plan(&s, &p, &cap, &Limits::default()).admit.admitted.first().map(|a| a.via)
    }

    #[test]
    fn slot_frees_after_the_trial_window() {
        assert_eq!(go(true, NOW - TRIAL_MS + 1, 100), None, "名额还占着");
        assert_eq!(go(true, NOW - TRIAL_MS, 100), Some(Via::Trial));
    }

    #[test]
    fn using_over_1g_or_a_lost_record_books_the_full_estimate() {
        assert_eq!(go(true, NOW - TRIAL_MS, 2_000), None, "实际超过 1G 恢复全额");
        assert_eq!(go(false, NOW - TRIAL_MS, 100), None, "记录丢了按原估计全额记账");
    }

    #[test]
    fn a_trial_that_once_outgrew_1g_stays_at_the_full_estimate() {
        let execs = vec![light("t", ExecStatus::Running, Some(NOW - TRIAL_MS), Some(5)), light("q", ExecStatus::Queued, None, None)];
        let ids = HashSet::from(["t".to_string()]);
        let trial = Some(TrialRuns { outgrown: ids.clone(), ids, largest_mb: 0 });
        let s = Snapshot { now_ms: NOW, execs, trial, ..Snapshot::default() };
        let mut p = probes();
        p.sys.pressure = Pressure::Warn;
        p.group_mem_mb.insert("t".into(), 100);
        let cap = Capacity { mem_mb: 5_500, physical_mem_mb: 36_000, ..Capacity::default() };
        assert!(plan(&s, &p, &cap, &Limits::default()).admit.admitted.is_empty());
    }

    #[test]
    fn a_trial_whose_runner_is_gone_books_the_full_estimate() {
        let execs = vec![light("t", ExecStatus::Running, Some(NOW - TRIAL_MS), Some(5)), light("q", ExecStatus::Queued, None, None)];
        let trial = Some(TrialRuns { ids: HashSet::from(["t".to_string()]), ..TrialRuns::default() });
        let s = Snapshot { now_ms: NOW, execs, trial, ..Snapshot::default() };
        let mut p = probes();
        p.sys.pressure = Pressure::Warn;
        p.group_mem_mb.insert("t".into(), 100);
        p.runner_gone.insert("t".into(), true);
        p.group_alive.insert("t".into(), true);
        let cap = Capacity { mem_mb: 5_500, physical_mem_mb: 36_000, ..Capacity::default() };
        assert!(plan(&s, &p, &cap, &Limits::default()).admit.admitted.is_empty());
    }

    #[test]
    fn a_trial_still_counts_as_a_big_task() {
        let head = ExecView { submitted_at: 0, ..ex("head", ExecStatus::Queued, 0) };
        let execs = vec![light("t", ExecStatus::Running, Some(NOW - TRIAL_MS), Some(5)), head];
        let trial = Some(TrialRuns { ids: HashSet::from(["t".to_string()]), ..TrialRuns::default() });
        let s = Snapshot { now_ms: NOW, execs, trial, ..Snapshot::default() };
        let mut p = probes();
        p.sys.pressure = Pressure::Warn;
        p.group_mem_mb.insert("t".into(), 100);
        assert!(plan(&s, &p, &Capacity::default(), &Limits::default()).admit.admitted.is_empty(), "试跑还在跑，排头不单独放行");
    }
}

/// 点名了设备 dev 的 aq run，在 `at` 提交。
fn naming(id: &str, status: ExecStatus, at: i64, dev: &str) -> ExecView {
    ExecView { argv: vec!["xcodebuild".into(), format!("id={dev}")], ..ex(id, status, at) }
}

#[test]
fn av_leases_bounded_expired_hold_waits_only_for_commands_submitted_before() {
    let (h, d) = held_with("h", DeviceType::IosSim);
    let dev = d.device.clone().unwrap_or_default();
    let at = |now, execs| Snapshot { execs, ..one(now, (h.clone(), d.clone())) };
    let expired = [Action::Reclaim("h".into(), ReclaimReason::Expired)];
    for st in [ExecStatus::Queued, ExecStatus::Running] {
        let s = at(90 * MIN, vec![naming("e", st, 50 * MIN, &dev)]);
        assert_eq!(actions(&s, &probes()), [Action::MarkUsed("h".into())], "{st:?}：到期前提交的还没跑完，先不收");
    }
    assert_eq!(actions(&at(90 * MIN, vec![naming("e", ExecStatus::Ok, 50 * MIN, &dev)]), &probes()), expired, "跑完就收");
    assert_eq!(actions(&at(90 * MIN, vec![naming("e", ExecStatus::Queued, 60 * MIN, &dev)]), &probes()), expired, "到期后提交的不算");
    assert_eq!(
        actions(&at(90 * MIN, vec![naming("e", ExecStatus::Queued, 0, &dev)]), &probes()),
        expired,
        "借之前提交的是冲着上一组借用的"
    );
    let queued = |now| at(now, vec![naming("e", ExecStatus::Queued, 50 * MIN, &dev)]);
    assert_eq!(actions(&queued(119 * MIN), &probes()), [Action::MarkUsed("h".into())]);
    assert_eq!(actions(&queued(120 * MIN), &probes()), expired, "多等一小时还没排到就收，不然别人等这台设备、它又等别人时谁都动不了");
    let running = at(150 * MIN, vec![naming("e", ExecStatus::Running, 50 * MIN, &dev)]);
    assert_eq!(actions(&running, &probes()), [Action::MarkUsed("h".into())], "已经在跑的等到它结束或超时");
    // runner 不在了：没人再对这条命令执行超时，不能让它一直占着设备
    let mut p = probes();
    p.runner_gone.insert("e".into(), true);
    p.group_alive.insert("e".into(), true);
    assert_eq!(actions(&at(90 * MIN, vec![naming("e", ExecStatus::Running, 50 * MIN, &dev)]), &p), expired);
    assert_eq!(actions(&at(90 * MIN, vec![naming("e", ExecStatus::Queued, 50 * MIN, "other")]), &probes()), expired, "没点名这台的不算");
    let mut p = probes();
    p.owner_alive.insert("h".into(), false);
    let s = at(90 * MIN, vec![naming("e", ExecStatus::Queued, 50 * MIN, &dev)]);
    assert_eq!(actions(&s, &p), [Action::Reclaim("h".into(), ReclaimReason::OwnerExit)], "借用者退出照旧马上收");
}

#[test]
fn running_build_keeps_its_slot_and_a_queued_one_waits_for_it() {
    let mut s = Snapshot { execs: vec![ex("a", ExecStatus::Running, 1), ex("b", ExecStatus::Queued, 2)], ..Snapshot::default() };
    s.slots = ["a", "b"].map(|id| (id.to_string(), "app".to_string())).into();
    let r = plan(&s, &probes(), &Capacity::default(), &Limits::default()).admit;
    assert_eq!(r.waiting_for["b"], [crate::admit::Kind::BuildSlot("app".into())]);
    s.slots.remove("a");
    let r = plan(&s, &probes(), &Capacity::default(), &Limits::default()).admit;
    assert_eq!(r.admitted.len(), 1, "没记下的不挡别人，由 agb 自己排");
}

#[test]
fn a_big_command_that_just_ended_lets_the_waiting_hold_go_first() {
    let (mut h, _) = held_with("h", DeviceType::IosSim);
    (h.status, h.acquired_at) = (HoldStatus::Waiting, None);
    let at = |big_ended_at| Snapshot {
        now_ms: 90 * MIN,
        execs: vec![ex("e", ExecStatus::Queued, 50 * MIN)],
        holds: vec![h.clone()],
        big_ended_at,
        ..Snapshot::default()
    };
    let mut p = probes();
    p.sys.pressure = crate::admit::Pressure::Warn;
    let n = |ended| plan(&at(ended), &p, &Capacity::default(), &Limits::default()).admit.admitted.len();
    assert_eq!((n(Some(80 * MIN + 1)), n(Some(80 * MIN)), n(None)), (0, 1, 1));
}
