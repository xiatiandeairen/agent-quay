//! iOS 模拟器（xcrun simctl）。借时按指定的版本、机型（不写取最新运行时、配置机型）新建 aq-<账本标识>-<借用id>-<序号> 并启动，还时关机删除。
//! 删设备时一并删掉它在 ~/Library/Logs/CoreSimulator 下的日志目录，和 aq 给它写的关停名单。
//! 配置 `slim_sims` 开着时，第一次启动前写好关停名单，启动后读回确认（见 slim.rs）；没做成就删掉重建一台完整的。
//! 配置 `clone_sims` 开着时，先试着从种子复制一台（见 seed.rs），没做成就照常新建。
//! 验收测试用 AQ_SIMCTL 指向假 simctl 脚本（可注入创建失败）。
//! android-emu 一期未实现：真实记录里没有 Android 用法，借用时返回 device_error。

mod seed;
pub mod slim;
mod udid;

use std::path::PathBuf;
use std::time::Duration;

use aq_core::devspec::DeviceSpec;
use aq_core::ports::{Created, Simulator, SpecError};
use serde::Deserialize;

use crate::cmd::{ok_text, Call};

pub struct SimCtl {
    pub cmd: Vec<String>,
    /// 新建用的机型名，如 "iPhone 17 Pro"。
    pub model: String,
    /// 新建精简的；false 时一律建完整的。
    pub slim: bool,
    /// 模拟器运行目录所在处（`slim::ROOT`）。
    pub root: PathBuf,
    /// 默认设备目录 `~/Library/Developer/CoreSimulator/Devices`。
    pub devices: PathBuf,
    /// 种子放在哪；None 时一律新建。
    pub seeds: Option<PathBuf>,
}

/// 要建一台什么样的。
struct Want<'a> {
    model: &'a str,
    /// 不从种子复制。
    fresh: bool,
}

impl SimCtl {
    pub fn from_env(model: &str, slim: bool, seeds: Option<PathBuf>) -> SimCtl {
        let cmd = std::env::var("AQ_SIMCTL").map(|s| vec![s]).unwrap_or_else(|_| vec!["xcrun".into(), "simctl".into()]);
        let root = std::env::var_os("AQ_SIM_ROOT").map_or_else(|| slim::ROOT.into(), PathBuf::from);
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let devices = home.join("Library/Developer/CoreSimulator/Devices");
        SimCtl { cmd, model: model.to_string(), slim, root, devices, seeds }
    }

    fn call(&self, args: &[&str], secs: u64) -> Result<String, String> {
        // 验收测试用它缩短超时，试 simctl 卡住的情形
        let secs = std::env::var("AQ_T_SIMCTL_S").ok().and_then(|v| v.parse().ok()).map_or(secs, |cap: u64| secs.min(cap));
        let mut argv = self.cmd.clone();
        argv.extend(args.iter().map(|s| s.to_string()));
        ok_text(&Call { argv: &argv, cwd: None, env: &[], stdin: None, timeout: Duration::from_secs(secs) })
    }

    /// 要一台启动好的：有种子就复制，没有种子目录、或复制没做成就新建。`note` 记下做了种子，或为什么没用上。
    fn make(&self, name: &str, spec: &Want, rt: &Rt, slim: bool, note: &mut Option<String>) -> Result<Created, String> {
        let made = |id, cloned| Created { id, slim, cloned, fell_back: None, seed: None };
        let model = spec.model;
        if let (Some(root), false) = (&self.seeds, spec.fresh) {
            match self.copy_seed(root, name, model, rt, slim) {
                Ok(c) => {
                    *note = c.note.or(note.take());
                    return Ok(made(c.udid, Some(c.origin)));
                }
                Err(why) => {
                    note.get_or_insert(format!("not copied from a seed ({why}); created a new simulator instead"));
                }
            }
        }
        self.fresh(name, model, rt, slim).map(|id| made(id, None))
    }

    /// 新建并启动一台。`slim` 时启动前写关停名单，启动后读回确认。出错时删掉半成品。
    fn fresh(&self, name: &str, model: &str, rt: &Rt, slim: bool) -> Result<String, String> {
        let udid = udid_of(&self.call(&["create", name, model, &rt.identifier], 120)?, "create")?;
        if let Err(e) = self.boot(&udid, slim).and_then(|()| self.confirm(&udid, slim)) {
            let _ = self.delete(&udid); // 半成品立即删；删失败由本账本的定期对账兜底
            return Err(e);
        }
        Ok(udid)
    }

    /// 启动并等到可用；`slim` 时启动前写关停名单。
    fn boot(&self, udid: &str, slim: bool) -> Result<(), String> {
        if slim {
            slim::write(&self.root, udid)?;
        }
        self.call(&["boot", udid], 180)?;
        self.call(&["bootstatus", udid, "-b"], 300).map(|_| ())
    }

    /// 要精简的，读回确认真的关掉了。
    fn confirm(&self, udid: &str, slim: bool) -> Result<(), String> {
        if slim {
            slim::confirm(&self.call(&["spawn", udid, "launchctl", "print-disabled", "system"], 60)?)?;
        }
        Ok(())
    }

    fn ios_runtimes(&self) -> Result<Vec<Rt>, String> {
        #[derive(Deserialize)]
        struct List {
            runtimes: Vec<Rt>,
        }
        let l: List = serde_json::from_str(&self.call(&["list", "runtimes", "-j"], 60)?)
            .map_err(|e| format!("cannot parse the runtime list: {e}"))?;
        Ok(l.runtimes.into_iter().filter(|r| r.is_available && (r.platform == "iOS" || r.identifier.contains("iOS"))).collect())
    }

    /// Xcode 认识的全部机型和各自能跑的系统版本范围；只在机型组合不了时查，用来说清是名字不对还是版本不对。
    fn device_types(&self) -> Result<Vec<TypeRange>, String> {
        #[derive(Deserialize)]
        struct List {
            devicetypes: Vec<TypeRange>,
        }
        let l: List = serde_json::from_str(&self.call(&["list", "devicetypes", "-j"], 60)?)
            .map_err(|e| format!("cannot parse the device type list: {e}"))?;
        Ok(l.devicetypes)
    }

    /// 按写的版本、机型（不写的取最新、配置机型）挑运行时，组合不了时说明缺什么。
    /// 同一版本有只为单一机型准备的运行时（如 iOS-27-2-iPhone19-4）时，选支持机型最多的通用那个。
    fn pick_runtime(&self, spec: &DeviceSpec) -> Result<Rt, SpecError> {
        let all = self.ios_runtimes().map_err(SpecError::Tool)?;
        match pick(&all, spec, &self.model) {
            Ok(r) => Ok(r.clone()),
            Err(Miss::Version(m)) => Err(SpecError::Unfit(m)),
            Err(Miss::Model(cands)) => {
                let types = self.device_types().map_err(SpecError::Tool)?;
                Err(SpecError::Unfit(model_miss(spec, &self.model, &all, &cands, &types)))
            }
        }
    }
}

#[derive(Deserialize, Clone)]
struct DevType {
    name: String,
}

#[derive(Deserialize, Clone)]
struct Rt {
    identifier: String,
    version: String,
    #[serde(rename = "buildversion", default)]
    build: String,
    #[serde(rename = "isAvailable", default)]
    is_available: bool,
    #[serde(default)]
    platform: String,
    #[serde(rename = "supportedDeviceTypes", default)]
    supported: Vec<DevType>,
}

#[derive(Deserialize)]
struct TypeRange {
    name: String,
    #[serde(rename = "minRuntimeVersionString", default)]
    min: String,
    #[serde(rename = "maxRuntimeVersionString", default)]
    max: String,
}

fn version_key(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect()
}

/// "27.0.0" → "27.0"。
fn short(v: &str) -> String {
    v.split('.').take(2).collect::<Vec<_>>().join(".")
}

fn installed_list(all: &[Rt]) -> String {
    let mut v: Vec<&str> = all.iter().map(|r| r.version.as_str()).collect();
    v.sort_by_key(|x| version_key(x));
    v.dedup();
    v.join(", ")
}

enum Miss<'a> {
    /// 写的版本没装，文字已拼好。
    Version(String),
    /// 机型和版本配不上；带着按版本筛出的候选运行时。
    Model(Vec<&'a Rt>),
}

fn pick<'a>(all: &'a [Rt], spec: &DeviceSpec, default_model: &str) -> Result<&'a Rt, Miss<'a>> {
    let candidates: Vec<&Rt> = match &spec.version {
        Some(v) => all.iter().filter(|r| r.version == *v).collect(),
        None => all.iter().collect(),
    };
    if let (Some(v), true) = (&spec.version, candidates.is_empty()) {
        let head = format!("no iOS {v} simulator runtime on this Mac; installed: {}.", installed_list(all));
        let full = all.iter().map(|r| r.version.as_str()).find(|i| i.starts_with(&format!("{v}.")));
        return Err(Miss::Version(match full {
            Some(full) => format!("{head} Write the full version, e.g. ios-sim@{full}"),
            None => format!("{head} To install: xcodebuild -downloadPlatform iOS -buildVersion {v}"),
        }));
    }
    let model = spec.model.as_deref().unwrap_or(default_model);
    let supports = |r: &Rt| r.supported.is_empty() || r.supported.iter().any(|d| d.name == model);
    let fit = candidates.iter().copied().filter(|r| supports(r)).max_by_key(|r| (version_key(&r.version), r.supported.len()));
    fit.ok_or(Miss::Model(candidates))
}

/// 支持机型最多的那个运行时（同版本有单机型专用的时取通用的）里列在前面的 3 个机型，Apple 按新机型在前排。
fn examples(rts: &[&Rt]) -> String {
    let best = rts.iter().max_by_key(|r| (version_key(&r.version), r.supported.len()));
    best.map(|r| r.supported.iter().take(3).map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default()
}

/// 机型组合不了时分三种说（与 Android 的写法一致：原因、例子、完整列表的命令）：名字不存在、写的版本跑不了、本机没有能跑它的版本。
fn model_miss(spec: &DeviceSpec, default_model: &str, all: &[Rt], cands: &[&Rt], types: &[TypeRange]) -> String {
    let model = spec.model.as_deref().unwrap_or(default_model);
    let whose = if spec.model.is_none() { " (the default model, [ios-sim] model in config.toml)" } else { "" };
    let all_refs: Vec<&Rt> = all.iter().collect();
    let Some(t) = types.iter().find(|t| t.name == model) else {
        if let Some(t) = types.iter().find(|t| t.name.eq_ignore_ascii_case(model)) {
            return format!("no iOS simulator model named {model}{whose}; did you mean {}?", t.name);
        }
        return format!(
            "no iOS simulator model named {model}{whose}; e.g. {}; full list: xcrun simctl list devicetypes",
            examples(&all_refs)
        );
    };
    let unbounded = version_key(&t.max).first().is_some_and(|m| *m >= 65535);
    let too_new = |v: &str| version_key(v) < version_key(&t.min);
    let range = |v: Option<&str>| match v {
        Some(v) if !too_new(v) && !unbounded => format!("runs only up to iOS {}", short(&t.max)),
        _ if unbounded => format!("needs iOS {} or newer", short(&t.min)),
        _ => format!("runs only on iOS {} to {}", short(&t.min), short(&t.max)),
    };
    match &spec.version {
        Some(v) => format!(
            "{model}{whose} {}, so iOS {v} cannot run it; e.g. {}; full list: xcrun simctl list runtimes -j \"iOS {v}\"",
            range(Some(v)),
            examples(cands)
        ),
        None => {
            let install = if all.iter().all(|r| too_new(&r.version)) {
                ". To install: xcodebuild -downloadPlatform iOS".to_string()
            } else if !unbounded {
                format!(". To install: xcodebuild -downloadPlatform iOS -buildVersion {}", short(&t.max))
            } else {
                String::new()
            };
            format!("{model}{whose} {}; installed: {}{install}", range(None), installed_list(all))
        }
    }
}

/// 只允许十六进制和连字符，防止拼出别的路径。
fn is_udid(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// 从 simctl 的输出里取新设备的 UDID；之后要拿它拼路径，不像 UDID 的不要。
fn udid_of(out: &str, what: &str) -> Result<String, String> {
    let id = out.trim();
    if !is_udid(id) {
        return Err(format!("simctl {what} returned no UDID"));
    }
    Ok(id.to_string())
}

/// simctl delete 不删 ~/Library/Logs/CoreSimulator/<udid>（每台约 100K，会一直累积），删设备后顺手删掉。
fn remove_log_dir(udid: &str) {
    let Ok(home) = std::env::var("HOME") else { return };
    let dir = std::path::Path::new(&home).join("Library/Logs/CoreSimulator").join(udid);
    let _ = std::fs::remove_dir_all(dir); // 不存在或删不掉都不影响归还
}

impl Simulator for SimCtl {
    /// 不写版本、机型时不查：沿用最新运行时和配置机型，与以前一样，不给每次借用多加一次 simctl 调用。
    fn check(&self, spec: &DeviceSpec) -> Result<(), SpecError> {
        if spec.version.is_none() && spec.model.is_none() {
            return Ok(());
        }
        self.pick_runtime(spec).map(|_| ())
    }

    fn create(&self, name: &str, spec: &DeviceSpec) -> Result<Created, String> {
        let rt = self.pick_runtime(spec).map_err(|e| match e {
            SpecError::Unfit(m) | SpecError::Tool(m) => m,
        })?;
        let want = Want { model: spec.model.as_deref().unwrap_or(&self.model), fresh: spec.fresh };
        let (mut fell_back, mut seed) = (None, None);
        if self.slim && !spec.stock {
            match self.make(name, &want, &rt, true, &mut seed) {
                Ok(c) => return Ok(Created { seed, ..c }),
                Err(e) => fell_back = Some(e),
            }
        }
        let c = self.make(name, &want, &rt, false, &mut seed)?;
        Ok(Created { fell_back, seed, ..c })
    }

    fn delete(&self, udid: &str) -> Result<(), String> {
        let _ = self.call(&["shutdown", udid], 60); // 已关机时会报错，忽略
        self.call(&["delete", udid], 120)?;
        if is_udid(udid) {
            remove_log_dir(udid);
            slim::remove(&self.root, udid); // 开关此刻关着也查：可能是开着时借出的
        }
        Ok(())
    }

    fn list_aq(&self) -> Result<Vec<(String, String)>, String> {
        #[derive(Deserialize)]
        struct Dev {
            name: String,
            udid: String,
        }
        #[derive(Deserialize)]
        struct List {
            devices: std::collections::HashMap<String, Vec<Dev>>,
        }
        let l: List =
            serde_json::from_str(&self.call(&["list", "devices", "-j"], 60)?).map_err(|e| format!("cannot parse the device list: {e}"))?;
        Ok(l.devices.into_values().flatten().filter(|d| d.name.starts_with("aq-")).map(|d| (d.name, d.udid)).collect())
    }
}
