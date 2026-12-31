//! 运行上下文：目录、配置、时间阈值、账本连接、外部能力。每条 aq 命令开头建一个。

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aq_core::capacity::Limits;
use aq_core::ports::Clock;
use aq_store::Store;
use aq_sys::clock::RealClock;
use aq_sys::dirs::Dirs;
use aq_sys::git::RealGit;
use aq_sys::lock::LockDir;
use aq_sys::procs::RealProcs;
use aq_sys::sim::SimCtl;
use aq_sys::sysres::RealSys;

use super::error::AppError;
use crate::config::Config;

/// 时间与容量阈值。这里的默认值就是正式值；验收测试用同名的 AQ_T_* 环境变量缩短。
#[derive(Debug, Clone)]
pub struct Tuning {
    pub poll: Duration,
    pub kill_grace: Duration,
    pub simgc_every_ms: i64,
    pub log_cap_bytes: u64,
    pub log_total_bytes: u64,
    pub keep: i64,
    pub default_wait_s: u64,
    /// 运行中纠正重任务的观察窗口（文档：10 秒）。
    pub heavy_window_ms: i64,
    /// 内存压力挡住多久后在输出里加说明。正式值 10 分钟。
    pub pressure_warn_ms: i64,
    /// 拿账本写锁最多等多久。前台 60 秒：agent 单条命令通常 2 分钟上限，要在那之前给出回答；
    /// 后台 10 分钟：退出了要由别人拿着锁重新拉起，命令刚跑完的结果也会丢，所以原地等。
    pub lock_wait: Duration,
}

/// 占着写锁超过这么久就记进 aq.log：平时一次只占几毫秒。
const SLOW_LOCK: Duration = Duration::from_secs(1);

/// 这次占着写锁时，慢的两步各花了多久。
#[derive(Debug, Default)]
pub struct LockSpent {
    pub probing: Cell<Duration>,
    pub starting: Cell<Duration>,
}

/// 执行 f，用时加到 `to` 上。
pub fn timed<T>(to: &Cell<Duration>, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let out = f();
    to.set(to.get() + t.elapsed());
    out
}

/// 一组借用里要特别说明的设备，各是一串 UDID。
#[derive(Debug, Default)]
pub struct Marks {
    pub slim: Vec<String>,
    pub cloned: Vec<String>,
    /// 和别的副本串了数据的；借用结束后也还在。
    pub shared: Vec<String>,
}

fn append(path: &std::path::Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(format!("{line}\n").as_bytes())
}

fn env_i64(k: &str) -> Option<i64> {
    std::env::var(k).ok().and_then(|v| v.parse().ok())
}

impl Tuning {
    pub fn from_env(foreground: bool) -> (Tuning, Limits) {
        let d = Limits::default();
        let lim = Limits {
            idle_reclaim_ms: env_i64("AQ_T_IDLE_RECLAIM_S").map_or(d.idle_reclaim_ms, |s| s * 1000),
            default_hold_ms: env_i64("AQ_T_DEFAULT_HOLD_S").map_or(d.default_hold_ms, |s| s * 1000),
            timeout_min_s: env_i64("AQ_T_TIMEOUT_MIN_S").unwrap_or(d.timeout_min_s),
            timeout_max_s: env_i64("AQ_T_TIMEOUT_MAX_S").unwrap_or(d.timeout_max_s),
            alone_after_ms: env_i64("AQ_T_ALONE_AFTER_S").map_or(d.alone_after_ms, |s| s * 1000),
        };
        let t = Tuning {
            poll: Duration::from_millis(env_i64("AQ_T_POLL_MS").unwrap_or(1000) as u64),
            kill_grace: Duration::from_millis(env_i64("AQ_T_KILL_GRACE_MS").unwrap_or(10_000) as u64),
            simgc_every_ms: env_i64("AQ_T_SIMGC_S").unwrap_or(600) * 1000,
            log_cap_bytes: env_i64("AQ_T_LOG_CAP_MB").unwrap_or(200) as u64 * 1024 * 1024,
            log_total_bytes: env_i64("AQ_T_LOG_TOTAL_MB").unwrap_or(2048) as u64 * 1024 * 1024,
            keep: env_i64("AQ_T_KEEP").unwrap_or(5000),
            default_wait_s: 100,
            heavy_window_ms: env_i64("AQ_T_HEAVY_WINDOW_S").unwrap_or(10) * 1000,
            pressure_warn_ms: env_i64("AQ_T_PRESSURE_WARN_S").unwrap_or(600) * 1000,
            lock_wait: Duration::from_secs(env_i64("AQ_T_LOCK_WAIT_S").unwrap_or(if foreground { 60 } else { 600 }) as u64),
        };
        (t, lim)
    }
}

/// 放开写锁时：占得太久就记一行，写明慢在哪。
fn log_slow_lock(log: PathBuf, by: &'static str, spent: Rc<LockSpent>) -> impl Fn(Duration) {
    move |held| {
        let (probing, starting) = (spent.probing.take(), spent.starting.take());
        if held >= SLOW_LOCK {
            let s = |d: Duration| d.as_secs_f64();
            let msg = format!(
                "held the ledger lock for {:.1}s (probing the machine {:.1}s, starting processes {:.1}s)",
                s(held),
                s(probing),
                s(starting)
            );
            aq_sys::applog::note(&log, RealClock.now_ms(), "", &msg, by);
        }
    }
}

pub struct Ctx {
    pub dirs: Dirs,
    pub config: Config,
    pub tuning: Tuning,
    pub limits: Limits,
    pub clock: RealClock,
    pub procs: RealProcs,
    pub git: RealGit,
    pub sys: RealSys,
    pub locks: LockDir,
    pub exe: PathBuf,
    /// 触发命令名，写进 aq.log；"aq" 是用户敲的命令，其余是后台进程。
    pub by: &'static str,
    /// 命令开始的时刻：`--wait` 从这里算起，等写锁的时间也在内。
    pub started: Instant,
    pub lock_spent: Rc<LockSpent>,
    /// 本账本标识，写进虚拟设备名；对账只删带本标识的设备。
    pub ledger: String,
    /// 默认账本也认领旧格式（不带标识）的设备名。
    pub default_ledger: bool,
}

impl Ctx {
    pub fn open(by: &'static str) -> Result<(Ctx, Store), AppError> {
        let started = Instant::now();
        let dirs = Dirs::resolve().map_err(AppError::Fatal)?;
        let config = Config::load(&dirs.config_file, aq_sys::sysres::physical_mem_mb()).map_err(AppError::Usage)?;
        dirs.ensure().map_err(AppError::Fatal)?;
        let mut store = Store::open(&dirs.db).map_err(AppError::from)?;
        if store.rebuilt() {
            eprintln!("aq: the ledger schema changed; started a fresh ledger at {}", dirs.db.display());
        }
        let (tuning, limits) = Tuning::from_env(by == "aq");
        store.wait_for_lock(tuning.lock_wait)?;
        let lock_spent = Rc::new(LockSpent::default());
        store.on_unlock(log_slow_lock(dirs.aq_log.clone(), by, lock_spent.clone()));
        let exe = std::env::current_exe().map_err(|e| AppError::Fatal(format!("cannot find the aq executable: {e}")))?;
        let canon = std::fs::canonicalize(&dirs.state).unwrap_or_else(|_| dirs.state.clone());
        let ledger = aq_core::devname::ledger_tag(&canon.to_string_lossy());
        let default_ledger = dirs.is_default_state();
        let ctx = Ctx {
            ledger,
            default_ledger,
            sys: RealSys::new(dirs.state.clone()),
            locks: LockDir { dir: dirs.locks.clone() },
            git: RealGit { budget: Duration::from_secs(30) },
            dirs,
            config,
            tuning,
            limits,
            clock: RealClock,
            procs: RealProcs,
            exe,
            by,
            started,
            lock_spent,
        };
        Ok((ctx, store))
    }

    /// `--wait` 的期限；没写按默认 100 秒。
    pub fn deadline(&self, wait_s: Option<u64>) -> Instant {
        self.started + Duration::from_secs(wait_s.unwrap_or(self.tuning.default_wait_s))
    }

    /// 等待节奏：先 50ms，逐次翻倍到 poll（默认 1 秒）；不超过 deadline。
    /// 没人排队时短命令几乎不多等，长任务仍按每秒一次读库。
    pub fn pace(&self, round: u32, deadline: Option<std::time::Instant>) {
        let step = Duration::from_millis(50u64.saturating_mul(1 << round.min(10))).min(self.tuning.poll);
        let step = match deadline {
            Some(d) => step.min(d.saturating_duration_since(std::time::Instant::now())),
            None => step,
        };
        std::thread::sleep(step.max(Duration::from_millis(10)));
    }

    /// 借用者：按环境变量认出已验证的 agent，再沿父进程链找到它的会话主进程 (pid, 名字, 启动时间)；
    /// 认不出或链上找不到返回 None。
    pub fn agent(&self) -> Option<(i64, String, i64)> {
        use aq_core::ports::Procs;
        let v = aq_sys::agent::verified()?;
        let ppid = i64::from(std::os::unix::process::parent_id());
        self.procs.ancestors(ppid).into_iter().find(|(_, name, _)| *name == v.argv0)
    }

    /// 借用结束：删掉 .used（闲置起点）、.slim（哪几台是精简的）和 .cloned（哪几台是从种子复制的），都只有 aq 自己读写。
    /// 串过数据的另记一笔：借用可能是自动收回的，借用方事后归还、查命令结果时还要告诉它。
    pub fn clear_hold_files(&self, id: &str) {
        let shared = self.device_marks(id).shared;
        if !shared.is_empty() {
            let _ = std::fs::write(self.dirs.shared_file(id), shared.join("\n"));
            // 记不下只是少提醒这一次
        }
        self.forget_hold_files(id);
    }

    /// 只删不记：给还没借出去的半成品用。
    pub fn forget_hold_files(&self, id: &str) {
        let _ = std::fs::remove_file(self.dirs.used_file(id)); // 文件不在就算已删
        let _ = std::fs::remove_file(self.dirs.slim_file(id)); // 多半本来就没有
        let _ = std::fs::remove_file(self.dirs.cloned_file(id)); // 同上
    }

    /// 记下这台是精简的、是从种子复制的，在变成 held 之前写好：借用方看到 held 时就要知道。记不下就不能借出这台。
    /// 放在文件里不进账本：账本加一列会让旧账本整个清空，历史实测全丢。
    /// 一台一行往后加，写坏了也不影响前面几台的记录。
    pub fn mark_device(&self, id: &str, dev: &aq_core::ports::Created) -> Result<(), String> {
        let udid = &dev.id;
        if dev.slim {
            append(&self.dirs.slim_file(id), udid).map_err(|e| format!("cannot record that {udid} is slim: {e}"))?;
        }
        if let Some(origin) = &dev.cloned {
            append(&self.dirs.cloned_file(id), &format!("{udid} {origin}"))
                .map_err(|e| format!("cannot record that {udid} is a copy: {e}"))?;
        }
        Ok(())
    }

    /// 这组借用里要特别说明的设备：精简的、从种子复制的、正和别的副本串数据的。
    pub fn device_marks(&self, id: &str) -> Marks {
        let lines = |p| std::fs::read_to_string(p).map(|s| s.lines().map(String::from).collect::<Vec<_>>()).unwrap_or_default();
        let mut m = Marks { slim: lines(self.dirs.slim_file(id)), shared: lines(self.dirs.shared_file(id)), ..Marks::default() };
        for l in lines(self.dirs.cloned_file(id)) {
            let Some((udid, origin)) = l.split_once(' ') else { continue };
            if self.sim().shares_data(origin) {
                m.shared.push(udid.into());
            }
            m.cloned.push(udid.into());
        }
        m
    }

    /// 还借着的副本里，有没有从这台做的种子复制的。
    pub fn copies_in_use(&self, origin: &str) -> bool {
        self.hold_files(".cloned").iter().any(|(_, p)| std::fs::read_to_string(p).is_ok_and(|s| s.contains(origin)))
    }

    /// `holds/` 下这种后缀的文件：(借用 id, 路径)。
    pub fn hold_files(&self, suffix: &str) -> Vec<(String, std::path::PathBuf)> {
        let Ok(rd) = std::fs::read_dir(&self.dirs.holds) else { return vec![] };
        rd.flatten().filter_map(|f| Some((f.file_name().to_str()?.strip_suffix(suffix)?.to_string(), f.path()))).collect()
    }

    /// 命令里写着的设备，有没有和别的副本串过数据的：它的结果不可信。
    pub fn argv_uses_shared_data(&self, argv: &[String]) -> bool {
        let ids = [".cloned", ".shared"].into_iter().flat_map(|s| self.hold_files(s));
        ids.flat_map(|(id, _)| self.device_marks(&id).shared).any(|u| aq_core::usage::argv_mentions(argv, &u))
    }

    /// 记下这条执行是不是靠试跑放行的，在它变成运行中的同一事务里、提交前写好。
    /// 不是试跑的要删掉旧记录（上次写完还没提交就崩溃会留下），不然会按 1G 少记。写失败按原估计全额记账，偏保守。
    pub fn mark_trial(&self, id: &str, on_trial: bool) {
        let f = self.dirs.trial_file(id);
        if !on_trial {
            let _ = std::fs::remove_file(f); // 多半本来就没有
        } else if let Err(e) = std::fs::write(f, b"") {
            self.log_note(id, &format!("cannot record the trial ({e}); booked at the full estimate"));
        }
    }

    pub fn now(&self) -> i64 {
        self.clock.now_ms()
    }

    pub fn sim(&self) -> SimCtl {
        let seeds = self.config.clone_sims.then(|| self.dirs.sim_seeds());
        SimCtl::from_env(&self.config.ios_sim_model, self.config.slim_sims, seeds)
    }

    pub fn emu(&self) -> aq_sys::emu::Emulator {
        aq_sys::emu::Emulator {
            nice: self.config.nice,
            ..aq_sys::emu::Emulator::from_env(&self.config.android_avd, &self.dirs.state.join("emu"))
        }
    }

    /// 虚拟设备的后端：ios-sim → simctl，android-emu → emulator，browser → agent-browser，desktop → agent-desktop 会话名。
    /// 真机没有后端（返回 None）。
    pub fn virtual_backend(&self, t: aq_core::model::DeviceType) -> Option<Box<dyn aq_core::ports::Simulator>> {
        use aq_core::model::DeviceType;
        match t {
            DeviceType::IosSim => Some(Box::new(self.sim())),
            DeviceType::AndroidEmu => Some(Box::new(self.emu())),
            DeviceType::Browser => Some(Box::new(aq_sys::browser::AgentBrowser::from_env(self.config.nice))),
            DeviceType::Desktop => Some(Box::new(aq_sys::desktop::AgentDesktop)),
            DeviceType::IosDevice | DeviceType::AndroidDevice => None,
        }
    }

    /// 虚拟设备名：aq-<账本标识>-<借用id>-<序号>。
    pub fn device_name(&self, hold_id: &str, seq: i64) -> String {
        aq_core::devname::name(&self.ledger, hold_id, seq)
    }

    /// held 借用距借期到还有多少秒；没借到时为 None。
    pub fn expires_in_s(&self, h: &aq_store::HoldRow) -> Option<i64> {
        h.acquired_at.map(|a| (a + h.request.hold_ms(self.limits.default_hold_ms) - self.now()) / 1000)
    }

    /// 设备名属于本账本的哪组借用；别的账本或认不出的名字为 None。
    pub fn my_hold_of(&self, name: &str) -> Option<String> {
        match aq_core::devname::owner(name, &self.ledger, self.default_ledger) {
            aq_core::devname::Owner::Mine(h) => Some(h),
            aq_core::devname::Owner::Other => None,
        }
    }

    /// 记下内存压力从什么时候开始：状态目录 `mem-pressure-since` 的修改时间就是开始时刻。
    /// 每次检查时更新：紧张且文件不在就建，不紧张就删。
    pub fn track_pressure(&self, tight: bool) {
        let f = self.dirs.state.join("mem-pressure-since");
        if !tight {
            let _ = std::fs::remove_file(&f); // 本来就不在也无妨
        } else if !f.exists() {
            let _ = std::fs::write(&f, b""); // 写不进去只是少了「持续多久」
        }
    }

    pub fn log_transition(&self, id: &str, from: &str, to: &str, reason: &str) {
        aq_sys::applog::transition(&self.dirs.aq_log, self.now(), id, from, to, reason, self.by);
    }

    pub fn log_note(&self, id: &str, msg: &str) {
        aq_sys::applog::note(&self.dirs.aq_log, self.now(), id, msg, self.by);
    }
}
