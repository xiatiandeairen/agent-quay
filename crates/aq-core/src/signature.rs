//! 命令签名与评估键。

/// 去掉每次都会变的部分（绝对路径、临时目录、设备 id、长数字），让本质相同的命令共用实测。
/// 被执行的程序或脚本是绝对路径时保留文件名（`<路径>/build.sh`）：不同脚本不共用实测。
pub fn signature(argv: &[String]) -> String {
    let progs = program_positions(argv);
    argv.iter()
        .enumerate()
        .map(|(i, a)| match a.rsplit('/').next() {
            Some(name) if progs.contains(&i) && is_path(a) && !name.is_empty() => format!("<路径>/{name}"),
            _ => normalize_token(a),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const INTERPRETERS: [&str; 7] = ["sh", "bash", "zsh", "python", "python3", "ruby", "node"];

/// 被执行的程序所在位置：跳过开头的 env 和 KEY=VALUE；解释器后面第一个不以 - 开头的参数是脚本，也算。
fn program_positions(argv: &[String]) -> Vec<usize> {
    let Some(p) = argv.iter().position(|a| a != "env" && !a.contains('=')) else { return vec![] };
    let name = argv[p].rsplit('/').next().unwrap_or("");
    let script = INTERPRETERS.contains(&name).then(|| argv[p + 1..].iter().position(|a| !a.starts_with('-'))).flatten();
    // `sh -c '…'` 的 -c 后面是代码不是脚本
    let inline = argv[p + 1..].iter().any(|a| a == "-c");
    [Some(p), script.filter(|_| !inline).map(|s| p + 1 + s)].into_iter().flatten().collect()
}

/// 命令直接就是 `agb …`（前面可以有 env 和它的 KEY=VALUE）时，问 agb 它要用哪个编译槽的命令：`agb slots for …`。
/// 进不进槽、同一个项目怎么认都由 agb 答，这里不抄它的规则。脚本里面再调 agb 的认不出：照旧放行，由 agb 自己排。
pub fn slot_query(argv: &[String]) -> Option<Vec<String>> {
    let mut at = 0;
    if matches!(argv.first()?.as_str(), "env" | "/usr/bin/env") {
        at = 1;
        while let Some(a) = argv.get(at).filter(|a| matches!(a.as_str(), "-i" | "-u") || is_assignment(a)) {
            at += if a == "-u" { 2 } else { 1 }; // -u 后面跟着变量名
        }
    }
    argv.get(at).filter(|a| a.rsplit('/').next() == Some("agb"))?;
    let (ours, asked) = argv.split_at(at + 1);
    Some([ours, &["slots".into(), "for".into()], asked].concat())
}

fn normalize_token(t: &str) -> String {
    if is_path(t) {
        return "<路径>".into();
    }
    // key=value 形式（如 -destination 'platform=iOS Simulator,id=ABCD-…'）逐段处理
    if t.contains('=') || t.contains(',') {
        return t
            .split(',')
            .map(|part| match part.split_once('=') {
                Some((k, v)) => format!("{k}={}", normalize_value(v)),
                None => normalize_value(part),
            })
            .collect::<Vec<_>>()
            .join(",");
    }
    normalize_value(t)
}

fn normalize_value(v: &str) -> String {
    if is_path(v) {
        "<路径>".into()
    } else if is_device_id(v) {
        "<id>".into()
    } else if v.len() >= 5 && v.chars().all(|c| c.is_ascii_digit()) {
        "<n>".into()
    } else {
        v.to_string()
    }
}

fn is_path(t: &str) -> bool {
    t.starts_with('/') || t.starts_with("~/")
}

/// UUID（模拟器）或 00008150-… 形式的真机 UDID。
fn is_device_id(v: &str) -> bool {
    let hexish = v.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    hexish && v.contains('-') && v.len() >= 20
}

fn hex(h: blake3::Hash, n: usize) -> String {
    h.to_hex().as_str()[..n].to_string()
}

/// 实测按「仓库 + 命令签名」归类；同一仓库的所有 worktree 共用（repo_key 是 git common dir）。
pub fn profile_key(repo_key: &str, signature: &str) -> String {
    let mut h = blake3::Hasher::new();
    h.update(repo_key.as_bytes());
    h.update(b"\0");
    h.update(signature.as_bytes());
    hex(h.finalize(), 32)
}

/// 同类命令没法归类时的记法：等同「没有同类」。
pub const NO_FAMILY: &str = "?";

/// 带子命令或脚本名才算一类的工具；其余只按工具名归类。
const WITH_SUB: [&str; 15] =
    ["cargo", "swift", "npm", "npx", "pnpm", "gradle", "gradlew", "just", "make", "python3", "python", "bash", "sh", "uv", "node"];

/// 同类归一：命令第一次出现时借同类的实测估内存。全机共用，不分仓库。
/// 去掉 `VAR=值`、`env`、`agb`/`agbx` 包装后取「工具 + 第一个非选项参数」；xcodebuild 按参数里有没有 test、build 归三类。
/// 规则与 2026-12 调度模拟（aq-audit/sim/common.py `family`）一致，模拟结论依赖它，改动要重跑模拟。
pub fn family(argv: &[String]) -> String {
    let base = |a: &str| a.rsplit('/').next().unwrap_or(a).to_string();
    let s: Vec<&String> = argv.iter().filter(|a| !is_assignment(a) && !["env", "agb", "agbx"].contains(&base(a).as_str())).collect();
    let Some(p) = s.iter().position(|a| !a.starts_with('-')) else { return NO_FAMILY.into() };
    let tool = base(s[p]);
    let rest = &s[p + 1..];
    if tool == "xcodebuild" {
        let has = |w: &str| rest.iter().any(|a| a.as_str() == w);
        return format!(
            "xcodebuild {}",
            if has("test") {
                "test"
            } else if has("build") {
                "build"
            } else {
                "other"
            }
        );
    }
    if WITH_SUB.contains(&tool.as_str()) {
        let sub = rest.iter().find(|a| !a.starts_with('-')).map(|a| base(a)).unwrap_or_default();
        return format!("{tool} {sub}");
    }
    tool
}

/// `NAME=值`：NAME 以字母或下划线开头，只含字母、数字、下划线。
fn is_assignment(a: &str) -> bool {
    let Some((k, _)) = a.split_once('=') else { return false };
    let mut cs = k.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn signature_strips_volatile_parts() {
        let a = v(&["xcodebuild", "-scheme", "App", "-derivedDataPath", "/private/tmp/s1/dd", "build"]);
        let b = v(&["xcodebuild", "-scheme", "App", "-derivedDataPath", "/private/tmp/s2/dd", "build"]);
        assert_eq!(signature(&a), signature(&b));
        let d1 = v(&["-destination", "platform=iOS Simulator,id=ABADBEDA-1111-2222-3333-444455556666"]);
        let d2 = v(&["-destination", "platform=iOS Simulator,id=00008150-001A2B3C4D5E"]);
        assert_eq!(signature(&d1), signature(&d2));
        assert_ne!(signature(&v(&["-scheme", "App"])), signature(&v(&["-scheme", "Demo"])));
    }

    #[test]
    fn script_name_kept_in_signature() {
        let run = |s: &str| v(&[&format!("/private/tmp/s1/scratchpad/{s}"), "Debug", "/private/tmp/s1/dd"]);
        assert_eq!(signature(&run("build137.sh")), "<路径>/build137.sh Debug <路径>");
        assert_ne!(signature(&run("build137.sh")), signature(&run("verify.sh")), "不同脚本不共用评估");
        let other_session = v(&["/private/tmp/s2/scratchpad/build137.sh", "Debug", "/private/tmp/s2/dd"]);
        assert_eq!(signature(&run("build137.sh")), signature(&other_session), "同一脚本换个会话目录仍共用");
        assert_eq!(signature(&v(&["env", "A=/x/y", "/opt/t/run.sh"])), "env A=<路径> <路径>/run.sh");
        assert_eq!(signature(&v(&["bash", "-x", "/opt/t/run.sh", "/opt/out"])), "bash -x <路径>/run.sh <路径>");
        assert_eq!(signature(&v(&["sh", "-c", "/opt/t/run.sh"])), "sh -c <路径>", "-c 后是代码");
        assert_eq!(signature(&v(&["xcodebuild", "-derivedDataPath", "/tmp/dd"])), "xcodebuild -derivedDataPath <路径>");
    }

    #[test]
    fn asks_only_commands_that_are_agb_itself() {
        let q = |a: &[&str]| slot_query(&v(a)).map(|q| q.join(" "));
        assert_eq!(q(&["agb", "cargo", "test", "--", "x"]).as_deref(), Some("agb slots for cargo test -- x"));
        assert_eq!(q(&["/opt/bin/agb", "xcodebuild", "-list"]).as_deref(), Some("/opt/bin/agb slots for xcodebuild -list"));
        let env = q(&["env", "-u", "HTTP_PROXY", "-i", "A=1", "agb", "cargo", "check"]);
        assert_eq!(env.as_deref(), Some("env -u HTTP_PROXY -i A=1 agb slots for cargo check"), "在同样的环境里问");
        let no: [&[&str]; 7] = [
            &["xcodebuild", "-scheme", "A", "build"],
            &["bash", "b.sh", "agb", "cargo", "build"],
            &["echo", "agb"],
            &["agbx"],
            &["A=1", "agb", "cargo", "run"],
            &["env", "-u"],
            &[],
        ];
        for a in no {
            assert_eq!(q(a), None, "{a:?}");
        }
    }

    #[test]
    fn family_groups_by_tool_and_subcommand() {
        let f = |s: &[&str]| family(&v(s));
        assert_eq!(
            f(&["agb", "xcodebuild", "-workspace", "R100.xcworkspace", "-scheme", "NewDemo", "ARCHS=arm64", "build"]),
            "xcodebuild build"
        );
        assert_eq!(f(&["xcodebuild", "-scheme", "A", "-destination", "id=X", "test"]), "xcodebuild test");
        assert_eq!(f(&["xcodebuild", "-list"]), "xcodebuild other");
        assert_eq!(f(&["env", "RUST_LOG=1", "cargo", "+nightly", "test", "-p", "x"]), "cargo +nightly");
        assert_eq!(f(&["/usr/bin/python3", "-u", "/opt/tools/check.py"]), "python3 check.py");
        assert_eq!(f(&["bash", "-c", "echo hi"]), "bash echo hi");
        assert_eq!(f(&["/opt/t/run.sh", "Debug"]), "run.sh");
        assert_eq!(f(&["just"]), "just ");
        assert_eq!(f(&["FOO=1"]), NO_FAMILY);
        assert_eq!(f(&[]), NO_FAMILY);
    }
}
