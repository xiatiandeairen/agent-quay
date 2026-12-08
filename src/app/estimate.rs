//! runner 的资源评估：有实测按实测，否则按首次见到立即放行（轻任务、全机实测中位数）。

use aq_core::estimate::{first_seen, from_history, Estimate};
use aq_store::{ExecRow, Store};

use super::ctx::Ctx;
use super::error::AppResult;

pub fn estimate(ctx: &Ctx, store: &mut Store, e: &ExecRow) -> AppResult<Estimate> {
    let hist = aq_store::history(store.conn(), &e.profile_key)?;
    if let Some(est) = from_history(&hist, &ctx.limits) {
        return Ok(est);
    }
    let mh = aq_store::machine_history(store.conn())?;
    Ok(first_seen(&mh, &ctx.limits))
}
