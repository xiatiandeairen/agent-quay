//! 排过队的记录：第一次没放行的时刻、等过的资源类、最后一次挡住它的排头。
//! 执行和借用放行时都写一行进 aq.log，事后按原因统计排队耗时（CASE-QUEUE-13）。

use aq_core::admit::AdmitResult;

use super::ctx::Ctx;

#[derive(Default)]
pub struct Waited(Option<(i64, Vec<String>, Option<String>)>);

impl Waited {
    /// 这一轮没放行：记下在等的资源类和挡住它的排头。
    pub fn add(&mut self, now: i64, kinds: Vec<String>, head: Option<String>) {
        let w = self.0.get_or_insert_with(|| (now, vec![], None));
        for k in kinds {
            if !w.1.contains(&k) {
                w.1.push(k);
            }
        }
        w.2 = head.or(w.2.take());
    }

    /// 从放行计算的结果里取出 `id` 在等的资源类和排头。
    pub fn of(adm: &AdmitResult, id: &str) -> (Vec<String>, Option<String>) {
        let kinds = adm.waiting_for.get(id).map(|k| k.iter().map(|x| x.code().to_string()).collect()).unwrap_or_default();
        (kinds, adm.blocked_by.get(id).cloned())
    }

    /// 放行时写一行；没排过队不写。
    pub fn log_admitted(&self, ctx: &Ctx, id: &str) {
        let Some((since, kinds, head)) = &self.0 else { return };
        let s = (ctx.now() - since) / 1000;
        let why = match head {
            Some(h) => format!("blocked by {h} on"),
            None => "waiting for".into(),
        };
        ctx.log_note(id, &format!("admitted after {s}s {why} [{}]", kinds.join(", ")));
    }
}
