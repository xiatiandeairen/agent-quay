//! 对外 JSON：每个对象一行，只含决策所需字段，按规定时机出现。给调用方的字段说明在 skills/agent-quay/SKILL.md，字段变了要同步改它。

use aq_core::model::{ExecStatus, HoldStatus};
use aq_core::retry;
use aq_store::{ExecRow, HoldRow};
use serde_json::{json, Map, Value};

use super::ctx::{Ctx, Marks};

pub fn exec_json(ctx: &Ctx, e: &ExecRow, soonest_free_s: Option<i64>) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(e.id));
    m.insert("status".into(), json!(e.status.as_str()));
    let est = e.timeout_s.map(|t| t / 3);
    match e.status {
        ExecStatus::Running => {
            let elapsed = e.started_at.map_or(0, |s| (ctx.now() - s) / 1000);
            m.insert("next".into(), json!(retry::next(&e.id, retry::running(est.unwrap_or(60), elapsed))));
        }
        ExecStatus::Queued => {
            m.insert("next".into(), json!(retry::next(&e.id, retry::queued(soonest_free_s, est))));
        }
        _ => {}
    }
    if e.status == ExecStatus::Failed {
        m.insert("exit_code".into(), json!(e.exit_code));
    }
    if e.started_at.is_some() {
        m.insert("log".into(), json!(ctx.dirs.log_file(&e.id).to_string_lossy()));
    }
    if e.status.is_terminal() && e.content_changed == Some(true) {
        m.insert("content_changed".into(), json!(true));
    }
    if e.status == ExecStatus::Rejected {
        m.insert("reason".into(), json!("unschedulable"));
        m.insert("message".into(), json!("needs more than this machine has and will never start; see aq status --human"));
    }
    let mut v = Value::Object(m);
    if matches!(e.status, ExecStatus::Ok | ExecStatus::Failed | ExecStatus::Timeout) && ctx.argv_uses_shared_data(&e.argv) {
        warn_shared_data(&mut v);
    }
    v
}

/// `expires_in_s`：held 时距借期到还有多少秒，其余状态不用。
pub fn hold_json(h: &HoldRow, devices: &[(String, String)], expires_in_s: Option<i64>) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(h.id));
    m.insert("status".into(), json!(h.status.as_str()));
    match h.status {
        HoldStatus::Held => {
            let d: Vec<Value> = devices.iter().map(|(t, id)| json!({"type": t, "id": id})).collect();
            m.insert("devices".into(), Value::Array(d));
            if !h.request.accounts.is_empty() {
                m.insert("accounts".into(), json!(h.request.accounts));
            }
            if let Some(s) = expires_in_s {
                m.insert("expires_in_s".into(), json!(s.max(0)));
            }
        }
        HoldStatus::Waiting => {
            m.insert("next".into(), json!(retry::next(&h.id, retry::queued(None, None))));
        }
        HoldStatus::Rejected => {
            m.insert("reason".into(), json!("device_error"));
            m.insert("message".into(), json!("creating or booting a device failed; the whole hold was rolled back, hold again"));
        }
        _ => {}
    }
    Value::Object(m)
}

/// 副本串了数据时给借用方的话。
const SHARED_DATA: &str = "This simulator is a copy that turned out to share app data with other copies, \
     so results from it may be wrong. Stop using it, borrow ios-sim+fresh and run the affected checks again.";

/// 在 `devices` 里标出精简的（`slim`）、从种子复制的（`cloned`）、和别的副本串了数据的（`data_shared`）；
/// `explain` 时带上说明：结果还能不能信、哪些功能用不了、该换借什么。
pub fn annotate_devices(v: &mut Value, marks: &Marks, explain: bool) {
    let Some(devices) = v.get_mut("devices").and_then(Value::as_array_mut) else { return }; // 用 v["devices"] 会给没有设备的结果添一个 null
    let mut said = vec![];
    for (key, ids, text) in
        [("data_shared", &marks.shared, SHARED_DATA), ("cloned", &marks.cloned, ""), ("slim", &marks.slim, aq_sys::sim::slim::LIMITS)]
    {
        let mut any = false;
        for d in devices.iter_mut().filter(|d| ids.iter().any(|s| d["id"] == s.as_str())) {
            d[key] = json!(true);
            any = true;
        }
        if any && !text.is_empty() {
            said.push(text);
        }
    }
    if explain && !said.is_empty() {
        v["message"] = json!(said.join(" "));
    }
}

/// 归还的结果、写着这台设备的命令的结果：agent 一定会看到这两处，不一定会再查借用的状态。
pub fn warn_shared_data(v: &mut Value) {
    v["data_shared"] = json!(true);
    v["message"] = json!(SHARED_DATA);
}

/// 内存压力已持续多少秒（没有压力时为 None），以及超过多久要加说明。
/// `aq_share`：aq 自己占着的设备，一句话；只有 aq 自己能说清的部分，aq 以外的由 agent 自己去查。
pub struct PressureNote {
    pub for_s: Option<i64>,
    pub warn_after_s: i64,
    pub aq_share: String,
}

/// 排队、等待中的对象加上 `waiting_for`：在等哪类资源。
/// 在等内存压力回落时另加 `mem_pressure_s`（已持续多久）；超过上限再加 `message`，仍然排队、不失败。
pub fn annotate_waiting(v: &mut Value, adm: &aq_core::admit::AdmitResult, p: &PressureNote) {
    let pending = matches!(v["status"].as_str(), Some("queued" | "waiting"));
    let Some(id) = v["id"].as_str().map(String::from) else { return };
    let Some(kinds) = adm.waiting_for.get(&id) else { return };
    if !pending || kinds.is_empty() {
        return;
    }
    v["waiting_for"] = json!(kinds.iter().map(|k| k.code()).collect::<Vec<_>>());
    // 只因排头预留没放行：告诉调用方是谁挡的，不必去猜或读源码
    if let Some(head) = adm.blocked_by.get(&id) {
        v["blocked_by"] = json!(head);
    }
    if let Some(g) = adm.disk_full.get(&id) {
        v["message"] = json!(disk_full_message(g));
        return;
    }
    if let (true, Some(s)) = (kinds.contains(&aq_core::admit::Kind::MemPressure), p.for_s) {
        v["mem_pressure_s"] = json!(s);
        if s >= p.warn_after_s {
            v["message"] = json!(format!(
                "System memory pressure has lasted {} minutes. {} Everything else is outside aq: check this machine's processes yourself \
                 (for example `top -o mem`) and confirm with the user before closing anything. Still queued; starts automatically once memory pressure drops.",
                s / 60,
                p.aq_share
            ));
        }
    }
}

/// 磁盘低于底线时给 agent 转告用户的话。
pub fn disk_full_message(g: &aq_core::admit::DiskGap) -> String {
    format!(
        "Disk is below the reserve: {} GB free, {} GB kept in reserve, {} GB short. Builds and new simulators wait until someone frees up disk space; \
         light tasks still run. Still queued; starts automatically once space is available.",
        gb(g.free_mb),
        gb(g.floor_mb),
        gb(g.short_mb())
    )
}

/// MB → 一位小数的 GB。
pub fn gb(mb: i64) -> String {
    format!("{:.1}", mb as f64 / 1024.0)
}

pub fn rejected(reason: &str, message: &str) -> Value {
    json!({"status": "rejected", "reason": reason, "message": message})
}

/// 真机判定拒绝：device_unavailable 带每台不可用的原因；有已连接但未声明的设备时带上它们和可粘贴的配置片段。
pub fn rejected_devices(reason: &str, message: &str, v: &aq_core::devices::Verdict) -> Value {
    let mut o = rejected(reason, message);
    if reason == "device_unavailable" {
        let list: Vec<Value> =
            v.unavailable.iter().map(|d| json!({"type": d.kind.as_str(), "id": d.id, "name": d.name, "why": d.why})).collect();
        o["unavailable"] = json!(list);
    }
    if !v.undeclared.is_empty() {
        let list: Vec<Value> = v.undeclared.iter().map(|d| json!({"type": d.kind.as_str(), "id": d.id, "name": d.name})).collect();
        o["undeclared"] = json!(list);
        o["config_snippet"] = json!(v.snippet);
    }
    o
}

pub fn rejected_with_id(id: &str, reason: &str, message: &str) -> Value {
    json!({"id": id, "status": "rejected", "reason": reason, "message": message})
}

/// 一组借用的设备（按请求顺序）：(类型, id)。
pub fn hold_devices(c: &aq_store::Conn, hold_id: &str) -> aq_store::Result<Vec<(String, String)>> {
    Ok(aq_store::devices(c)?
        .into_iter()
        .filter(|d| d.hold_id == hold_id)
        .map(|d| (d.dtype.as_str().to_string(), d.device.unwrap_or_default()))
        .collect())
}
