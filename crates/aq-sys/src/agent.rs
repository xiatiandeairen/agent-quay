//! 认出调用方 agent，并查「已验证 agent 表」。
//! 环境变量识别交给 is-ai-agent；只有表里的 agent 才按它的会话主进程认借用者。

use is_ai_agent::AgentId;

/// 已验证 agent 表的一行。
pub struct Verified {
    /// 会话主进程的 argv[0]（Claude Code 的进程名是版本号，只有 argv[0] 是 claude）。
    pub argv0: String,
}

/// 按本进程的环境变量认出调用方 agent；认不出或不在已验证表里返回 None。
/// 测试用 AQ_T_AGENT_ARGV0 把会话主进程的 argv[0] 换成假进程名。
pub fn verified() -> Option<Verified> {
    let argv0 = match is_ai_agent::detect()?.id {
        AgentId::ClaudeCode => "claude",
        AgentId::Codex => "codex",
        _ => return None,
    };
    let argv0 = std::env::var("AQ_T_AGENT_ARGV0").unwrap_or_else(|_| argv0.into());
    Some(Verified { argv0 })
}
