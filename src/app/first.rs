//! aq first：用户点名把排队的一项排到最前，或撤回。只改先后，不打断正在跑的，不改已等的时间。

use aq_core::model::{exit, ExecStatus, HoldStatus};
use aq_core::order::{next_first_at, order, Waiter};
use aq_store::{Conn, ExecRow, HoldRow, Store};
use serde_json::{json, Value};

use super::ctx::Ctx;
use super::error::{AppError, AppResult};
use super::{check, view};

/// 还在排队的执行和还没分到设备的借用；在建设备的已经轮到了，不算。
pub fn waiters(execs: &[ExecRow], holds: &[HoldRow], allocated: impl Fn(&str) -> bool) -> Vec<Waiter> {
    let execs = execs.iter().filter(|e| e.status == ExecStatus::Queued);
    let holds = holds.iter().filter(|h| h.status == HoldStatus::Waiting && !allocated(&h.id));
    execs
        .map(|e| Waiter { id: e.id.clone(), at: e.submitted_at, first_at: e.first_at })
        .chain(holds.map(|h| Waiter { id: h.id.clone(), at: h.requested_at, first_at: h.first_at }))
        .collect()
}

fn queue(c: &Conn) -> AppResult<Vec<Waiter>> {
    let devs = aq_store::devices(c)?;
    Ok(waiters(&aq_store::active_execs(c)?, &aq_store::active_holds(c)?, |id| devs.iter().any(|d| d.hold_id == id)))
}

/// 不在排队的说清现在是什么状态。
fn not_waiting(c: &Conn, id: &str) -> AppResult<AppError> {
    let exec = aq_store::get_exec(c, id)?.map(|e| e.status.as_str());
    let hold = aq_store::get_hold(c, id)?.map(|h| if h.status == HoldStatus::Waiting { "getting its devices" } else { h.status.as_str() });
    Ok(AppError::Usage(match exec.or(hold) {
        Some(status) => format!("{id} is already {status}; only what still waits can go first"),
        None => format!("no such id: {id}"),
    }))
}

pub fn first(ctx: &Ctx, store: &mut Store, id: &str, undo: bool) -> AppResult<(Value, i32)> {
    let done = check::tx(store, |c, seen| {
        check::check_in(ctx, c, seen, None)?;
        match move_in(ctx, c, id, undo) {
            // 拒绝时什么都没写；事务照常提交，否则上面检查收回的借用跟着回滚
            Err(e @ AppError::Usage(_)) => Ok(Err(e)),
            done => done.map(Ok),
        }
    })?;
    Ok((done?, exit::DONE))
}

fn move_in(ctx: &Ctx, c: &Conn, id: &str, undo: bool) -> AppResult<Value> {
    let q = queue(c)?;
    if !q.iter().any(|w| w.id == id) {
        return Err(not_waiting(c, id)?);
    }
    let at = (!undo).then(|| next_first_at(&q, ctx.now()));
    if !(aq_store::set_exec_first(c, id, at)? || aq_store::set_hold_first(c, id, at)?) {
        return Err(not_waiting(c, id)?);
    }
    ctx.log_note(id, if undo { "aq first --undo: back to its place by arrival" } else { "aq first: moved to the front of the queue" });
    let place = order(queue(c)?).iter().position(|x| x == id).map(|i| i + 1);
    let mut v = match (aq_store::get_exec(c, id)?, aq_store::get_hold(c, id)?) {
        (Some(e), _) => view::exec_json(ctx, &e, None),
        (None, Some(h)) => view::hold_json(&h, &[], None),
        (None, None) => json!({"id": id}),
    };
    v["place"] = json!(place);
    v["first"] = json!(!undo);
    Ok(v)
}
