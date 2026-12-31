//! 进程探测（macOS libproc）：启动时间、进程组成员、常驻内存、父进程链。
//! 判断进程是否还在时同时核对进程号和启动时间。

use std::collections::{HashMap, HashSet};

use aq_core::model::ProcId;
use aq_core::ports::Procs;
use aq_core::usage::ProcInfo;

const PROC_ALL_PIDS: u32 = 1;
const PROC_PGRP_ONLY: u32 = 2;
const PROC_PPID_ONLY: u32 = 6;

pub struct RealProcs;

fn bsdinfo(pid: i64) -> Option<libc::proc_bsdinfo> {
    let pid = i32::try_from(pid).ok()?;
    if pid <= 0 {
        return None;
    }
    let mut info: libc::proc_bsdinfo = unsafe_zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: info 是足够大的已初始化缓冲区，size 与其类型一致。
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (n == size).then_some(info)
}

fn unsafe_zeroed<T: Copy>() -> T {
    // SAFETY: 只用于 libc 的纯数据结构体（全零是合法值）。
    unsafe { std::mem::zeroed() }
}

fn start_ms(i: &libc::proc_bsdinfo) -> i64 {
    (i.pbi_start_tvsec as i64) * 1000 + (i.pbi_start_tvusec as i64) / 1000
}

fn cstr(buf: &[libc::c_char]) -> String {
    let bytes: Vec<u8> = buf.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// 读进程的 KERN_PROCARGS2 到 buf（buf 长度不小于 kern.argmax），返回实际字节数。别的用户的进程读不到。
fn procargs_into(pid: i32, buf: &mut [u8]) -> Option<usize> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = buf.len();
    // SAFETY: buf 有 size 字节可写。
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &raw mut size, std::ptr::null_mut(), 0) } != 0 || size < 8 {
        return None;
    }
    Some(size)
}

/// kern.argmax：KERN_PROCARGS2 最多返回多少字节。
fn argmax() -> usize {
    let mut v: libc::c_int = 0;
    let mut size: libc::size_t = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: v 是 c_int 大小的可写缓冲区。
    let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 2, (&raw mut v).cast(), &raw mut size, std::ptr::null_mut(), 0) };
    if rc == 0 && v > 0 {
        v as usize
    } else {
        1024 * 1024
    }
}

/// 解析 KERN_PROCARGS2：argc（4 字节）| 可执行路径 \0 | 填充 \0 | argv[0] \0 … argv[argc-1] \0 | 环境变量…（不读）。
fn parse_procargs(buf: &[u8]) -> Option<(String, Vec<String>)> {
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?).max(0) as usize;
    let rest = buf.get(4..)?;
    let exe_end = rest.iter().position(|b| *b == 0)?;
    let exe = String::from_utf8_lossy(&rest[..exe_end]).into_owned();
    let after = &rest[exe_end..];
    let start = after.iter().position(|b| *b != 0).unwrap_or(after.len());
    let argv = after[start..].split(|b| *b == 0).take(argc).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    Some((exe, argv))
}

/// argv[0] 的文件名（KERN_PROCARGS2）。Claude Code 会把进程名改成版本号（如 2.1.322），
/// 可执行文件也按版本命名，只有 argv[0] 还是 "claude"，所以按它识别借用者。
fn argv0_name(pid: i64) -> Option<String> {
    let pid = i32::try_from(pid).ok()?;
    let mut buf = vec![0u8; argmax()];
    let n = procargs_into(pid, &mut buf)?;
    let (_, argv) = parse_procargs(&buf[..n])?;
    let s = argv.into_iter().next()?;
    let base = s.rsplit('/').next().unwrap_or(&s).trim_start_matches('-').to_string();
    (!base.is_empty()).then_some(base)
}

/// 本机所有进程（进程号、父进程号、可执行文件路径、argv），供判定设备是否在用。
/// 读不到 argv 的（别的用户的进程）argv 为空；`aq_descendant` 由 aq-core 的 usage 模块填。
pub fn list_all() -> Vec<ProcInfo> {
    let mut buf = vec![0u8; argmax()];
    let mut out = vec![];
    for pid in list_pids(PROC_ALL_PIDS, 0) {
        let Some(info) = bsdinfo(i64::from(pid)) else { continue };
        let parsed = procargs_into(pid, &mut buf).and_then(|n| parse_procargs(&buf[..n]));
        let (exe, argv) = parsed.unwrap_or_else(|| (pid_path(pid), vec![]));
        out.push(ProcInfo { pid: i64::from(pid), ppid: i64::from(info.pbi_ppid), exe, argv, aq_descendant: false });
    }
    out
}

/// 可执行文件路径（proc_pidpath）；读不到为空。
fn pid_path(pid: i32) -> String {
    let mut buf = vec![0u8; 4 * 1024];
    // SAFETY: buf 有 len 字节可写。
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return String::new();
    }
    buf.truncate(n as usize);
    String::from_utf8_lossy(&buf).into_owned()
}

fn list_pids(kind: u32, arg: i64) -> Vec<i32> {
    let Ok(arg) = u32::try_from(arg) else { return vec![] };
    // 全部进程时按系统给的数量再留余量；进程组 1024 个够用
    let cap = if kind == PROC_ALL_PIDS {
        // SAFETY: buffer 为空时只返回所需字节数。
        let need = unsafe { libc::proc_listpids(kind, arg, std::ptr::null_mut(), 0) };
        (need.max(0) as usize / std::mem::size_of::<i32>()) + 256
    } else {
        1024
    };
    let mut buf = vec![0i32; cap];
    let bytes = (buf.len() * std::mem::size_of::<i32>()) as i32;
    // SAFETY: buf 有 bytes 字节可写。
    let n = unsafe { libc::proc_listpids(kind, arg, buf.as_mut_ptr().cast(), bytes) };
    if n <= 0 {
        return vec![];
    }
    buf.truncate(n as usize / std::mem::size_of::<i32>());
    buf.into_iter().filter(|p| *p > 0).collect()
}

/// 进程组内的所有进程号。
pub fn group_members(pgid: i64) -> Vec<i32> {
    list_pids(PROC_PGRP_ONLY, pgid)
}

/// 进程组成员加上它们的所有后代（沿父进程号找）。xcodebuild 的 SWBBuildService 会另开进程组，
/// 编译进程都在它下面，只看进程组会一核都测不到（实测）。
pub fn tree_members(pgid: i64) -> Vec<i32> {
    let Some(table) = proc_table() else { return walk_tree(group_members(pgid), |p| list_pids(PROC_PPID_ONLY, i64::from(p))) };
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    for r in &table {
        children.entry(r.ppid).or_default().push(r.pid);
    }
    let group = table.iter().filter(|r| i64::from(r.pgid) == pgid).map(|r| r.pid).collect();
    walk_tree(group, |p| children.remove(&p).unwrap_or_default())
}

/// 从这几个进程出发，沿「子进程有哪些」找全所有后代。
fn walk_tree(mut todo: Vec<i32>, mut children: impl FnMut(i32) -> Vec<i32>) -> Vec<i32> {
    let mut seen: HashSet<i32> = todo.iter().copied().collect();
    while let Some(p) = todo.pop() {
        for c in children(p) {
            if seen.insert(c) {
                todo.push(c);
            }
        }
    }
    seen.into_iter().collect()
}

/// 全机进程表里的一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Row {
    pid: i32,
    ppid: i32,
    pgid: i32,
}

/// `struct kinfo_proc`（sys/sysctl.h，64 位）的长度和三个字段的位置；libc 没有定义它。
const KINFO_LEN: usize = 648;
const KINFO_PID: usize = 40;
const KINFO_PPID: usize = 560;
const KINFO_PGID: usize = 564;

/// 一次系统调用读出全机进程表。逐个进程问「你的子进程有哪些」时，系统每次都要翻一遍全机进程：
/// 61 个进程的树要 5 倍的 CPU 时间，机器被压到节能核上时中位 117～172 毫秒，而且是拿着账本写锁做的（2026-12-31）。
/// 读不到为 None（有的沙箱只禁这一项），调用方退回逐个问。
fn proc_table() -> Option<Vec<Row>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL, 0];
    for _ in 0..3 {
        let mut need: libc::size_t = 0;
        // SAFETY: buffer 为空时只返回所需字节数。
        if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &raw mut need, std::ptr::null_mut(), 0) } != 0 {
            return None;
        }
        let mut buf = vec![0u8; need + KINFO_LEN * 128];
        let mut size: libc::size_t = buf.len();
        // SAFETY: buf 有 size 字节可写。
        if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &raw mut size, std::ptr::null_mut(), 0) } == 0 {
            return Some(buf[..size.min(buf.len())].chunks_exact(KINFO_LEN).filter_map(row).collect());
        } // 两次调用之间进程变多、放不下：重来
    }
    None
}

fn row(r: &[u8]) -> Option<Row> {
    let at = |o: usize| r.get(o..o + 4).and_then(|b| b.try_into().ok()).map(i32::from_ne_bytes);
    Some(Row { pid: at(KINFO_PID)?, ppid: at(KINFO_PPID)?, pgid: at(KINFO_PGID)? }).filter(|r| r.pid > 0)
}

/// 单个进程的常驻内存（字节）。
pub fn rss_bytes(pid: i32) -> u64 {
    let mut ti: libc::proc_taskinfo = unsafe_zeroed();
    let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
    // SAFETY: ti 是足够大的已初始化缓冲区。
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, (&raw mut ti).cast(), size) };
    if n == size {
        ti.pti_resident_size
    } else {
        0
    }
}

#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

extern "C" {
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

/// proc_taskinfo 的 CPU 时间是 mach 时钟单位（Apple Silicon 上 1 单位 = 125/3 纳秒），换算成纳秒。
fn mach_to_ns(t: u64) -> u64 {
    static TB: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    let (n, d) = *TB.get_or_init(|| {
        let mut tb = Timebase { numer: 1, denom: 1 };
        // SAFETY: tb 是有效的可写结构体。
        let rc = unsafe { mach_timebase_info(&raw mut tb) };
        if rc == 0 && tb.denom != 0 {
            (u64::from(tb.numer), u64::from(tb.denom))
        } else {
            (1, 1)
        }
    });
    (u128::from(t) * u128::from(n) / u128::from(d)) as u64
}

/// 单个进程的累计 CPU 时间（用户态 + 内核态，纳秒）。
pub fn cpu_ns(pid: i32) -> Option<u64> {
    let mut ti: libc::proc_taskinfo = unsafe_zeroed();
    let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
    // SAFETY: ti 是足够大的已初始化缓冲区。
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, (&raw mut ti).cast(), size) };
    (n == size).then(|| mach_to_ns(ti.pti_total_user.saturating_add(ti.pti_total_system)))
}

impl Procs for RealProcs {
    fn start_time(&self, pid: i64) -> Option<i64> {
        bsdinfo(pid).map(|i| start_ms(&i))
    }

    fn group_alive(&self, leader: ProcId) -> bool {
        match self.start_time(leader.pid) {
            Some(t) if t == leader.started_at => true,
            Some(_) => false, // 进程号已被别的进程复用
            None => !group_members(leader.pid).is_empty(),
        }
    }

    fn group_mem_mb(&self, pgid: i64) -> i64 {
        // 按进程树合计：xcodebuild 的编译进程在另开进程组的 SWBBuildService 下面
        let total: u64 = tree_members(pgid).into_iter().map(rss_bytes).sum();
        (total / (1024 * 1024)) as i64
    }

    fn group_cpu_ns(&self, pgid: i64) -> Vec<(i64, u64)> {
        tree_members(pgid).into_iter().filter_map(|p| cpu_ns(p).map(|ns| (i64::from(p), ns))).collect()
    }

    fn ancestors(&self, pid: i64) -> Vec<(i64, String, i64)> {
        let mut out = vec![];
        let mut cur = pid;
        for _ in 0..64 {
            let Some(i) = bsdinfo(cur) else { break };
            let kernel = if i.pbi_name[0] != 0 { cstr(&i.pbi_name) } else { cstr(&i.pbi_comm) };
            let name = argv0_name(cur).unwrap_or(kernel);
            out.push((cur, name, start_ms(&i)));
            if i.pbi_ppid <= 1 {
                break;
            }
            cur = i.pbi_ppid as i64;
        }
        out
    }
}

/// 本进程的启动时间。
pub fn self_start_ms() -> i64 {
    RealProcs.start_time(std::process::id() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 字段位置是手写的：和另一条系统接口逐个进程对。两次读取之间换了父进程、退出的不算，所以容许个别对不上。
    #[test]
    fn proc_table_agrees_with_proc_pidinfo() {
        let table = proc_table().unwrap();
        let known: Vec<(Row, Row)> = table
            .iter()
            .filter_map(|r| {
                let i = bsdinfo(i64::from(r.pid))?;
                Some((*r, Row { pid: i.pbi_pid as i32, ppid: i.pbi_ppid as i32, pgid: i.pbi_pgid as i32 }))
            })
            .collect();
        let same = known.iter().filter(|(a, b)| a == b).count();
        assert!(known.len() > 20 && same * 100 >= known.len() * 95, "{same}/{}", known.len());
        assert!(table.iter().any(|r| i64::from(r.pid) == i64::from(std::process::id())), "有自己");
    }

    /// 一次读全机进程表，和读不到时退回的逐个问，找到的是同一批进程。
    #[test]
    fn both_ways_find_the_same_tree() {
        use std::os::unix::process::CommandExt;
        // 两个 cat 读着同一根管道，测完关掉管道就自己退出
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", "exec 3<&0; cat <&3 & cat <&3 & wait"]).stdin(std::process::Stdio::piped()).process_group(0);
        let mut c = sh.spawn().unwrap();
        let pg = i64::from(c.id());
        let sorted = |mut v: Vec<i32>| {
            v.sort_unstable();
            v
        };
        let asking = || sorted(walk_tree(group_members(pg), |p| list_pids(PROC_PPID_ONLY, i64::from(p))));
        let t = std::time::Instant::now();
        while asking().len() < 3 && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let (a, b) = (asking(), sorted(tree_members(pg)));
        let _ = c.wait(); // 会先关掉管道
        assert_eq!(a.len(), 3);
        assert_eq!(a, b);
    }
}
