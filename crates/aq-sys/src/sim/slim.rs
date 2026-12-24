//! 精简的 iOS 模拟器（配置 `slim_sims`）：第一次启动前写好 launchd 的关停名单，让一批后台服务不起来，少占内存。
//! 名单文件的位置是 CoreSimulator 的内部实现，Apple 没有文档：启动后必须读回确认，对不上就不算精简。

use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

/// 每台模拟器的运行目录 `com.apple.CoreSimulator.SimDevice.<udid>` 所在处。
pub const ROOT: &str = "/private/var/tmp";

const LIST: &str = include_str!("slim-labels.txt");

/// 给借用方的说明：哪些用不了（有完整模拟器做对照）、哪些关了但没试过、怎么借完整的。和 slim-labels.txt 一起改。
pub const LIMITS: &str = "Slim simulator: background services are switched off to save memory. \
     These do not work on it: EventKit reminders, widgets, Live Activities, Spotlight indexing, HealthKit, WatchConnectivity. \
     Also off and untested: Siri, dictation, wallpaper, Spotlight search, Home, Screen Time, Mail, CarPlay, Find My. \
     The first photo permission prompt can take over a minute: wait up to 150 s, or grant it with `xcrun simctl privacy <id> grant photos <bundle id>`. \
     If the task needs one of these services, release this hold and borrow ios-sim+stock.";

fn labels() -> impl Iterator<Item = &'static str> {
    LIST.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
}

fn dir(root: &Path, udid: &str) -> PathBuf {
    root.join(format!("com.apple.CoreSimulator.SimDevice.{udid}"))
}

fn text() -> String {
    let entries: String = labels().map(|l| format!("\t<key>{l}</key>\n\t<true/>\n")).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n{entries}</dict>\n</plist>\n"
    )
}

/// 写关停名单；只在新建之后、第一次启动之前有用。
pub fn write(root: &Path, udid: &str) -> Result<(), String> {
    let dir = dir(root, udid);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700) // 与 CoreSimulator 自己建的一致
        .create(&dir)
        .and_then(|()| std::fs::write(dir.join("disabled.plist"), text()))
        .map_err(|e| format!("cannot write the list of services to switch off in {}: {e}", dir.display()))
}

/// 设备删掉后收走 aq 写的那份名单：simctl delete 会留下整个目录。
/// 内容和 aq 写的一字不差才删：完整的模拟器也有同名文件，是系统写的；目录和别的文件归 CoreSimulator，不动。
pub fn remove(root: &Path, udid: &str) {
    let list = dir(root, udid).join("disabled.plist");
    if std::fs::read(&list).is_ok_and(|b| b == text().as_bytes()) {
        let _ = std::fs::remove_file(list); // 删不掉只是多一个几 KB 的文件，不影响归还
    }
}

/// 核对 `launchctl print-disabled system` 的输出：名单上的全部关着才算数，少一个就不知道这台是什么状态。
pub fn confirm(printed: &str) -> Result<(), String> {
    let off: std::collections::HashSet<&str> = printed
        .lines()
        .filter_map(|l| l.split_once("=>"))
        .filter(|(_, v)| matches!(v.trim(), "disabled" | "true"))
        .map(|(k, _)| k.trim().trim_matches('"'))
        .collect();
    let (all, on) = (labels().count(), labels().filter(|l| !off.contains(l)).count());
    if on > 0 {
        return Err(format!("{on} of {all} services are not reported as switched off"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printed(v: &str) -> String {
        format!("disabled services = {{\n{}}}\n", labels().map(|l| format!("\t\"{l}\" => {v}\n")).collect::<String>())
    }

    #[test]
    fn list_has_no_duplicates_and_keeps_wallet_working() {
        let all: Vec<&str> = labels().collect();
        let uniq: std::collections::HashSet<&&str> = all.iter().collect();
        assert_eq!((all.len(), uniq.len()), (105, 105));
        assert!(all.iter().all(|l| l.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))), "不用转义就能写进 plist：{all:?}");
        assert!(!all.contains(&"com.apple.financed"));
    }

    #[test]
    fn written_list_is_a_plist_macos_can_read() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "U-1").unwrap();
        let f = d.path().join("com.apple.CoreSimulator.SimDevice.U-1/disabled.plist");
        let o = std::process::Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-"]).arg(&f).output().unwrap();
        let v: std::collections::HashMap<String, bool> = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(v.len(), 105);
        assert!(v.values().all(|on| *on) && v.contains_key("com.apple.chronod"));
    }

    #[test]
    fn confirmed_only_when_every_service_is_off() {
        assert_eq!(confirm(&printed("disabled")), Ok(()));
        assert_eq!(confirm(&printed("true")), Ok(()), "旧系统打印 true");
        let one_on = printed("disabled").replace("\"com.apple.chronod\" => disabled", "\"com.apple.chronod\" => enabled");
        assert!(confirm(&one_on).unwrap_err().starts_with("1 of 105"));
        for ignored in ["", "disabled services = {\n}\n", "Could not find domain"] {
            assert!(confirm(ignored).unwrap_err().starts_with("105 of 105"), "{ignored:?}");
        }
    }
}
