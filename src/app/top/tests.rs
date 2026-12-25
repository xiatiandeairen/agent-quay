use super::*;

fn row(id: &str, status: &str, what: &str, note: &str) -> Row {
    Row { id: id.into(), status: status.into(), secs: 75, what: what.into(), note: note.into() }
}

fn frame() -> Frame {
    Frame {
        running: 1,
        queued: 1,
        held: 1,
        cpu_pct: 97,
        mem_pct: 40,
        disk_pct: 85,
        heavy_used: 1,
        heavy_slots: 2,
        pressure: Pressure::Normal,
        swapping: false,
        tasks: vec![
            Task {
                row: row("ex_01m7ngpn0nz24jpj1bwqs808jc", "running", "./build.sh", "estimate: measured"),
                wait: vec![],
                spot: Spot::default(),
                heavy: Some(true),
            },
            Task {
                row: row("ex_01m7ngpn0nz24jpj1bwqw589x0", "queued", "./test.sh", "wait: heavy slot"),
                wait: vec!["heavy slot".into()],
                spot: Spot::default(),
                heavy: None,
            },
        ],
        holds: vec![Hold {
            row: row("hd_01m7nh7rvj937frahkt556b2qw", "held", "ios-sim 770B7751", "owner pid 3746"),
            what: "ios-sim 770B7751".into(),
            owner_pid: Some(3746),
            devices: vec![],
            accounts: vec![],
            wait: vec![],
            spot: Spot::default(),
        }],
    }
}

#[test]
fn frame_shows_gauges_and_one_row_per_object() {
    let s = render(&frame(), 120, false);
    assert!(!s.contains('\x1b'), "不着色时没有控制码：{s}");
    assert!(s.starts_with("aq · running 1 · queued 1 · held 1"));
    let cpu = s.lines().find(|l| l.starts_with("CPU")).unwrap_or_default();
    assert!(cpu.contains(&format!("[{}{}]", "█".repeat(19), "░")) && cpu.contains("MEM"), "宽屏两个仪表一行：{cpu}");
    assert!(s.contains(&format!("[{}{}]   1/2", "█".repeat(10), "░".repeat(10))), "重任务名额条：{s}");
    assert!(s.contains("ex_s808jc") && s.contains("1:15") && s.contains("wait: heavy slot"), "{s}");
    assert!(s.contains("hd_56b2qw") && s.contains("ios-sim 770B7751") && s.contains("owner pid 3746"), "{s}");
}

#[test]
fn json_device_id_is_null_until_created() {
    let mut f = frame();
    f.holds[0].devices = vec![("ios-sim".into(), String::new()), ("browser".into(), "aq-1".into())];
    assert_eq!(to_json(&f)["holds"][0]["devices"], json!([{"type": "ios-sim", "id": null}, {"type": "browser", "id": "aq-1"}]));
}

#[test]
fn narrow_terminal_stacks_gauges_and_fits_width() {
    let mut f = frame();
    f.tasks[0].row.what = "xcodebuild -scheme App -destination 'generic/platform=iOS Simulator' build".into();
    let s = render(&f, 60, false);
    assert!(s.lines().all(|l| l.chars().count() <= 60), "每行不超过终端宽度：\n{s}");
    assert!(s.lines().any(|l| l.starts_with("CPU") && !l.contains("MEM")), "窄屏一个仪表一行：\n{s}");
    assert!(s.contains("xcodebuild -…") && s.contains('…'), "长命令截断：\n{s}");
    let empty = Frame { tasks: vec![], holds: vec![], ..frame() };
    let e = render(&empty, 60, false);
    assert!(e.contains("no tasks") && e.contains("nothing borrowed"), "{e}");
}

#[test]
fn color_marks_status_and_high_usage() {
    let s = render(&frame(), 120, true);
    assert!(s.contains("\x1b[31m█"), "CPU 97% 标红：{s:?}");
    assert!(s.contains("\x1b[33m█"), "磁盘 85% 标黄：{s:?}");
    assert!(s.contains("\x1b[32mrunning") && s.contains("\x1b[33mqueued") && s.contains("\x1b[36mheld"), "{s:?}");
}
