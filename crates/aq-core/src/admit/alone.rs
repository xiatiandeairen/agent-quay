//! 单独放行：谁能在内存不够时照样跑，谁不能挡住别人这样跑。

use std::collections::BTreeSet;

use super::{Demand, Item, Kind, Ledger};

/// 排头只缺内存类资源（账面、实际余量、压力）、已久等、aq 里没有非小任务在跑：单独放行。
/// 排头死等的根源是外部占用和压力信号，aq 管不了；这一条只保证「资源最终够用的请求一定能轮到」，同时最多一条。
pub fn goes_alone(it: &Item, miss: &BTreeSet<Kind>, l: &Ledger) -> bool {
    matches!(it.demand, Demand::Exec(_))
        && it.overdue
        && l.big == 0
        && !miss.is_empty()
        && miss.iter().all(|k| matches!(k, Kind::Mem | Kind::MemPressure))
}

/// 点名排到最前、自己又永远不能单独放行的（借用，或还缺内存以外东西的执行）：不挡后面久等的单独放行，
/// 否则用户点一次，别人就可能一直轮不到。重任务名额会随在跑的任务结束空出来，不算。
pub fn lets_alone_pass(it: &Item, miss: &BTreeSet<Kind>) -> bool {
    let only_time = |k: &Kind| matches!(k, Kind::Mem | Kind::MemPressure | Kind::Heavy);
    it.named && !(matches!(it.demand, Demand::Exec(_)) && miss.iter().all(only_time))
}
