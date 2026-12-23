//! 状态箭头（规则 state/transitions）：存储层每个写状态的函数都走不出定义的箭头。

use super::{fresh, ok};
use aq_store::Conn;

/// 执行状态的箭头（规则 state/transitions）。
const EXEC_ARROWS: [(&str, &str); 8] = [
    ("queued", "running"),
    ("queued", "cancelled"),
    ("queued", "rejected"),
    ("running", "ok"),
    ("running", "failed"),
    ("running", "timeout"),
    ("running", "interrupted"),
    ("running", "cancelled"),
];

/// 借用状态的箭头：waiting → held/rejected/released，held → released/reclaimed（aq_store::end_hold 的文档）。
const HOLD_ARROWS: [(&str, &str); 5] =
    [("waiting", "held"), ("waiting", "rejected"), ("waiting", "released"), ("held", "released"), ("held", "reclaimed")];

fn seed_exec(c: &Conn, st: aq_core::model::ExecStatus) {
    let s = st.as_str();
    let (fin, code) = match s {
        "queued" | "running" => ("NULL", "NULL"),
        "ok" => ("2", "0"),
        "failed" => ("2", "1"),
        _ => ("2", "NULL"),
    };
    // 排队的执行在放行前已评估过（heavy 已写），running 的 CHECK 要求 heavy 非空
    let run = if s == "queued" { "NULL, NULL, NULL, 0" } else { "1, 1, 1, 0" };
    ok(c, &format!(
        "INSERT INTO executions (id, status, cwd, argv, profile_key, submitted_at, started_at, pgid, pgid_started_at, heavy, finished_at, exit_code) \
         VALUES ('e', '{s}', '/', '[]', 'k', 1, {run}, {fin}, {code})"
    ));
}

fn seed_hold(c: &Conn, st: aq_core::model::HoldStatus) {
    let s = st.as_str();
    let acq = if s == "waiting" { "NULL" } else { "1" };
    let end = if matches!(s, "waiting" | "held") { "NULL" } else { "2" };
    ok(c, &format!(
        "INSERT INTO holds (id, status, request, owner_pid, owner_started_at, requested_at, acquired_at, ended_at) VALUES ('h', '{s}', '{{}}', 1, 1, 1, {acq}, {end})"
    ));
}

/// 借用状态：每个写状态的函数 × 每个起始状态，结果记进 seen（箭头内）或 bad（箭头外）。
fn hold_changes(seen: &mut std::collections::BTreeSet<(&'static str, String)>, bad: &mut Vec<String>) {
    use aq_core::model::HoldStatus;
    type HoldOp = (String, Box<dyn Fn(&Conn) -> aq_store::Result<bool>>);
    let mut hops: Vec<HoldOp> = vec![
        ("mark_held".into(), Box::new(|c| aq_store::mark_held(c, "h", 5))),
        ("reject_hold".into(), Box::new(|c| aq_store::reject_hold(c, "h", 5))),
    ];
    for to in HoldStatus::ALL {
        let to = *to;
        hops.push((format!("end_hold({to})"), Box::new(move |c| aq_store::end_hold(c, "h", to, 5))));
    }
    for from in HoldStatus::ALL {
        for (name, op) in &hops {
            let (_d, s) = fresh();
            seed_hold(s.conn(), *from);
            let _ = op(s.conn());
            let now: String = s.conn().query_row("SELECT status FROM holds WHERE id='h'", [], |r| r.get(0)).unwrap();
            if now != from.as_str() {
                if HOLD_ARROWS.contains(&(from.as_str(), now.as_str())) {
                    seen.insert((from.as_str(), now.clone()));
                } else {
                    bad.push(format!("{name}: {from} → {now}"));
                }
            }
        }
    }
}

#[test]
fn av_transitions_store_transitions_follow_the_arrows() {
    use aq_core::model::ExecStatus;
    type ExecOp = (String, Box<dyn Fn(&Conn) -> aq_store::Result<bool>>);
    let mut ops: Vec<ExecOp> = vec![
        ("mark_running".into(), Box::new(|c| aq_store::mark_running(c, "e", 5, 1, 1))),
        ("cancel_queued".into(), Box::new(|c| aq_store::cancel_queued(c, "e", 5))),
        ("reject_exec".into(), Box::new(|c| aq_store::reject_exec(c, "e", 5))),
        ("cancel_running".into(), Box::new(|c| aq_store::cancel_running(c, "e", 5))),
        ("interrupt".into(), Box::new(|c| aq_store::interrupt(c, "e", 5))),
    ];
    for to in ExecStatus::ALL {
        let code = match to {
            ExecStatus::Ok => Some(0),
            ExecStatus::Failed => Some(1),
            _ => None,
        };
        let f =
            aq_store::Finish { status: *to, finished_at: 5, exit_code: code, peak_mem_mb: 1, cpu_avg_cores: 0.0, content_changed: false };
        ops.push((format!("finish({to})"), Box::new(move |c| aq_store::finish(c, "e", &f))));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut bad = vec![];
    for from in ExecStatus::ALL {
        for (name, op) in &ops {
            let (_d, s) = fresh();
            seed_exec(s.conn(), *from);
            let _ = op(s.conn());
            let now: String = s.conn().query_row("SELECT status FROM executions WHERE id='e'", [], |r| r.get(0)).unwrap();
            if now != from.as_str() {
                if EXEC_ARROWS.contains(&(from.as_str(), now.as_str())) {
                    seen.insert((from.as_str(), now.clone()));
                } else {
                    bad.push(format!("{name}: {from} → {now}"));
                }
            }
        }
    }
    hold_changes(&mut seen, &mut bad);
    assert!(bad.is_empty(), "存储层走出了箭头以外的状态变化：\n{}", bad.join("\n"));
    let all: Vec<_> = EXEC_ARROWS.iter().chain(HOLD_ARROWS.iter()).filter(|(f, t)| !seen.contains(&(*f, t.to_string()))).collect();
    assert!(all.is_empty(), "这些箭头没有任何存储函数能走到（测试没覆盖或函数丢了）：{all:?}");
}

// 撤销和自然结束同时到，只有先到的那个写进去
#[test]
fn av_transitions_cancel_and_finish_race_writes_once() {
    let (_d, s) = fresh();
    seed_exec(s.conn(), aq_core::model::ExecStatus::Running);
    let f = aq_store::Finish {
        status: aq_core::model::ExecStatus::Ok,
        finished_at: 6,
        exit_code: Some(0),
        peak_mem_mb: 1,
        cpu_avg_cores: 0.0,
        content_changed: false,
    };
    assert!(aq_store::cancel_running(s.conn(), "e", 5).unwrap());
    assert!(!aq_store::finish(s.conn(), "e", &f).unwrap(), "已经 cancelled，finish 不再生效");
    let (st, fin): (String, i64) =
        s.conn().query_row("SELECT status, finished_at FROM executions WHERE id='e'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((st.as_str(), fin), ("cancelled", 5));
}
