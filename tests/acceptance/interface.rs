//! 对外接口基线：帮助文本、退出码、JSON 里的枚举值汇成 tests/acceptance/interface.txt。
//! 这里变了说明调用方看到的东西变了：同一个改动里要改 skills/agent-quay/SKILL.md（AGENTS.md「对外命令、输出、退出码」）。
//! 有意改接口时用 AQ_UPDATE_INTERFACE=1 跑这个测试重新生成，再改 SKILL.md。

use aq_core::model::{exit, DeviceType, ExecStatus, HoldStatus, Reason, ReclaimReason};
use std::fmt::Write as _;
use std::process::Command;

use crate::support::AQ;

fn help(args: &[&str]) -> String {
    let o = Command::new(AQ).args(args).arg("--help").env_remove("AQ_STATE_DIR").output().unwrap();
    assert!(o.status.success(), "aq {args:?} --help 失败");
    String::from_utf8(o.stdout).unwrap()
}

/// 顶层帮助里 Commands: 段列出的子命令（不含 help）。
fn subcommands(top: &str) -> Vec<String> {
    top.lines()
        .skip_while(|l| !l.starts_with("Commands:"))
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .filter_map(|l| l.split_whitespace().next())
        .filter(|c| *c != "help")
        .map(String::from)
        .collect()
}

fn values<T: std::fmt::Display>(all: &[T]) -> String {
    all.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
}

fn render() -> String {
    let mut s = String::from("# aq 对外接口基线（tests/acceptance/interface.rs 生成，不要手改）\n");
    let top = help(&[]);
    let _ = write!(s, "\n## aq --help\n\n{top}");
    for c in subcommands(&top) {
        let _ = write!(s, "\n## aq {c} --help\n\n{}", help(&[&c]));
    }
    let codes = [
        ("DONE", exit::DONE),
        ("FAILED", exit::FAILED),
        ("PENDING", exit::PENDING),
        ("USAGE", exit::USAGE),
        ("RETRY", exit::RETRY),
        ("HUMAN", exit::HUMAN),
    ];
    s.push_str("\n## exit codes\n\n");
    for (n, c) in codes {
        let _ = writeln!(s, "{c} {n}");
    }
    s.push_str("\n## enum values\n\n");
    let _ = writeln!(s, "status (run): {}", values(ExecStatus::ALL));
    let _ = writeln!(s, "status (hold): {}", values(HoldStatus::ALL));
    let _ = writeln!(s, "device: {}", values(DeviceType::ALL));
    let _ = writeln!(s, "reason: {}", values(Reason::ALL));
    let _ = writeln!(s, "reclaim reason: {}", values(ReclaimReason::ALL));
    s
}

// 对外接口基线（规则 contract/interface-baseline）
#[test]
fn av_interface_baseline_interface_matches_baseline() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/acceptance/interface.txt");
    let now = render();
    if std::env::var_os("AQ_UPDATE_INTERFACE").is_some() {
        std::fs::write(&path, &now).unwrap();
    }
    let base = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(base == now, "对外接口和 tests/acceptance/interface.txt 不一致：有意改接口就用 AQ_UPDATE_INTERFACE=1 重新生成，并在同一个改动里改 skills/agent-quay/SKILL.md\n--- 现在 ---\n{now}");
}
