//! 系统实测值：内存、磁盘、压力。

/// 系统报的内存压力（macOS `kern.memorystatus_vm_pressure_level`：1 正常、2 warn、4 critical）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pressure {
    #[default]
    Normal,
    Warn,
    Critical,
}

/// 系统实测值。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SysSample {
    pub mem_total_mb: i64,
    /// 内核判断的可用内存（macOS：`kern.memorystatus_level` 空闲百分比 × 物理内存）。
    pub mem_avail_mb: i64,
    pub disk_total_mb: i64,
    pub disk_free_mb: i64,
    pub pressure: Pressure,
    /// 距上次采样正在往交换区换出（换出页数增量超过阈值）。
    pub swapping: bool,
}

impl SysSample {
    /// 内存吃紧：压力不是正常，或正在换出。
    pub fn mem_tight(&self) -> bool {
        self.pressure != Pressure::Normal || self.swapping
    }
}

/// 磁盘低于底线时的账：此刻剩余、保留底线（MB）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskGap {
    pub free_mb: i64,
    pub floor_mb: i64,
}

impl DiskGap {
    /// 还差多少才回到底线。
    pub fn short_mb(&self) -> i64 {
        self.floor_mb - self.free_mb
    }
}
