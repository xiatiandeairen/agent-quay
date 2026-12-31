//! run 的 runner：评估 → 排队 → 闸门启动 → 监视 → 结束。

use std::fs::File;

use aq_core::admit::{unschedulable, Demand, Via};
use aq_core::model::ExecStatus;
use aq_core::ports::Procs;
use aq_store::{ExecRow, Finish, Store};
use aq_sys::spawn::{spawn_gated, Gate, Launch};

use super::ctx::{timed, Ctx};
use super::error::{AppError, AppResult};
use super::monitor::{watch, Outcome};
use super::usage::InUse;
use super::waited::Waited;
use super::{check, estimate};

/// 验收用的崩溃注入点：AQ_TEST_CRASH_AT 等于该点名字时 runner 立即异常退出，模拟 kill -9。
fn crash_point(name: &str) {
    if std::env::var("AQ_TEST_CRASH_AT").is_ok_and(|v| v == name) {
        std::process::abort();
    }
}

enum Step {
    Started(Box<Gate>, Via),
    Stop,
    /// 没放行：在等的资源类，只因排头预留没放行时另带排头 id。
    Wait {
        kinds: Vec<String>,
        head: Option<String>,
    },
}

/// 提交前先在事务里读（等提交方提交），读不到或已结束就退出。
fn load(store: &mut Store, id: &str) -> AppResult<Option<ExecRow>> {
    store.tx(|c| Ok::<_, AppError>(aq_store::get_exec(c, id)?))
}

/// 返回 None 表示已拒绝。
fn evaluate(ctx: &Ctx, store: &mut Store, e: &ExecRow) -> AppResult<Option<()>> {
    let est = estimate::estimate(ctx, store, e)?;
    ctx.log_note(
        &e.id,
        &format!("estimate from {}: heavy {}, mem {}MB, timeout {}s", est.source.label(), est.res.heavy, est.res.mem_mb, est.timeout_s),
    );
    if let Some(why) = unschedulable(&Demand::Exec(est.res), &ctx.config.cap) {
        if store.tx(|c| aq_store::reject_exec(c, &e.id, ctx.now()))? {
            ctx.log_transition(&e.id, "queued", "rejected", &why);
        }
        return Ok(None);
    }
    store.tx(|c| aq_store::set_estimate(c, &e.id, &est.res, est.known_est_s(), est.timeout_s))?;
    Ok(Some(()))
}

fn try_start(ctx: &Ctx, c: &aq_store::Conn, seen: &InUse, e: &ExecRow) -> AppResult<Step> {
    let ck = check::check_in(ctx, c, seen, Some(&e.id))?;
    let Some(now_row) = aq_store::get_exec(c, &e.id)? else { return Ok(Step::Stop) };
    if now_row.status != ExecStatus::Queued {
        return Ok(Step::Stop);
    }
    let adm = &ck.plan.admit;
    let Some(via) = adm.admitted.iter().find(|a| a.id == e.id).map(|a| a.via) else {
        let (kinds, head) = Waited::of(adm, &e.id);
        return Ok(Step::Wait { kinds, head });
    };
    let log = ctx.dirs.log_file(&e.id);
    let env = [("AQ_EXECUTION_ID", e.id.clone())];
    let launch = Launch { exe: &ctx.exe, argv: &e.argv, cwd: std::path::Path::new(&e.cwd), log: &log, env: &env, nice: ctx.config.nice };
    let now = ctx.now();
    let gate = match timed(&ctx.lock_spent.starting, || spawn_gated(&launch)) {
        Ok(g) => g,
        Err(err) => {
            // 起不来（如执行目录已被删）：按命令找不到处理，failed 127，原因写进日志
            let _ = std::fs::write(&log, format!("aq: {err}\n")); // 日志写失败不影响结果
            let me = std::process::id() as i64;
            aq_store::mark_running(c, &e.id, now, me, aq_sys::procs::self_start_ms())?;
            aq_store::finish(
                c,
                &e.id,
                &Finish {
                    status: ExecStatus::Failed,
                    finished_at: now,
                    exit_code: Some(127),
                    peak_mem_mb: 0,
                    cpu_avg_cores: 0.0,
                    content_changed: false,
                },
            )?;
            ctx.log_transition(&e.id, "queued", "failed", &err);
            return Ok(Step::Stop);
        }
    };
    let start = ctx.procs.start_time(gate.pid()).unwrap_or(now);
    ctx.mark_trial(&e.id, via == Via::Trial);
    crash_point("before_commit");
    if !aq_store::mark_running(c, &e.id, now, gate.pid(), start)? {
        return Ok(Step::Stop); // 闸门随 gate 丢弃而关闭，命令从未执行
    }
    Ok(Step::Started(Box::new(gate), via))
}

/// 排队直到放行；返回闸门。
fn queue(ctx: &Ctx, store: &mut Store, e: &ExecRow) -> AppResult<Option<Gate>> {
    let mut round = 0;
    let mut waited = Waited::default();
    loop {
        match check::tx(store, |c, seen| try_start(ctx, c, seen, e))? {
            Step::Started(mut g, via) => {
                crash_point("after_commit");
                g.open().map_err(AppError::Fatal)?;
                waited.log_admitted(ctx, &e.id);
                let why = match via {
                    Via::Normal => "admitted".to_string(),
                    // 只在通道起了作用时记，事后据此统计快命令少等了多少
                    Via::Lane => "admitted via lane (small task, skipped memory pressure and the head's reservation)".to_string(),
                    // 事后按这一行统计试跑了多少、少等了多少
                    Via::Trial => "admitted on trial (short of memory; booked at up to 1024MB until it uses more)".to_string(),
                    // 事后按这一行统计单独放行的次数和已等时长
                    Via::Alone => format!("admitted_alone after {}s waiting for memory", (ctx.now() - e.submitted_at) / 1000),
                };
                ctx.log_transition(&e.id, "queued", "running", &why);
                return Ok(Some(*g));
            }
            Step::Stop => return Ok(None),
            Step::Wait { kinds, head } => {
                waited.add(ctx.now(), kinds, head);
                ctx.pace(round, None);
                round += 1;
            }
        }
    }
}

fn finish(ctx: &Ctx, store: &mut Store, e: &ExecRow, o: &Outcome) -> AppResult<()> {
    let fp_now = aq_core::ports::Git::locate(&ctx.git, &e.cwd).ok().flatten().and_then(|r| r.fingerprint);
    let changed = e.fingerprint.is_some() && fp_now != e.fingerprint;
    let f = Finish {
        status: o.status,
        finished_at: ctx.now(),
        exit_code: o.exit_code,
        peak_mem_mb: o.peak_mem_mb,
        cpu_avg_cores: o.cpu_avg_cores,
        content_changed: changed,
    };
    let removed = store.tx(|c| {
        aq_store::finish(c, &e.id, &f)?;
        Ok::<_, AppError>(aq_store::prune(c, ctx.tuning.keep)?)
    })?;
    ctx.log_transition(&e.id, "running", o.status.as_str(), &o.why);
    for id in removed {
        let _ = std::fs::remove_file(ctx.dirs.log_file(&id)); // 日志可能已被总量清理删掉
    }
    super::logs::enforce_total(ctx, store)?;
    super::sweep::locks(ctx, store)?;
    super::sweep::marks(ctx, store)?;
    Ok(())
}

pub fn run(ctx: &Ctx, store: &mut Store, id: &str, _lock: File) -> AppResult<()> {
    let Some(mut e) = load(store, id)? else { return Ok(()) };
    if e.status != ExecStatus::Queued {
        return Ok(());
    }
    if e.res.is_none() {
        if evaluate(ctx, store, &e)?.is_none() {
            return Ok(());
        }
        let Some(fresh) = load(store, id)? else { return Ok(()) };
        e = fresh;
    }
    execute(ctx, store, &e)
}

fn execute(ctx: &Ctx, store: &mut Store, e: &ExecRow) -> AppResult<()> {
    let id = e.id.as_str();
    let Some(gate) = queue(ctx, store, e)? else { return Ok(()) };
    let Some(row) = aq_store::get_exec(store.conn(), id)? else { return Ok(()) };
    let o = watch(ctx, store, &row, gate)?;
    finish(ctx, store, &row, &o)?;
    ctx.mark_trial(id, false);
    let _ = std::fs::remove_file(ctx.dirs.lock_file(id)); // 已是终态，没人再探测这把锁
    Ok(())
}
