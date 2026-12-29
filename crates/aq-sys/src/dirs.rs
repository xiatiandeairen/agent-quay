//! 存储目录（XDG）。
//! 锁文件和数据库放在一起，不放 XDG_RUNTIME_DIR（macOS 默认不设，环境不一致时账本会分家）。

use std::fs;
use std::path::{Path, PathBuf};

use etcetera::base_strategy::{BaseStrategy, Xdg};

#[derive(Debug, Clone)]
pub struct Dirs {
    pub config_file: PathBuf,
    pub state: PathBuf,
    pub db: PathBuf,
    pub locks: PathBuf,
    pub holds: PathBuf,
    /// 靠试跑放行的执行，每条一个文件（文件名是执行 id；空的，实际用量超过 1G 后写进内容）。丢了只会按原估计全额记账。
    pub trials: PathBuf,
    /// 经 agb 编译的执行各要用哪个编译槽，一条一个文件。
    pub slots: PathBuf,
    pub logs: PathBuf,
    pub aq_log: PathBuf,
}

impl Dirs {
    pub fn resolve() -> Result<Dirs, String> {
        let x = Xdg::new().map_err(|e| format!("cannot find the HOME directory: {e}"))?;
        let state_root = x.state_dir().unwrap_or_else(|| x.home_dir().join(".local/state"));
        Ok(Self::at(&x.config_dir().join("aq/config.toml"), &state_root.join("aq")))
    }

    /// 是不是默认账本（`~/.local/state/aq`，不受 XDG_STATE_HOME 影响）。旧格式的设备名只由默认账本认领。
    pub fn is_default_state(&self) -> bool {
        let Some(default) = Self::default_state() else { return false };
        let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        canon(&self.state) == canon(&default)
    }

    /// 默认账本的状态目录 `~/.local/state/aq`；找不到 HOME 时为 None。
    pub fn default_state() -> Option<PathBuf> {
        Xdg::new().ok().map(|x| x.home_dir().join(".local/state/aq"))
    }

    /// 别的账本借出设备时，在默认账本这里留的主人信息。
    pub fn owners_dir(default_state: &Path) -> PathBuf {
        default_state.join("owners")
    }

    pub fn at(config_file: &Path, state: &Path) -> Dirs {
        Dirs {
            config_file: config_file.to_path_buf(),
            state: state.to_path_buf(),
            db: state.join("aq.db"),
            locks: state.join("locks"),
            holds: state.join("holds"),
            trials: state.join("trials"),
            slots: state.join("slots"),
            logs: state.join("logs"),
            aq_log: state.join("aq.log"),
        }
    }

    /// 建目录并确认可写；写不进去时报错并给出具体路径（沙箱需放行这个目录）。
    pub fn ensure(&self) -> Result<(), String> {
        for d in [&self.state, &self.locks, &self.holds, &self.trials, &self.slots, &self.logs] {
            fs::create_dir_all(d).map_err(|e| unwritable(d, &e))?;
        }
        let probe = self.state.join(".write-test");
        fs::write(&probe, b"").map_err(|e| unwritable(&self.state, &e))?;
        let _ = fs::remove_file(&probe); // 探测文件删不掉不影响后续，只是多一个空文件
        Ok(())
    }

    pub fn lock_file(&self, name: &str) -> PathBuf {
        self.locks.join(format!("{name}.lock"))
    }
    pub fn log_file(&self, exec_id: &str) -> PathBuf {
        self.logs.join(format!("{exec_id}.log"))
    }
    pub fn trial_file(&self, exec_id: &str) -> PathBuf {
        self.trials.join(exec_id)
    }
    /// 这条执行要用的编译槽（内容是槽的标识）；没有就没有这个文件。
    pub fn slot_file(&self, exec_id: &str) -> PathBuf {
        self.slots.join(exec_id)
    }
    /// 这组借用里精简的模拟器，一行一个 udid；没有就没有这个文件。
    pub fn slim_file(&self, hold_id: &str) -> PathBuf {
        self.holds.join(format!("{hold_id}.slim"))
    }
    /// 这组借用里从种子复制的模拟器，一行 `<udid> <做种子的那台的 udid>`；没有就没有这个文件。
    pub fn cloned_file(&self, hold_id: &str) -> PathBuf {
        self.holds.join(format!("{hold_id}.cloned"))
    }
    /// 借用结束时，这组里串过数据的模拟器，一行一个 udid；之后还要在归还和命令的结果里说，留一天。
    pub fn shared_file(&self, hold_id: &str) -> PathBuf {
        self.holds.join(format!("{hold_id}.shared"))
    }
    /// iOS 模拟器的种子和它们的说明；没开 `clone_sims` 过就没有这个目录。
    pub fn sim_seeds(&self) -> PathBuf {
        self.state.join("sim-seeds")
    }
    pub fn used_file(&self, hold_id: &str) -> PathBuf {
        self.holds.join(format!("{hold_id}.used"))
    }
}

fn unwritable(p: &Path, e: &std::io::Error) -> String {
    format!("state directory is not writable: {} ({e}). In a sandbox, add this directory to the writable paths", p.display())
}
