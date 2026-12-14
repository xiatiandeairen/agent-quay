//! 资源评估与在线学习。

use crate::support::*;

fn mem_of(e: &Env, id: &str) -> i64 {
    e.q_i64(&format!("SELECT mem_mb FROM executions WHERE id='{id}'"))
}

// CASE-EST-5
#[test]
fn one_measurement_times_1_2() {
    let e = Env::new();
    e.aq(&["run", "--", "fake-task", "--mem", "100M"]);
    let r = e.aq(&["run", "--", "fake-task", "--mem", "100M"]);
    let peak = e.q_i64("SELECT peak_mem_mb FROM executions ORDER BY submitted_at LIMIT 1");
    assert!(peak >= 100, "实测峰值 {peak}MB");
    assert_eq!(mem_of(&e, &r.id()), (peak as f64 * 1.2).ceil() as i64, "1 次实测：峰值 × 1.2");
}

// CASE-EST-13
#[test]
fn first_seen_without_history_is_light() {
    let e = Env::new();
    let r = e.aq(&["run", "--wait", "0", "--", "fake-task", "--secs", "0"]);
    assert!(until(10, || e.q_i64(&format!("SELECT heavy IS NOT NULL FROM executions WHERE id='{}'", r.id())) == 1));
    let (heavy, timeout): (i64, i64) = e
        .db()
        .query_row(&format!("SELECT heavy, timeout_s FROM executions WHERE id='{}'", r.id()), [], |x| Ok((x.get(0)?, x.get(1)?)))
        .unwrap();
    assert_eq!((heavy, timeout), (0, 7200), "按轻任务，超时取上限");
    assert_eq!(mem_of(&e, &r.id()), 1024);
}

// CASE-EST-13
#[test]
fn first_seen_with_history_uses_machine_median() {
    let e = Env::new();
    for m in ["60M", "80M", "200M"] {
        e.aq(&["run", "--", "fake-task", "--mem", m]);
    }
    let r = e.aq(&["run", "--", "sh", "-c", "true"]);
    let median = e.q_i64("SELECT peak_mem_mb FROM executions WHERE argv LIKE '%fake-task%' ORDER BY peak_mem_mb LIMIT 1 OFFSET 1");
    assert_eq!(mem_of(&e, &r.id()), median.max(256), "全机实测峰值中位数（不低于 256MB）");
}

// CASE-EST-13
#[test]
fn first_seen_starts_at_once() {
    let e = Env::new();
    let r = e.aq(&["run", "--wait", "0", "--", "fake-task", "--secs", "1"]);
    assert!(until(10, || e.q_i64(&format!("SELECT started_at IS NOT NULL FROM executions WHERE id='{}'", r.id())) == 1));
    let (sub, start, heavy): (i64, i64, i64) = e
        .db()
        .query_row(&format!("SELECT submitted_at, started_at, heavy FROM executions WHERE id='{}'", r.id()), [], |x| {
            Ok((x.get(0)?, x.get(1)?, x.get(2)?))
        })
        .unwrap();
    assert!(start - sub < 1000, "从提交到开始 {} 毫秒", start - sub);
    assert_eq!(heavy, 0, "按轻任务放行");
}

// CASE-EST-9
#[test]
fn over_physical_memory_rejected_unschedulable() {
    // 先有一次 100M 的实测，再把容量和物理内存都调到 64M：按实测记账 120M 超过物理内存，永远满足不了
    let e = Env::new();
    e.aq(&["run", "--", "fake-task", "--mem", "100M"]);
    e.write_config(&DEFAULT_CONFIG.replace("mem = \"28G\"", "mem = \"64M\""));
    e.set_sys_with(serde_json::json!({"mem_total_mb": 64}));
    let r = e.aq(&["run", "--", "fake-task", "--mem", "100M"]);
    assert_eq!((r.code, r.status(), r.one()["reason"].as_str()), (5, "rejected", Some("unschedulable")), "{}", r.stdout);
    assert_eq!(e.q_i64(&format!("SELECT started_at IS NULL FROM executions WHERE id='{}'", r.id())), 1, "CASE-EST-9 从未进入 running");
}

// CASE-EST-9
// CASE-QUEUE-15
#[test]
fn over_capacity_queues_then_runs_alone() {
    // 容量 64M、物理内存 36G：记账 120M 超过容量、不超过物理内存 → 排队等内存，等满门槛后单独开始
    let e = Env::new();
    e.env("AQ_T_ALONE_AFTER_S", "2");
    e.aq(&["run", "--", "fake-task", "--mem", "100M"]);
    e.write_config(&DEFAULT_CONFIG.replace("mem = \"28G\"", "mem = \"64M\""));
    let r = e.aq(&["run", "--wait", "1", "--", "fake-task", "--mem", "100M"]);
    assert_eq!(r.status(), "queued", "{}", r.stdout);
    let s = e.aq(&["status", &r.id()]);
    assert_eq!(s.one()["waiting_for"], serde_json::json!(["mem"]), "{}", s.stdout);
    assert_eq!(e.aq(&["status", &r.id(), "--wait", "20"]).status(), "ok");
    assert!(e.aq_log().contains("admitted_alone after"), "aq.log 记下单独放行：{}", e.aq_log());
}

// CASE-EST-12
#[test]
fn actual_over_estimate_not_killed_blocks_others() {
    let e = Env::new();
    let big_cmd = ["fake-task", "--mem", "400M", "--secs", "3"];
    e.seed(&e.work(), &big_cmd, false, 256);
    let mut args = vec!["run", "--wait", "0", "--"];
    args.extend_from_slice(&big_cmd);
    let big = e.aq(&args);
    assert!(until(10, || e.aq(&["status", &big.id()]).status() == "running"));
    e.set_sys(100, 500_000); // 实际余量不足
    let next = e.aq(&["run", "--wait", "1", "--", "sh", "-c", "true"]);
    assert_eq!(next.status(), "queued", "实际余量不足时不放行");
    let s = e.aq(&["status", &big.id(), "--wait", "20"]);
    assert_eq!(s.status(), "ok", "超出估计不中止");
    e.set_sys(30_000, 500_000);
    assert_eq!(e.aq(&["status", &next.id(), "--wait", "20"]).status(), "ok");
}

/// 两个目录跑同一条命令（命令原文相同 → 签名相同），各自读本目录的 mem.txt 决定占多少内存；
/// a 跑三次 1G、b 跑三次 50M 之后，在两处各提交一次并让它们排队，返回两处的记账内存。
/// 跑满 3 次才按本处实测；不到 3 次借同类（全机共用），会被另一处拉高（CASE-EST-20）。
fn mem_after_history(e: &Env, a: &std::path::Path, b: &std::path::Path) -> (i64, i64) {
    let cmd = ["sh", "-c", "fake-task --mem \"$(cat mem.txt)\""];
    let run = |dir: &std::path::Path, wait: &str| {
        let mut v = vec!["run", "--wait", wait, "--"];
        v.extend_from_slice(&cmd);
        e.aq_in(dir, &v)
    };
    std::fs::write(a.join("mem.txt"), "1G").unwrap();
    std::fs::write(b.join("mem.txt"), "50M").unwrap();
    for dir in [a, a, a, b, b, b] {
        assert_eq!(run(dir, "60").status(), "ok");
    }
    e.set_sys(10, 500_000);
    let (pa, pb) = (run(a, "0"), run(b, "0"));
    for p in [&pa, &pb] {
        assert!(until(10, || e.q_i64(&format!("SELECT mem_mb IS NOT NULL FROM executions WHERE id='{}'", p.id())) == 1));
    }
    let out = (mem_of(e, &pa.id()), mem_of(e, &pb.id()));
    e.aq(&["cancel", &pa.id()]);
    e.aq(&["cancel", &pb.id()]);
    out
}

// CASE-EST-19
#[test]
fn nogit_dirs_estimated_separately() {
    let e = Env::new();
    let (da, db) = (e.work().join("nogit-a"), e.work().join("nogit-b"));
    for d in [&da, &db] {
        std::fs::create_dir_all(d).unwrap();
    }
    let (a, b) = mem_after_history(&e, &da, &db);
    assert!(a >= 1000, "第一个目录按自己的 1G 实测记账：{a}MB");
    assert!(b < 600, "CASE-EST-19 第二个目录按自己的 50M 实测记账：{b}MB（第一个 {a}MB）");
}

// CASE-EST-20
#[test]
fn new_command_borrows_similar_commands() {
    let e = Env::new();
    assert_eq!(e.aq(&["run", "--", "fake-task", "--mem", "300M", "--secs", "0"]).status(), "ok");
    // 同一工具、没跑过的参数：签名不同、同类相同 → 借同类的 300M 实测，而不是首次见到
    let r = e.aq(&["run", "--", "fake-task", "--mem", "10M", "--secs", "0", "--exit", "0"]);
    assert_eq!(r.status(), "ok", "{}", r.stdout);
    let peak = e.q_i64("SELECT peak_mem_mb FROM executions ORDER BY submitted_at LIMIT 1");
    assert_eq!(mem_of(&e, &r.id()), (peak as f64 * 1.2).ceil() as i64, "同类只有 1 次实测：峰值 × 1.2");
    let human = e.aq(&["status", &r.id(), "--human"]).stdout;
    assert!(human.contains("estimate from similar commands (fake-task, 1 runs)"), "{human}");
}
