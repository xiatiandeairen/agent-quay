//! 锁和每条执行一个文件的记录收尾。
//! 锁目录：锁文件跟着账本走。执行、借用的锁在账本里已是终态或已被保留策略删掉就删。
//! 只删此刻锁得上的：锁不上说明有人正拿着（例如提交方已拿锁、事务还没提交，账本里暂时查不到这一行）。

use aq_core::ports::Locks;
use aq_store::Store;

use super::ctx::Ctx;
use super::error::AppResult;

pub fn locks(ctx: &Ctx, store: &Store) -> AppResult<()> {
    let Ok(rd) = std::fs::read_dir(&ctx.dirs.locks) else { return Ok(()) };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".lock") else { continue };
        let stale = match id {
            _ if id.starts_with("ex_") => aq_store::get_exec(store.conn(), id)?.is_none_or(|e| e.status.is_terminal()),
            _ if id.starts_with("hd_") => aq_store::get_hold(store.conn(), id)?.is_none_or(|h| h.status.is_settled()),
            _ => false,
        };
        if stale && ctx.locks.try_lock(id).ok().flatten().is_some() {
            let _ = std::fs::remove_file(entry.path()); // 删不掉留到下次，不影响业务
        }
    }
    Ok(())
}

/// 试跑和编译槽的记录：执行已结束或已不在账本里的删掉（runner 被强杀时它自己来不及删）。
pub fn marks(ctx: &Ctx, store: &Store) -> AppResult<()> {
    let dirs = [&ctx.dirs.trials, &ctx.dirs.slots];
    for entry in dirs.into_iter().filter_map(|d| std::fs::read_dir(d).ok()).flat_map(|rd| rd.flatten()) {
        let id = entry.file_name().to_string_lossy().into_owned();
        if aq_store::get_exec(store.conn(), &id)?.is_none_or(|e| e.status.is_terminal()) {
            let _ = std::fs::remove_file(entry.path()); // 删不掉留到下次，不影响记账
        }
    }
    Ok(())
}
