//! 排队的先后，唯一来源：用户点名的在最前，后点的更靠前；其余先来先服务，同时到达按 id。
//! 点名只改先后：等了多久（以及排头等满多久可以单独放行）仍从提交时算。

use std::cmp::Reverse;

/// 排队的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiter {
    pub id: String,
    /// 提交的时刻。
    pub at: i64,
    /// 用户点名排到最前的时刻；没点过为空。
    pub first_at: Option<i64>,
}

impl Waiter {
    /// 小的在前。
    pub fn rank(&self) -> (bool, Reverse<Option<i64>>, i64, &str) {
        (self.first_at.is_none(), Reverse(self.first_at), self.at, &self.id)
    }
}

/// 从前到后的 id。
pub fn order(mut waiters: Vec<Waiter>) -> Vec<String> {
    waiters.sort_by(|a, b| a.rank().cmp(&b.rank()));
    waiters.into_iter().map(|w| w.id).collect()
}

/// 这次点名记下的时刻：比已有的都晚，同一毫秒点两个、时钟往回拨，后点的也在前面。
pub fn next_first_at(waiters: &[Waiter], now_ms: i64) -> i64 {
    waiters.iter().filter_map(|w| w.first_at).max().map_or(now_ms, |last| now_ms.max(last + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: &str, at: i64, first_at: Option<i64>) -> Waiter {
        Waiter { id: id.into(), at, first_at }
    }

    #[test]
    fn last_named_first_then_by_arrival() {
        assert_eq!(order(vec![w("c", 3, None), w("b", 1, None), w("a", 1, None)]), ["a", "b", "c"]);
        assert_eq!(order(vec![w("a", 1, None), w("b", 2, Some(10)), w("c", 3, Some(11)), w("d", 4, None)]), ["c", "b", "a", "d"]);
    }

    #[test]
    fn naming_is_always_later_than_the_names_before() {
        assert_eq!(next_first_at(&[w("a", 1, None)], 50), 50);
        assert_eq!(next_first_at(&[w("a", 1, Some(50))], 50), 51, "同一毫秒");
        assert_eq!(next_first_at(&[w("a", 1, Some(90)), w("b", 1, Some(20))], 50), 91, "时钟往回拨");
    }
}
