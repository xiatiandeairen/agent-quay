use super::*;

fn s(mem_gb: i64, dur: i64) -> Sample {
    Sample { peak_mem_mb: mem_gb * 1024, duration_s: dur, cpu_avg_cores: 3.0, usable_for_duration: true }
}

// CASE-EST-5
#[test]
fn single_sample_times_1_2() {
    let e = from_history(&[s(5, 100)], &Limits::default()).unwrap();
    assert_eq!(e.res.mem_mb, (5.0f64 * 1024.0 * 1.2).ceil() as i64);
    assert_eq!(e.source, Source::Measured);
}

// CASE-EST-5
#[test]
fn weighted_p90_times_1_1() {
    // 时间顺序 4、4、5、6、9G，最新的是 9G。newest_first = 9,6,5,4,4
    let samples: Vec<Sample> = [9, 6, 5, 4, 4].iter().map(|g| s(*g, 100)).collect();
    let e = from_history(&samples, &Limits::default()).unwrap();
    // 权重 1, .8, .64, .512, .4096；总和 3.3616；p90 目标 3.025；
    // 升序累计：4G .9216 → 5G 1.5616 → 6G 2.3616 → 9G 3.3616 ≥ 3.025 → 9G
    assert_eq!(e.res.mem_mb, (9.0f64 * 1024.0 * 1.1).ceil() as i64);
}

// CASE-EST-5
#[test]
fn recent_growth_dominates() {
    let mut v: Vec<Sample> = (0..3).map(|_| s(8, 100)).collect();
    v.extend((0..10).map(|_| s(4, 100)));
    let e = from_history(&v, &Limits::default()).unwrap();
    assert!(e.res.mem_mb as f64 >= 8.8 * 1024.0 - 1.0);
}

// CASE-EST-5
#[test]
fn fast_failure_excluded_from_duration_not_memory() {
    let mut v = vec![Sample { duration_s: 2, peak_mem_mb: 12 * 1024, ..s(1, 2) }];
    v.extend((0..4).map(|_| s(4, 300)));
    let e = from_history(&v, &Limits::default()).unwrap();
    assert_eq!(e.est_s, 300);
    assert!(e.res.mem_mb >= 12 * 1024);
}

// CASE-EST-5
#[test]
fn interrupted_not_counted_for_duration() {
    let v = vec![Sample { usable_for_duration: false, duration_s: 5000, ..s(4, 5000) }, s(4, 100)];
    assert_eq!(from_history(&v, &Limits::default()).unwrap().est_s, 100);
}

// CASE-EST-11
#[test]
fn heavy_by_weighted_majority_of_cpu() {
    let light = Sample { cpu_avg_cores: 1.7, ..s(1, 45) };
    let cold = Sample { cpu_avg_cores: 3.5, ..s(3, 415) };
    let lim = Limits::default();
    // 真实 App：最近两次增量（1.7、1.8 核）+ 更早一次全量（3.5 核）→ 轻，增量编译不去排重任务名额
    assert!(!from_history(&[light, Sample { cpu_avg_cores: 1.8, ..light }, cold], &lim).unwrap().res.heavy);
    // 最新一次重、之前 3 次轻：1 / (1+0.8+0.64+0.512) 不过半 → 仍轻（CASE-EST-11 第一段）
    assert!(!from_history(&[cold, light, light, light], &lim).unwrap().res.heavy);
    // 最近两次都重：1.8 > 1.152 → 重（CASE-EST-11 第二段）
    assert!(from_history(&[cold, cold, light, light, light], &lim).unwrap().res.heavy);
    // 一直都是轻的 → 轻
    assert!(!from_history(&[light; 5], &lim).unwrap().res.heavy);
}

// CASE-EST-13
#[test]
fn first_seen_is_light_without_history() {
    let e = first_seen(&MachineHistory::default(), &Limits::default());
    assert!(!e.res.heavy);
    assert_eq!(e.res.mem_mb, FIRST_SEEN_MEM_MB);
    assert_eq!(e.timeout_s, 7200);
    assert_eq!(e.source, Source::FirstSeen);
}

// CASE-EST-13
#[test]
fn first_seen_uses_machine_p90() {
    let h = MachineHistory { peaks_mb: (1..=10).map(|g| g * 100).collect(), durations_s: vec![100; 10] };
    let e = first_seen(&h, &Limits::default());
    assert_eq!(e.res.mem_mb, 900, "全机实测峰值 p90");
    assert!(!e.res.heavy);
    assert_eq!(e.est_s, 100);
}

// CASE-EST-4
#[test]
fn timeout_bounds() {
    let l = Limits::default();
    assert_eq!(timeout_for(10, &l), 1800);
    assert_eq!(timeout_for(1000, &l), 3000);
    assert_eq!(timeout_for(10_000, &l), 7200);
}

fn light(mem_mb: i64, dur: i64) -> Sample {
    Sample { peak_mem_mb: mem_mb, duration_s: dur, cpu_avg_cores: 0.5, usable_for_duration: true }
}

// CASE-EST-20
#[test]
fn first_run_borrows_family_p90_but_not_its_timeout() {
    // 本命令没有实测，同类（xcodebuild build）p90 为 10G、多数 ≥ 2 核
    let fam: Vec<Sample> = (0..5).map(|_| s(10, 300)).collect();
    let e = estimate(&[], &fam, &MachineHistory::default(), &Limits::default());
    assert_eq!(e.source, Source::Family);
    assert_eq!(e.res.mem_mb, (10.0f64 * 1024.0 * 1.1).ceil() as i64, "同类 p90 × 1.1");
    assert!(e.res.heavy, "按同类判重");
    assert_eq!(e.est_s, 300, "时长借同类");
    assert_eq!(e.timeout_s, 7200, "超时不借同类，取上限");
    assert_eq!(e.known_est_s(), Some(300));
}

// CASE-EST-20
#[test]
fn own_samples_win_from_three_runs() {
    let fam: Vec<Sample> = (0..5).map(|_| s(10, 300)).collect();
    let own2 = [light(200, 5), light(200, 5)];
    let mut fam_with_own = own2.to_vec();
    fam_with_own.extend(fam.iter().copied());
    let e = estimate(&own2, &fam_with_own, &MachineHistory::default(), &Limits::default());
    assert_eq!(e.source, Source::Family, "不到 3 次仍借同类");
    assert_eq!(e.timeout_s, 1800, "超时按本命令自己的实测");
    let own3 = [light(200, 5), light(200, 5), light(200, 5)];
    let e = estimate(&own3, &fam_with_own, &MachineHistory::default(), &Limits::default());
    assert_eq!(e.source, Source::Measured);
    assert_eq!(e.res.mem_mb, (200.0f64 * 1.1).ceil() as i64, "本命令 p90 × 1.1");
    assert!(!e.res.heavy);
}

// CASE-EST-20
#[test]
fn family_of_only_itself_counts_as_own_and_none_is_first_seen() {
    let own = [light(200, 5)];
    let e = estimate(&own, &own, &MachineHistory::default(), &Limits::default());
    assert_eq!(e.source, Source::Measured, "同类里只有本命令：按本命令");
    assert_eq!(e.res.mem_mb, 240);
    let e = estimate(&[], &[], &MachineHistory::default(), &Limits::default());
    assert_eq!(e.source, Source::FirstSeen);
    assert_eq!(e.known_est_s(), None, "首次见到的预计时长不作数");
}
