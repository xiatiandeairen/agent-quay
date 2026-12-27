//! aq run：定位 → 指纹 → 事务里检查、入队并拉起 runner → 等待。

use std::os::unix::process::CommandExt;
use std::time::{Duration, Instant};

use aq_core::ports::{Clock, Git};
use aq_core::signature::{profile_key, signature, slot_query};
use aq_store::{NewExec, Store};
use aq_sys::lock::inheritable;
use serde_json::Value;

use super::ctx::Ctx;
use super::error::{AppError, AppResult};
use super::{check, spawn, view};

pub struct RunArgs {
    pub wait_s: Option<u64>,
    pub argv: Vec<String>,
}

/// 任务里面又调用 aq run：直接执行、不排队，资源算在外层头上。
pub fn nested(argv: &[String]) -> i32 {
    let Some((prog, args)) = argv.split_first() else { return 3 };
    let err = std::process::Command::new(prog).args(args).exec();
    eprintln!("aq: cannot execute {prog}: {err}");
    127
}

pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", ulid::Ulid::generate().to_string().to_lowercase())
}

struct Located {
    cwd: String,
    fingerprint: Option<String>,
    profile_key: String,
    /// 要用的编译槽（经 agb 编译才有）；问不到时是原因。
    slot: Result<Option<String>, String>,
}

fn locate(ctx: &Ctx, a: &RunArgs) -> AppResult<Located> {
    let cwd = std::env::current_dir().map_err(|e| AppError::Fatal(format!("cannot read the current directory: {e}")))?;
    let cwd = cwd.to_string_lossy().into_owned();
    let repo = ctx.git.locate(&cwd).ok().flatten();
    let sig = signature(&a.argv);
    let (repo_key, fp) = match &repo {
        Some(r) => (r.common_dir.clone(), r.fingerprint.clone()),
        None => (cwd.clone(), None),
    };
    let slot = slot_query(&a.argv).map_or(Ok(None), |q| aq_sys::agb::build_slot(&cwd, &q));
    Ok(Located { profile_key: profile_key(&repo_key, &sig), cwd, fingerprint: fp, slot })
}

/// 提交：返回执行 id。先拿锁再提交，提交后再拉 runner：
/// 检查永远不会把「刚拉起还没拿锁」的 runner 当成已消失；提交后、拉起前被杀，锁随进程释放，下次检查会重拉。
fn submit(ctx: &Ctx, store: &mut Store, a: &RunArgs, l: &Located) -> AppResult<String> {
    let (id, lock) = store.tx(|c| {
        check::check_submitting(ctx, c, None, &a.argv)?;
        let id = new_id("ex");
        let n = NewExec {
            id: &id,
            cwd: &l.cwd,
            argv: &a.argv,
            profile_key: &l.profile_key,
            fingerprint: l.fingerprint.as_deref(),
            submitted_at: ctx.clock.now_ms(),
        };
        aq_store::insert_exec(c, &n)?;
        let lock = aq_sys::lock::try_lock_path(&ctx.dirs.lock_file(&id)).map_err(AppError::Fatal)?;
        let lock = lock.ok_or_else(|| AppError::Fatal(format!("lock of the new execution is taken: {id}")))?;
        Ok::<_, AppError>((id, lock))
    })?;
    // 在拉起 runner 之前写好：只有它自己的 runner 会放行它
    let recorded = l.slot.clone().and_then(|k| k.map_or(Ok(()), |k| std::fs::write(ctx.dirs.slot_file(&id), k).map_err(|e| e.to_string())));
    if let Err(e) = recorded {
        ctx.log_note(&id, &format!("its build slot is unknown ({e}); if it needs one it waits inside agb"));
    }
    ctx.log_transition(&id, "", "queued", "submitted");
    let fd = inheritable(&lock).map_err(AppError::Fatal)?;
    spawn::runner(ctx, &id, fd)?;
    Ok(id)
}

pub fn run(ctx: &Ctx, store: &mut Store, a: &RunArgs) -> AppResult<(Value, i32)> {
    if a.argv.is_empty() {
        return Err(AppError::Usage("missing command: write aq run -- <command> [args...]".into()));
    }
    let l = locate(ctx, a)?;
    let id = submit(ctx, store, a, &l)?;
    let wait = Duration::from_secs(a.wait_s.unwrap_or(ctx.tuning.default_wait_s));
    let (v, code) = wait_exec(ctx, store, &id, Instant::now() + wait)?;
    Ok((v, code))
}

/// 每隔 poll 读一次库，直到结束或到期限。
pub fn wait_exec(ctx: &Ctx, store: &Store, id: &str, deadline: Instant) -> AppResult<(Value, i32)> {
    let mut round = 0;
    loop {
        let e = aq_store::get_exec(store.conn(), id)?.ok_or_else(|| AppError::Usage(format!("no such execution: {id}")))?;
        if e.status.is_terminal() || Instant::now() >= deadline {
            let soonest = super::status::soonest_free_s(ctx, store)?;
            return Ok((view::exec_json(ctx, &e, soonest), e.status.exit_code()));
        }
        ctx.pace(round, Some(deadline));
        round += 1;
    }
}
