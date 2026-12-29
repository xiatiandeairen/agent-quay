//! iOS 模拟器种子（配置 `clone_sims`）的去留：什么时候不再用一台种子，什么时候删掉它。

const DAY_MS: i64 = 24 * 3600 * 1000;
/// 这么久没有借出过就删。假设值：一台占几百 MB 到 2G，重做一次多花约 10 秒。
const UNUSED_MS: i64 = 14 * DAY_MS;
/// 连续失败这么多次就放一边。一次不算：借用中途取消、机器太忙启动超时，都不是种子的错。
pub const MAX_FAILS: u32 = 2;

/// 这台种子放一边了：直接新建，不再每次先白等一遍。
pub fn set_aside(fails: u32) -> bool {
    fails >= MAX_FAILS
}

/// 该删的原因；None 是留着。`idle_ms`：距最近一次借出或失败；`keep`：开关开着，磁盘也够。
pub fn removal(idle_ms: i64, fails: u32, keep: bool) -> Option<&'static str> {
    if !keep {
        Some("clone_sims is off or the disk is below disk_floor")
    } else if set_aside(fails) && idle_ms > DAY_MS {
        Some("it kept failing a day ago")
    } else if idle_ms > UNUSED_MS {
        Some("unused for 14 days")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_until_unused_failing_or_unwanted() {
        assert_eq!(removal(UNUSED_MS, 0, true), None);
        assert_eq!(removal(UNUSED_MS + 1, 0, true), Some("unused for 14 days"));
        assert_eq!(removal(DAY_MS + 1, 1, true), None, "失败一次不算");
        assert_eq!(removal(DAY_MS, 2, true), None, "放一边满一天才重做");
        assert!(removal(DAY_MS + 1, 2, true).is_some());
        assert!(removal(0, 0, false).is_some());
    }
}
