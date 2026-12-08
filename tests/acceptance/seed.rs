//! 往测试账本里预填实测：设定一条命令按重任务还是轻任务、记多少内存，走正式的估算路径。

use std::path::Path;

use crate::support::Env;

impl Env {
    /// 在账本里预填一次 1 分钟前结束的实测，让之后在 cwd 提交的同一条命令按它记账：重任务按平均 4 核、
    /// 轻任务按 0.1 核；1 次实测时内存按峰值 × 1.2 记账，这里由 mem_mb 反推峰值。
    /// 同一条命令只填一次。账本里有了这次实测，首次见到的其他命令也按全机实测的中位数记内存。
    pub fn seed(&self, cwd: &Path, argv: &[&str], heavy: bool, mem_mb: i64) {
        if !self.state().join("aq.db").exists() {
            self.aq(&["status"]);
        }
        let cwd = std::fs::canonicalize(cwd).expect("cwd");
        // 与 aq 一致：在 git 里按 common dir（同一仓库的各 worktree 共用），否则按目录本身
        let common = crate::support::git(&cwd, &["rev-parse", "--git-common-dir"]);
        let repo_key = match common.trim() {
            "" => cwd.clone(),
            c => std::fs::canonicalize(cwd.join(c)).expect("git common dir"),
        };
        let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
        let key = aq_core::signature::profile_key(&repo_key.to_string_lossy(), &aq_core::signature::signature(&argv));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("clock").as_millis() as i64;
        let (start, end) = (now - 61_000, now - 1_000);
        if self.q_i64(&format!("SELECT count(*) FROM executions WHERE profile_key = '{key}' AND id LIKE 'ex_seed%'")) > 0 {
            return; // 同一条命令只预填一次，再填会把 1 次实测变成多次、改变记账
        }
        let id = format!("ex_seed{}", self.q_i64("SELECT count(*) FROM executions"));
        let (cwd, argv) = (cwd.to_string_lossy().into_owned(), serde_json::to_string(&argv).expect("argv"));
        let (heavy, peak, cores) = (heavy as i64, mem_mb * 5 / 6, if heavy { 4.0 } else { 0.1 });
        let args: [&dyn aq_store::ToSql; 10] = [&id, &cwd, &argv, &key, &heavy, &mem_mb, &start, &end, &peak, &cores];
        self.db()
            .execute(
                "INSERT INTO executions (id, status, cwd, argv, profile_key, heavy, mem_mb, timeout_s, submitted_at, started_at, finished_at, \
                 exit_code, peak_mem_mb, cpu_avg_cores) VALUES (?1, 'ok', ?2, ?3, ?4, ?5, ?6, 1800, ?7, ?7, ?8, 0, ?9, ?10)",
                &args[..],
            )
            .expect("seed");
    }
}
