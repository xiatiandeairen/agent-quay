//! 编译工具 agb：问它一条命令要用哪个编译槽。每个项目一个槽，同一时刻只编一个。

use std::path::Path;
use std::time::Duration;

use crate::cmd::{run, Call};

/// 问的时候只跑几条 git，平时几十毫秒；机器很忙时也不能让提交一直等。
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

/// `query` 见 `aq_core::signature::slot_query`，在提交的目录里跑。Ok(None)：不占槽。
/// Err：问不到（agb 太旧、没装，或它不肯编这条），照常放行，由 agb 自己排、自己报错。
pub fn build_slot(cwd: &str, query: &[String]) -> Result<Option<String>, String> {
    let out = run(&Call { argv: query, cwd: Some(Path::new(cwd)), env: &[], stdin: None, timeout: ANSWER_WITHIN })?;
    if out.status != 0 {
        // 只记退出码：它的报错里可能带着命令的参数（令牌），原因它编译时自己会再说
        return Err(format!("agb exited with {}", out.status));
    }
    let answer = String::from_utf8_lossy(&out.stdout);
    let name = answer.trim_end_matches('\n');
    if name.contains(|c: char| c.is_control()) {
        return Err("agb answered more than a slot name".into());
    }
    Ok(Some(name.to_string()).filter(|n| !n.is_empty()))
}
