//! runner 的资源评估：本命令实测够 3 次按本命令，否则借同类，都没有按首次见到（CASE-EST-13、CASE-EST-20）。

use aq_core::estimate::{estimate as judge, Estimate};
use aq_store::{ExecRow, Store};

use super::ctx::Ctx;
use super::error::AppResult;

pub fn estimate(ctx: &Ctx, store: &mut Store, e: &ExecRow) -> AppResult<Estimate> {
    let c = store.conn();
    let own = aq_store::history(c, &e.profile_key)?;
    let family = aq_store::family_history(c, &aq_core::signature::family(&e.argv))?;
    let machine = aq_store::machine_history(c)?;
    Ok(judge(&own, &family, &machine, &ctx.limits))
}
