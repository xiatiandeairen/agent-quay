//! 设备参数 `<类型>[+stock][+fresh][@<版本>][:<机型>]`：模拟器可以指定系统版本和机型，不写的取默认（iOS 最新版本、配置机型；Android 配置 AVD 的镜像和机型）。
//! aq 只把写的和默认的组合起来，组合不了就在提交时拒绝，由调用方决定换什么。
//! `ios-sim+stock` 要系统服务齐全的模拟器：配置 `slim_sims` 开着时默认给关掉一批后台服务的（`aq-sys` 的 `sim::slim`）。
//! `ios-sim+fresh` 要从头新建的：配置 `clone_sims` 开着时默认从种子复制（`aq-sys` 的 `sim::seed`）。两个可以一起写，先后不限。
//! 真机写 `<类型>:<设备 id>` 指定借哪一台，不写的按配置顺序挑空闲的。

use serde::{Deserialize, Serialize};

use crate::model::DeviceType;

/// 一台设备指定的东西：模拟器的版本和机型，或真机的设备 id；都为 None 时就是默认。
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 真机指定借哪一台（配置 `ids` 里的 id）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// iOS 模拟器：要系统服务齐全的，不要精简的。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stock: bool,
    /// iOS 模拟器：要从头新建的，不要从种子复制的。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh: bool,
}

impl DeviceSpec {
    pub fn is_default(&self) -> bool {
        self.version.is_none() && self.model.is_none() && self.id.is_none() && !self.stock && !self.fresh
    }
}

/// 只有模拟器能指定版本和机型；真机、浏览器、桌面会话是什么就是什么。
pub fn takes_spec(t: DeviceType) -> bool {
    matches!(t, DeviceType::IosSim | DeviceType::AndroidEmu)
}

fn example(t: DeviceType) -> &'static str {
    match t {
        DeviceType::AndroidEmu => "android-emu@35:pixel_7",
        DeviceType::IosDevice => "ios-device:00008150-001A2B3C4D5E",
        DeviceType::AndroidDevice => "android-device:R5CT1234ABC",
        _ => "ios-sim@26.2:iPhone 17 Pro",
    }
}

const TYPES: &str = "one of ios-sim, android-emu, ios-device, android-device, browser, desktop";

/// 解析一个设备参数。错误信息直接给调用方看（usage）。
pub fn parse_device(arg: &str) -> Result<(DeviceType, DeviceSpec), String> {
    let (head, model) = match arg.split_once(':') {
        Some((h, m)) => (h, Some(m)),
        None => (arg, None),
    };
    let mut parts = head.split('@');
    let mut ty = parts.next().unwrap_or_default();
    let (mut stock, mut fresh) = (false, false);
    loop {
        if let Some(t) = ty.strip_suffix("+stock") {
            (ty, stock) = (t, true);
        } else if let Some(t) = ty.strip_suffix("+fresh") {
            (ty, fresh) = (t, true);
        } else {
            break;
        }
    }
    let version = parts.next();
    if parts.next().is_some() {
        return Err(format!("more than one @ in {arg}; name one device per argument, e.g. ios-sim@26.2 ios-sim@27.2"));
    }
    let t = DeviceType::parse(ty).ok_or_else(|| format!("unknown device type: {ty} ({TYPES})"))?;
    if stock && t != DeviceType::IosSim {
        return Err(format!("{t} does not take +stock; only ios-sim does"));
    }
    if fresh && t != DeviceType::IosSim {
        return Err(format!("{t} does not take +fresh; only ios-sim does"));
    }
    if !t.is_virtual() {
        return real_device(t, arg, version, model);
    }
    if (version.is_some() || model.is_some()) && !takes_spec(t) {
        return Err(format!("{t} does not take @version or :model; only ios-sim and android-emu do"));
    }
    if let Some(v) = version {
        if v.is_empty() {
            return Err(format!("empty version in {arg}; write it like {}", example(t)));
        }
        if !v.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return Err(format!("version {v} in {arg} is not a number like 26.2 or 35"));
        }
    }
    if model.is_some_and(|m| m.trim().is_empty()) {
        return Err(format!("empty model in {arg}; write it like {}", example(t)));
    }
    Ok((t, DeviceSpec { version: version.map(String::from), model: model.map(|m| m.trim().to_string()), id: None, stock, fresh }))
}

/// 真机：不收版本；`:<id>` 指定借哪一台。
fn real_device(t: DeviceType, arg: &str, version: Option<&str>, id: Option<&str>) -> Result<(DeviceType, DeviceSpec), String> {
    if version.is_some() {
        return Err(format!("{t} does not take @version; to pick one phone write its id, like {}", example(t)));
    }
    let id = id.map(str::trim);
    if id.is_some_and(str::is_empty) {
        return Err(format!("empty device id in {arg}; write it like {}", example(t)));
    }
    Ok((t, DeviceSpec { id: id.map(String::from), ..DeviceSpec::default() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> (DeviceType, Option<String>, Option<String>) {
        let (t, sp) = parse_device(s).unwrap_or_else(|e| panic!("{s}: {e}"));
        (t, sp.version, sp.model)
    }
    fn v(s: &str) -> Option<String> {
        Some(s.into())
    }

    #[test]
    fn parses_version_and_model() {
        assert_eq!(ok("ios-sim"), (DeviceType::IosSim, None, None));
        assert_eq!(ok("ios-sim@26.2"), (DeviceType::IosSim, v("26.2"), None));
        assert_eq!(ok("ios-sim@26.2:iPhone 16 Pro"), (DeviceType::IosSim, v("26.2"), v("iPhone 16 Pro")));
        assert_eq!(ok("ios-sim:iPhone 18 Pro"), (DeviceType::IosSim, None, v("iPhone 18 Pro")));
        assert_eq!(ok("android-emu@37.0:pixel_7"), (DeviceType::AndroidEmu, v("37.0"), v("pixel_7")));
        assert_eq!(ok("browser"), (DeviceType::Browser, None, None));
    }

    #[test]
    fn rejects_bad_forms() {
        let err = |s: &str| parse_device(s).err().unwrap_or_else(|| panic!("{s} should fail"));
        assert!(err("ios-device@27").contains("ios-device does not take @version"));
        assert!(err("browser:x").contains("browser does not take"));
        assert!(err("desktop@1").contains("desktop does not take"));
        assert!(err("ios-sim@").contains("empty version"));
        assert!(err("ios-sim@26.2:").contains("empty model"));
        assert!(err("ios-sim@26.2@27.2").contains("more than one @"));
        assert!(err("ios-sim@abc").contains("not a number"));
        assert!(err("iphone").contains("unknown device type"));
    }

    #[test]
    fn real_device_takes_an_id() {
        let id = |s: &str| parse_device(s).map(|(t, sp)| (t, sp.id)).unwrap_or_else(|e| panic!("{s}: {e}"));
        assert_eq!(id("ios-device:00008150-001A"), (DeviceType::IosDevice, v("00008150-001A")));
        assert_eq!(id("android-device:R5CT12"), (DeviceType::AndroidDevice, v("R5CT12")));
        assert_eq!(id("ios-device"), (DeviceType::IosDevice, None));
        let err = |s: &str| parse_device(s).err().unwrap_or_else(|| panic!("{s} should fail"));
        assert!(err("ios-device:").contains("empty device id"));
        assert!(err("ios-device@27:x").contains("does not take @version"));
    }

    #[test]
    fn stock_goes_right_after_ios_sim_only() {
        let stock = |s: &str| parse_device(s).map(|(t, sp)| (t, sp.stock)).unwrap_or_else(|e| panic!("{s}: {e}"));
        assert_eq!(stock("ios-sim"), (DeviceType::IosSim, false));
        assert_eq!(stock("ios-sim+stock"), (DeviceType::IosSim, true));
        assert_eq!(ok("ios-sim+stock@26.2:iPhone 16 Pro"), (DeviceType::IosSim, v("26.2"), v("iPhone 16 Pro")));
        assert_eq!(stock("ios-sim+stock@26.2:iPhone 16 Pro"), (DeviceType::IosSim, true));
        let err = |s: &str| parse_device(s).err().unwrap_or_else(|| panic!("{s} should fail"));
        assert!(err("android-emu+stock").contains("only ios-sim does"));
        assert!(err("ios-device+stock:x").contains("only ios-sim does"));
        assert!(err("ios-sim+slim").contains("unknown device type"));
        assert!(err("ios-sim@26.2+stock").contains("not a number"));
    }

    #[test]
    fn fresh_combines_with_stock_in_any_order() {
        let both = |s: &str| parse_device(s).map(|(_, sp)| (sp.stock, sp.fresh)).unwrap_or_else(|e| panic!("{s}: {e}"));
        assert_eq!(both("ios-sim+fresh"), (false, true));
        assert_eq!(both("ios-sim+stock+fresh@26.2:iPhone 16 Pro"), (true, true));
        assert_eq!(both("ios-sim+fresh+stock"), (true, true));
        assert!(parse_device("android-emu+fresh").is_err_and(|e| e.contains("does not take +fresh; only ios-sim does")));
        assert!(!DeviceSpec { fresh: true, ..DeviceSpec::default() }.is_default(), "要新建的必须记进账本");
    }

    #[test]
    fn default_spec_is_not_serialized() {
        assert_eq!(serde_json::to_string(&DeviceSpec::default()).unwrap_or_default(), "{}");
        assert!(!DeviceSpec { stock: true, ..DeviceSpec::default() }.is_default(), "要完整的必须记进账本");
    }
}
