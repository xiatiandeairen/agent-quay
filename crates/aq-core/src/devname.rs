//! 虚拟设备的命名与归属：`aq-<账本标识>-<借用id>-<序号>`。
//! 同一台机器上可能有多个账本（不同 XDG_STATE_HOME：开发、演示、测试的 aq）。设备名带上账本标识，
//! 对账和半成品清理只认本账本的设备，互不删除。旧格式 `aq-<借用id>-<序号>` 只由默认账本认领。
//! 例外：默认账本收回别的账本留下的设备：借用者已退出或借期已到的（见 [`owner_step`]），
//! 以及连续闲置超过闲置阈值的 iOS 模拟器（见 [`foreign_step`]）。

/// 账本标识：状态目录路径的 blake3 前 8 位十六进制。
pub fn ledger_tag(state_dir: &str) -> String {
    blake3::hash(state_dir.as_bytes()).to_hex().as_str()[..8].to_string()
}

pub fn name(ledger: &str, hold_id: &str, seq: i64) -> String {
    format!("aq-{ledger}-{hold_id}-{seq}")
}

/// 设备名属于哪个账本的哪组借用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// 本账本的设备，附借用 id。
    Mine(String),
    /// 别的账本、认不出的名字（含 Android 实例没有名字记录时的 `aq-unknown-0`）：不归本账本管，一律不动。
    Other,
}

/// `legacy` 为真（本账本是默认账本）时，旧格式名字也算本账本的。
pub fn owner(name: &str, ledger: &str, legacy: bool) -> Owner {
    let Some(rest) = name.strip_prefix("aq-") else { return Owner::Other };
    let hold = |s: &str| s.rsplit_once('-').map(|(h, _)| h.to_string()).filter(|h| h.starts_with("hd_"));
    if rest.starts_with("hd_") {
        return match hold(rest) {
            Some(h) if legacy => Owner::Mine(h),
            _ => Owner::Other,
        };
    }
    match rest.split_once('-') {
        Some((tag, tail)) if tag == ledger => hold(tail).map_or(Owner::Other, Owner::Mine),
        _ => Owner::Other,
    }
}

/// 别的账本按规范格式起的名字（`aq-<8 位十六进制>-hd_…-<序号>`，标识不是 `ledger`）：返回它的借用 id。
/// 本账本的、旧格式的、认不出的都为 None。
pub fn other_ledger_hold(name: &str, ledger: &str) -> Option<String> {
    let (tag, tail) = name.strip_prefix("aq-")?.split_once('-')?;
    let well_formed = tag.len() == 8 && tag.bytes().all(|b| b.is_ascii_hexdigit());
    let (hold, seq) = tail.rsplit_once('-')?;
    (well_formed && tag != ledger && hold.starts_with("hd_") && seq.parse::<u32>().is_ok()).then(|| hold.to_string())
}

/// 别的账本的模拟器这次对账该怎么办。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignStep {
    /// 此刻有人在用：清掉闲置起点。
    InUse,
    /// 第一次看到它没人用：从现在起计闲置。
    StartIdle,
    /// 闲置还没到阈值。
    Wait,
    /// 连续闲置到了阈值：建它的账本按同一条闲置规则也会收回它，删掉。
    Delete,
}

/// `idle_since`：上次记下的闲置起点（没有为 None）。
pub fn foreign_step(in_use: bool, idle_since: Option<i64>, now_ms: i64, idle_ms: i64) -> ForeignStep {
    match (in_use, idle_since) {
        (true, _) => ForeignStep::InUse,
        (false, None) => ForeignStep::StartIdle,
        (false, Some(t)) if now_ms - t >= idle_ms => ForeignStep::Delete,
        (false, Some(_)) => ForeignStep::Wait,
    }
}

/// 别的账本借出的设备，按它留下的主人信息这次对账该怎么办。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerStep {
    /// 借用者还在、借期没到：不动。
    Keep,
    /// 借用者已退出（进程号和启动时间对不上）：收回。
    HolderGone,
    /// 借期已到：收回。
    Expired,
}

/// `holder_alive` 为 None 表示借用者未识别，只按借期判。
pub fn owner_step(holder_alive: Option<bool>, now_ms: i64, expires_at_ms: i64) -> OwnerStep {
    if holder_alive == Some(false) {
        OwnerStep::HolderGone
    } else if now_ms >= expires_at_ms {
        OwnerStep::Expired
    } else {
        OwnerStep::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn av_devices_tagged_names_belong_only_to_their_ledger() {
        let a = ledger_tag("/x/a/aq");
        let b = ledger_tag("/x/b/aq");
        assert_ne!(a, b);
        let n = name(&a, "hd_01abc", 1);
        assert_eq!(owner(&n, &a, false), Owner::Mine("hd_01abc".into()));
        assert_eq!(owner(&n, &b, false), Owner::Other);
        assert_eq!(owner(&n, &b, true), Owner::Other, "默认账本也不认别的账本的新格式名字");
    }

    #[test]
    fn av_devices_legacy_names_only_for_default_ledger() {
        let t = ledger_tag("/x/aq");
        assert_eq!(owner("aq-hd_x-1", &t, true), Owner::Mine("hd_x".into()));
        assert_eq!(owner("aq-hd_x-1", &t, false), Owner::Other);
    }

    #[test]
    fn av_devices_unknown_names_are_never_mine() {
        let t = ledger_tag("/x/aq");
        for n in ["aq-unknown-0", "aq-demo", "my-sim", "aq-", &format!("aq-{t}-nohold-1")] {
            assert_eq!(owner(n, &t, true), Owner::Other, "{n}");
        }
    }

    #[test]
    fn av_devices_other_ledger_names_are_recognized_strictly() {
        let mine = ledger_tag("/x/mine/aq");
        let other = ledger_tag("/x/other/aq");
        assert_eq!(other_ledger_hold(&name(&other, "hd_01abc", 1), &mine), Some("hd_01abc".into()));
        for n in [
            name(&mine, "hd_01abc", 1),
            "aq-hd_x-1".into(),
            "aq-unknown-0".into(),
            "my-sim".into(),
            format!("aq-{other}-ex_1-1"),
            "aq-zzzzzzzz-hd_x-1".into(),
            format!("aq-{other}-hd_x-"),
        ] {
            assert_eq!(other_ledger_hold(&n, &mine), None, "{n}");
        }
    }

    #[test]
    fn av_devices_foreign_device_deleted_only_after_continuous_idle() {
        const MIN: i64 = 60_000;
        assert_eq!(foreign_step(true, Some(0), 90 * MIN, 30 * MIN), ForeignStep::InUse, "在用就不删，闲置起点作废");
        assert_eq!(foreign_step(false, None, 90 * MIN, 30 * MIN), ForeignStep::StartIdle);
        assert_eq!(foreign_step(false, Some(0), 29 * MIN, 30 * MIN), ForeignStep::Wait);
        assert_eq!(foreign_step(false, Some(0), 30 * MIN, 30 * MIN), ForeignStep::Delete);
    }

    #[test]
    fn av_devices_foreign_device_reclaimed_when_holder_gone_or_expired() {
        assert_eq!(owner_step(Some(true), 10, 20), OwnerStep::Keep);
        assert_eq!(owner_step(None, 10, 20), OwnerStep::Keep, "借用者未识别：借期没到就不动");
        assert_eq!(owner_step(Some(false), 10, 20), OwnerStep::HolderGone);
        assert_eq!(owner_step(Some(true), 20, 20), OwnerStep::Expired);
        assert_eq!(owner_step(None, 30, 20), OwnerStep::Expired);
    }
}
