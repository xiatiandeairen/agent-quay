//! 主人信息：非默认账本借出虚拟设备时，在默认账本的 `owners/` 下为每台设备写一个文件，
//! 记下哪组借用、谁在借、借期到哪。建它的账本被丢下后没人再对账，默认账本据此判断借用者是否还在、借期是否已过，
//! 不用读对方的账本（对方可能是别的 aq 版本）。文件名是设备 id；设备删掉后由默认账本对账时清掉。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use aq_core::model::{DeviceType, ProcId};
use aq_store::HoldRow;
use serde::{Deserialize, Serialize};

use super::ctx::Ctx;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnerInfo {
    pub hold: String,
    pub name: String,
    pub device_type: String,
    pub device: String,
    pub holder: ProcId,
    pub expires_at_ms: i64,
    /// 建它的账本的 Android 状态目录（`<状态目录>/emu`）：收回时删那里的 AVD。
    pub emu_dir: String,
}

fn dir() -> Option<PathBuf> {
    aq_sys::dirs::Dirs::default_state().map(|d| aq_sys::dirs::Dirs::owners_dir(&d))
}

/// 设备 id 能直接当文件名（UDID、emulator-<端口>、会话名）；带路径分隔的不记。
fn file_of(dir: &Path, device: &str) -> Option<PathBuf> {
    (!device.is_empty() && !device.contains('/') && !device.starts_with('.')).then(|| dir.join(format!("{device}.json")))
}

/// 非默认账本借到设备后调用。写不进去只是少了兜底：默认账本收不回它，建它的账本照常收回。
pub fn write(ctx: &Ctx, h: &HoldRow, made: &[(i64, DeviceType, String)]) {
    if ctx.default_ledger {
        return;
    }
    let Some(dir) = dir() else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let expires_at_ms = ctx.now() + h.request.hold_ms(ctx.limits.default_hold_ms);
    let emu_dir = ctx.dirs.state.join("emu").to_string_lossy().into_owned();
    for (seq, t, dev) in made.iter().filter(|m| matches!(m.1, DeviceType::IosSim | DeviceType::AndroidEmu | DeviceType::Browser)) {
        let Some(path) = file_of(&dir, dev) else { continue };
        let info = OwnerInfo {
            hold: h.id.clone(),
            name: ctx.device_name(&h.id, *seq),
            device_type: t.as_str().into(),
            device: dev.clone(),
            holder: h.owner,
            expires_at_ms,
            emu_dir: emu_dir.clone(),
        };
        let tmp = path.with_extension("tmp");
        let Ok(text) = serde_json::to_vec(&info) else { continue };
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path); // 换不过去就没有这台的主人信息
        }
    }
}

/// 默认账本对账时读某类设备的主人信息，按设备 id 索引；`listed` 里已经没有的设备，它的文件删掉。
pub fn read(t: DeviceType, listed: &[(String, String)]) -> HashMap<String, OwnerInfo> {
    let mut out = HashMap::new();
    let Some(dir) = dir() else { return out };
    let Ok(rd) = std::fs::read_dir(&dir) else { return out };
    for e in rd.flatten() {
        let Ok(text) = std::fs::read(e.path()) else { continue };
        let Ok(info) = serde_json::from_slice::<OwnerInfo>(&text) else {
            let _ = std::fs::remove_file(e.path()); // 读不懂的（半截、旧格式）没法用来判断
            continue;
        };
        if info.device_type != t.as_str() {
            continue;
        }
        if listed.iter().any(|(_, id)| *id == info.device) {
            out.insert(info.device.clone(), info);
        } else {
            let _ = std::fs::remove_file(e.path()); // 设备已经不在
        }
    }
    out
}

pub fn forget(device: &str) {
    if let Some(path) = dir().and_then(|d| file_of(&d, device)) {
        let _ = std::fs::remove_file(path); // 不在就算已删
    }
}
