//! 放行时缺的资源类：给人看的说法和对外 JSON 的取值。

use crate::model::DeviceType;

/// 放行时可能缺的一类资源。排头缺哪类，后来者就不能用哪类。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Heavy,
    Mem,
    /// 系统报内存压力（warn、critical）或正在往交换区换出：要内存的一律不放行。
    MemPressure,
    /// 同一时间只冷启动一台 iOS 模拟器或 Android 实例。
    ColdStart,
    /// iOS 模拟器加 Android 实例已到台数上限。
    SimSlots,
    /// 剩余空间低于底线：只有人删文件才行，不预留给排头。只挡重任务和新建模拟器。
    DiskFull,
    /// 要用的编译槽正被另一条执行占着（值是槽的标识，只用来比较）。
    BuildSlot(String),
    Device(DeviceType),
    /// 指定了 id 的那台真机被借着。只占这一台，别人借同类型的其他真机不受影响。
    DeviceId(String),
    Account(String),
}

impl Kind {
    /// 内存类：账面或实际余量不够，或系统报内存压力。
    pub fn is_mem(&self) -> bool {
        matches!(self, Kind::Mem | Kind::MemPressure)
    }

    /// 给人看的「在等什么」。
    pub fn label(&self) -> String {
        match self {
            Kind::Heavy => "heavy slot".into(),
            Kind::Mem => "memory".into(),
            Kind::MemPressure => "memory pressure to ease".into(),
            Kind::ColdStart => "previous simulator to finish booting".into(),
            Kind::SimSlots => "simulator limit".into(),
            Kind::DiskFull => "disk (needs cleanup)".into(),
            Kind::BuildSlot(_) => "another build of this project to finish".into(),
            Kind::Device(t) => format!("device {t}"),
            Kind::DeviceId(d) => format!("device {d}"),
            Kind::Account(a) => format!("account {a}"),
        }
    }

    /// 对外 JSON 的 `waiting_for` 取值。
    pub fn code(&self) -> String {
        match self {
            Kind::Heavy => "heavy".into(),
            Kind::Mem => "mem".into(),
            Kind::MemPressure => "mem_pressure".into(),
            Kind::ColdStart => "cold_start".into(),
            Kind::SimSlots => "sim_slots".into(),
            Kind::DiskFull => "disk_full".into(),
            Kind::BuildSlot(_) => "build_slot".into(),
            Kind::Device(t) => format!("device:{t}"),
            Kind::DeviceId(d) => format!("device:{d}"),
            Kind::Account(a) => format!("account:{a}"),
        }
    }
}
