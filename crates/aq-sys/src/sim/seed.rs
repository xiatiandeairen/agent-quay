//! 种子克隆（配置 `clone_sims`）：每个机型加系统版本留一台启动过又关机的种子，借出时复制它，省掉系统第一次启动的初始化。
//! 种子放在 aq 状态目录下单独的设备目录里，从不启动，Xcode 和 `simctl list` 看不到；说明写在旁边的 json 里，不进账本。
//! 做种子的那台用这次借用的名字建在默认设备目录里：中途被杀时，由按名字的对账删掉，与普通半成品一样。
//! 副本第一次启动前要把数据里种子留下的 UDID 换成自己的，否则会读写别的设备目录里的文件（见 udid.rs）。
//! 做法参考 simlock 的 ADR 0061、0076。任何一步没做成都由调用方退回新建。

use std::collections::HashSet;
use std::fs::{File, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use aq_core::ports::Simulator;
use aq_core::seeds;
use serde::{Deserialize, Serialize};

use super::udid::{Finder, Swap};
use super::{is_udid, Rt, SimCtl};
use crate::cmd::{ok_text, Call};

/// 一台种子的说明；文件的修改时间是最近一次借出的时间。
#[derive(Serialize, Deserialize)]
struct Record {
    /// 系统的构建号；装了新构建就重做。
    build: String,
    /// 种子的 UDID；没做成时为空。
    udid: String,
    /// 做种子的那台的 UDID：数据里写着的是它。
    origin: String,
    /// 写着 `origin` 的文件和符号链接，相对种子目录。
    files: Vec<PathBuf>,
    /// 做种子、或从它复制连着失败了几次；做到能借出一台就清零。
    fails: u32,
    /// 最近一次失败的原因。
    why: String,
}

fn set(root: &Path) -> PathBuf {
    root.join("devices")
}

fn text(p: &Path) -> Result<&str, String> {
    p.to_str().ok_or_else(|| format!("path is not UTF-8: {}", p.display()))
}

fn record_path(root: &Path, model: &str, rt: &Rt) -> PathBuf {
    let key = blake3::hash(format!("{}\n{model}", rt.identifier).as_bytes()).to_hex();
    root.join(format!("{}.json", key.get(..16).unwrap_or_default()))
}

/// 读不出来的当没有：重做一台，旧的那台没有说明指着，会被清掉。
fn load(p: &Path) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// 先写临时文件再改名：中途被杀不会留下半份说明。
fn save(p: &Path, r: &Record) -> Result<(), String> {
    let tmp = p.with_extension(format!("{}.tmp", std::process::id())); // 复制时只有共用锁，两个进程可能同时写
    let bytes = serde_json::to_vec(r).map_err(|e| format!("cannot write the seed record: {e}"))?;
    std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, p)).map_err(|e| format!("cannot write {}: {e}", p.display()))
}

/// 复制时共用，做种子和清理时独占。拿不到就返回 None，不等：等的时间可能比新建一台还长。
fn lock(root: &Path, exclusive: bool) -> Result<Option<File>, String> {
    let p = root.join("lock");
    let e = |e: std::io::Error| format!("cannot lock {}: {e}", p.display());
    let f = File::options().create(true).truncate(false).write(true).open(&p).map_err(e)?;
    match if exclusive { f.try_lock() } else { f.try_lock_shared() } {
        Ok(()) => Ok(Some(f)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(x)) => Err(e(x)),
    }
}

/// 目录下的全部文件和符号链接：(路径, 是不是链接)。不跟着链接走。
fn walk(dir: &Path, out: &mut Vec<(PathBuf, bool)>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let t = e.file_type()?;
        if t.is_dir() {
            walk(&e.path(), out)?;
        } else if t.is_file() || t.is_symlink() {
            out.push((e.path(), t.is_symlink()));
        }
    }
    Ok(())
}

fn is_wal(p: &Path) -> bool {
    p.as_os_str().as_encoded_bytes().ends_with(b"-wal")
}

/// 找出写着 `origin` 的文件。SQLite 的 WAL 每帧带校验，不能直接改：先并回数据库；并不回去就不用这台种子。
fn files_naming(folder: &Path, origin: &str) -> Result<Vec<PathBuf>, String> {
    let finder = Finder::new(origin);
    let named = |p: &Path, link: bool| match finder.named_by(p, link) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        r => r.map_err(|e| format!("cannot read {}: {e}", p.display())),
    };
    let list = || {
        let mut v = vec![];
        walk(folder, &mut v).map_err(|e| format!("cannot list {}: {e}", folder.display())).map(|()| v)
    };
    for (wal, link) in list()?.into_iter().filter(|(p, _)| is_wal(p)) {
        if !named(&wal, link)? {
            continue;
        }
        let db = text(&wal)?.trim_end_matches("-wal").to_string();
        let argv = ["/usr/bin/sqlite3".into(), db, "PRAGMA wal_checkpoint(TRUNCATE);".into()];
        ok_text(&Call { argv: &argv, cwd: None, env: &[], stdin: None, timeout: Duration::from_secs(30) })?;
        if named(&wal, link)? {
            return Err(format!("{} still names the simulator it was copied from", wal.display()));
        }
    }
    let mut files = vec![];
    for (p, link) in list()? {
        if named(&p, link)? {
            files.push(p.strip_prefix(folder).map_err(|e| e.to_string())?.to_path_buf());
        }
    }
    Ok(files)
}

/// 副本第一次启动前，把种子留下的 UDID 换成自己的。
fn adopt(folder: &Path, r: &Record, own: &str) -> Result<(), String> {
    // 副本不在预想的目录里（如 HOME 被改过）时，下面会把每个文件都当成已经没有了，借出一台没换 UDID 的
    if !folder.join("data").is_dir() {
        return Err(format!("the copy is not in {}", folder.display()));
    }
    let swap = Swap::new(&r.origin, own)?;
    for f in &r.files {
        let p = folder.join(f);
        // LaunchServices 的应用数据库带自己的校验和，改了就作废；删掉，系统启动时会重建
        let done = if p.extension().is_some_and(|x| x == "csstore") {
            std::fs::remove_file(&p)
        } else {
            std::fs::symlink_metadata(&p).and_then(|m| swap.apply(&p, m.is_symlink()))
        };
        match done {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(format!("cannot update {}: {e}", p.display())),
            _ => {}
        }
    }
    Ok(())
}

impl SimCtl {
    /// 从种子复制一台并启动；还没有种子就先做。返回 UDID 和这次做了种子的说明。出错时不留半成品。
    pub(super) fn copy_seed(&self, root: &Path, name: &str, model: &str, rt: &Rt, slim: bool) -> Result<(String, Option<String>), String> {
        std::fs::create_dir_all(set(root)).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
        let path = record_path(root, model, rt);
        let made = self.ensure_seed(root, &path, name, model, rt)?;
        let _shared = lock(root, false)?.ok_or("the seeds are being changed by another aq process")?;
        let mut rec = load(&path).ok_or("the seed was just removed")?;
        let udid = self.copy_and_boot(root, &rec, name, slim).inspect_err(|e| {
            rec.fails += 1;
            rec.why.clone_from(e);
            let _ = save(&path, &rec); // 记不下只是下次再试一遍
        })?;
        rec.fails = 0;
        let _ = save(&path, &rec); // 顺带把修改时间改成现在；记不下只是可能早些被清掉，会重做
                                   // 启动好了就说明种子没问题；没精简成是名单的事，不算在它头上，完整的照样从它复制
        if let Err(e) = self.confirm(&udid, slim) {
            let _ = self.delete(&udid); // 删失败由按名字的对账兜底
            return Err(e);
        }
        Ok((udid, made))
    }

    /// 保证有一台能用的种子；这次新做了就返回一句说明。
    fn ensure_seed(&self, root: &Path, path: &Path, name: &str, model: &str, rt: &Rt) -> Result<Option<String>, String> {
        let known = || load(path).filter(|r| r.build == rt.build);
        // 种子被删或数据没了就当没有，当场重做；没做成过的 udid 是空的，也走重做
        let intact = |r: &Record| !r.udid.is_empty() && set(root).join(&r.udid).join("data").is_dir();
        let usable = |r: &Record| match seeds::set_aside(r.fails) {
            true => Some(Err(format!("the seed is set aside for a day: {}", r.why))),
            false => intact(r).then_some(Ok(None)),
        };
        if let Some(mut r) = known() {
            self.retire_if_leaking(path, &mut r);
        }
        if let Some(r) = known().as_ref().and_then(usable) {
            return r;
        }
        let _own = lock(root, true)?.ok_or("the seeds are in use by another aq process")?;
        let before = known();
        if let Some(r) = before.as_ref().and_then(usable) {
            return r; // 拿到锁之前别的进程刚做好
        }
        if let Some(old) = load(path) {
            self.remove_leaked(&old);
        }
        let _ = std::fs::remove_file(path); // 多半本来就没有；旧构建的说明删掉后，那台种子就没人指着了
        self.drop_unrecorded(root);
        let started = SystemTime::now();
        match self.make_seed(root, name, model, rt) {
            Ok(rec) => save(path, &rec)?,
            Err(why) => {
                let fails = before.map_or(0, |r| r.fails) + 1;
                let failed = Record { build: rt.build.clone(), udid: String::new(), origin: String::new(), files: vec![], fails, why };
                let _ = save(path, &failed); // 记不下只是下次再试一遍
                return Err(failed.why);
            }
        }
        let secs = started.elapsed().map_or(0, |d| d.as_secs());
        Ok(Some(format!("made a seed simulator for {model} on iOS {} in {secs}s; later ones are copied from it", rt.version)))
    }

    /// 新建一台完整的、等它第一次启动做完初始化、关机，复制进种子目录，再删掉它。
    fn make_seed(&self, root: &Path, name: &str, model: &str, rt: &Rt) -> Result<Record, String> {
        let origin = self.fresh(name, model, rt, false)?;
        let dir = set(root);
        let copied = self
            .call(&["shutdown", &origin], 120)
            .and_then(|_| self.call(&["clone", &origin, "aq-seed", text(&dir)?], 120))
            .and_then(|out| super::udid_of(&out, "clone"));
        let deleted = self.delete(&origin); // 删失败由按名字的对账兜底
        let udid = copied?;
        deleted?; // 途中被取消的借用，这台已被清理进程删掉，复制出来的不一定完整
        let files = files_naming(&dir.join(&udid), &origin)?; // 出错时这台没有说明指着，下次清理会删
        if files.is_empty() {
            // 启动过的模拟器一定有文件写着自己的 UDID：找不到就是数据不全，或系统换了写法、aq 认不出来
            return Err(format!("nothing in the seed names {origin}: its data is incomplete or in a format aq does not know"));
        }
        Ok(Record { build: rt.build.clone(), udid, origin, files, fails: 0, why: String::new() })
    }

    fn copy_and_boot(&self, root: &Path, rec: &Record, name: &str, slim: bool) -> Result<String, String> {
        let (seeds, home) = (set(root), text(&self.devices)?);
        let out = self.call(&["--set", text(&seeds)?, "clone", &rec.udid, name, home], 120)?;
        let udid = super::udid_of(&out, "clone")?;
        let ready = adopt(&self.devices.join(&udid), rec, &udid).and_then(|()| self.boot(&udid, slim));
        if let Err(e) = ready {
            let _ = self.delete(&udid); // 删失败由按名字的对账兜底
            return Err(e);
        }
        Ok(udid)
    }

    /// 做种子的那台早已删掉，它的目录又出现，说明有副本照着没换掉的 UDID 在往那里写。
    /// 有 device.plist 的是真设备（删它时失败了），不算。
    fn leaked_dir(&self, r: &Record) -> Option<PathBuf> {
        let dir = self.devices.join(&r.origin);
        (is_udid(&r.origin) && dir.is_dir() && !dir.join("device.plist").exists()).then_some(dir)
    }

    /// 副本会串数据的种子放一边。目录先留着：借出去的副本可能正在用，等种子被清掉时一起删。
    fn retire_if_leaking(&self, path: &Path, r: &mut Record) -> bool {
        if seeds::set_aside(r.fails) || self.leaked_dir(r).is_none() {
            return false;
        }
        r.fails = seeds::MAX_FAILS;
        r.why = format!("its copies share data in the folder of {}, the simulator it was made from", r.origin);
        let _ = save(path, r); // 记不下只是下次再查一遍
        true
    }

    fn remove_leaked(&self, r: &Record) {
        if let Some(dir) = self.leaked_dir(r) {
            let _ = std::fs::remove_dir_all(dir); // 删不掉只是多占地方，不再有副本从这台种子来
        }
    }

    /// 删掉种子目录里没有说明指着的：做到一半被杀留下的、旧构建的。要在独占锁里调。
    fn drop_unrecorded(&self, root: &Path) {
        let known: HashSet<String> = records(root).into_iter().filter_map(|(_, r)| r).map(|r| r.udid).collect();
        let Ok(dirs) = std::fs::read_dir(set(root)) else { return };
        for d in dirs.flatten() {
            let id = d.file_name().to_string_lossy().into_owned();
            if !is_udid(&id) || known.contains(&id) {
                continue;
            }
            let gone = text(&set(root)).and_then(|s| self.call(&["--set", s, "delete", &id], 120));
            if gone.is_err() {
                let _ = std::fs::remove_dir_all(d.path()); // simctl 不认识的半个副本；删不掉下次再删
            }
        }
    }

    /// 清理种子：该删的（`aq_core::seeds`）和没有说明的；`keep` 为 false（开关关了，或磁盘低于底线）时全删。返回删了哪些和原因。
    pub fn sweep_seeds(&self, root: &Path, keep: bool) -> Vec<String> {
        if !root.exists() {
            return vec![];
        }
        let Ok(Some(_own)) = lock(root, true) else { return vec![] }; // 正在用，下次再清
        let mut notes = vec![];
        for (p, mut rec) in records(root) {
            if let Some(r) = rec.as_mut().filter(|_| keep) {
                if self.retire_if_leaking(&p, r) {
                    notes.push(format!("seed simulator {} set aside for a day: {}", r.udid, r.why));
                }
            }
            let age = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).unwrap_or_default();
            let idle_ms = i64::try_from(age.as_millis()).unwrap_or(i64::MAX);
            let why = match &rec {
                Some(r) => seeds::removal(idle_ms, r.fails, keep),
                None => Some("its record is unreadable"),
            };
            let Some(why) = why else { continue };
            if std::fs::remove_file(&p).is_ok() {
                if let Some(r) = &rec {
                    self.remove_leaked(r);
                }
                notes.push(format!("seed simulator {} deleted: {why}", rec.map(|r| r.udid).unwrap_or_default()));
            }
        }
        self.drop_unrecorded(root);
        notes
    }
}

fn records(root: &Path) -> Vec<(PathBuf, Option<Record>)> {
    let Ok(rd) = std::fs::read_dir(root) else { return vec![] };
    rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).map(|p| (p.clone(), load(&p))).collect()
}
