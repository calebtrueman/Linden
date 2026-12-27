//! How busy the computer is.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Disk {
    /// Disks have no letters here. They are counted, and `place` knows where each one is.
    pub letter: char,
    pub label: String,
    pub free: u64,
    pub total: u64,
    /// How much of the time the drive it is on was at work, 0–1.
    pub busy: f32,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Stats {
    /// 0–1.
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disks: Vec<Disk>,
    /// Bytes per second.
    pub down: f64,
    pub up: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub exe: String,
    pub cpu: f32,
    pub memory: u64,
}
#[derive(Default)]
pub struct Sampler {
    cpu: (u64, u64),
    net: Option<(u64, u64, Instant)>,
    /// Milliseconds at work of each drive, and when that was.
    drives: HashMap<String, (u64, Instant)>,
    /// `(start, time used)` for each process.
    per_process: HashMap<u32, (u64, u64)>,
    process_total: u64,
    top_at: Option<Instant>,
}

/// Idle time and all time.
fn cpu_times(stat: &str) -> (u64, u64) {
    let v: Vec<u64> = stat.lines().next().unwrap_or("").split_whitespace().skip(1).take(8).filter_map(|n| n.parse().ok()).collect();
    // Waiting for a disk is idling, too.
    (v.get(3).unwrap_or(&0) + v.get(4).unwrap_or(&0), v.iter().sum())
}
fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}
fn memory(info: &str) -> (u64, u64) {
    let get = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)).and_then(|l| l.trim().trim_end_matches(" kB").parse::<u64>().ok()).unwrap_or(0) * 1024;
    (get("MemTotal:"), get("MemAvailable:"))
}
/// Bytes received and sent over real adapters. What goes through a tunnel or a bridge is counted there already.
fn traffic() -> (u64, u64) {
    let mut sum = (0, 0);
    for l in read("/proc/net/dev").lines().skip(2) {
        let Some((name, rest)) = l.split_once(':') else { continue };
        if !std::path::Path::new(&format!("/sys/class/net/{}/device", name.trim())).exists() {
            continue;
        }
        let v: Vec<u64> = rest.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        sum.0 += v.first().unwrap_or(&0);
        sum.1 += v.get(8).unwrap_or(&0);
    }
    sum
}
fn process_cpu(was: Option<(u64, u64)>, started: u64, used: u64, total: u64) -> f32 {
    match was {
        Some((s, u)) if s == started => used.saturating_sub(u) as f32 / total as f32,
        _ => 0.0,
    }
}

impl Sampler {
    pub fn sample(&mut self, disks: bool, disk_activity: bool) -> Stats {
        let (idle, total) = cpu_times(&read("/proc/stat"));
        let (di, dt) = (idle.saturating_sub(self.cpu.0), total.saturating_sub(self.cpu.1));
        let first = self.cpu.1 == 0;
        self.cpu = (idle, total);
        let (all, free) = memory(&read("/proc/meminfo"));
        let (rx, tx) = traffic();
        let now = Instant::now();
        let (mut down, mut up) = (0.0, 0.0);
        if let Some((r0, t0, at)) = self.net {
            let s = (now - at).as_secs_f64().max(0.001);
            (down, up) = (rx.saturating_sub(r0) as f64 / s, tx.saturating_sub(t0) as f64 / s);
        }
        self.net = Some((rx, tx, now));
        let mut list = if disks { self::disks() } else { vec![] };
        if disk_activity && !list.is_empty() {
            self.activity(&mut list);
        } else {
            self.drives.clear();
        }
        Stats { cpu: if first || dt == 0 { 0.0 } else { (1.0 - di as f32 / dt as f32).max(0.0) }, mem_used: all.saturating_sub(free), mem_total: all, disks: list, down, up }
    }
    fn activity(&mut self, disks: &mut [Disk]) {
        let text = read("/proc/diskstats");
        let now = Instant::now();
        let mut seen = HashMap::new();
        for d in disks {
            let Some(ms) = drive_time(&text, &device(d.letter)) else { continue };
            if let Some((was, at)) = self.drives.get(&device(d.letter)) {
                d.busy = (ms.saturating_sub(*was) as f32 / (now - *at).as_millis().max(1) as f32).min(1.0);
            }
            seen.insert(device(d.letter), (ms, now));
        }
        self.drives = seen;
    }
    /// Drop cached per-process timings so reopening the widget starts fresh.
    pub fn clear_top(&mut self) {
        self.per_process.clear();
        self.process_total = 0;
        self.top_at = None;
    }
    /// The hungriest programs, processes of one program added together.
    pub fn top(&mut self, n: usize, by_memory: bool) -> Vec<Process> {
        let now = Instant::now();
        if self.top_at.is_some_and(|t| now.saturating_duration_since(t) > Duration::from_secs(5)) {
            self.clear_top();
        }
        let (_, total) = cpu_times(&read("/proc/stat"));
        let dt = total.saturating_sub(self.process_total).max(1);
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
        let mut by_exe: HashMap<String, (f32, u64)> = HashMap::new();
        let mut seen = HashMap::with_capacity(self.per_process.len());
        for pid in std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|f| f.file_name().to_str()?.parse::<u32>().ok()) {
            let stat = read(&format!("/proc/{pid}/stat"));
            // Those of the system and of other users do not say which file they are, but what they are called.
            let Some(exe) = crate::util::process_path(pid).or_else(|| called(&stat)) else { continue };
            let Some((started, used)) = times(&stat) else { continue };
            let mem = read(&format!("/proc/{pid}/statm")).split_whitespace().take(3).filter_map(|v| v.parse::<u64>().ok()).collect::<Vec<_>>();
            // Without what is shared with others.
            let mem = mem.get(1).unwrap_or(&0).saturating_sub(*mem.get(2).unwrap_or(&0)) * page;
            let e = by_exe.entry(exe).or_default();
            // What was not there at the last look has done all of its work since then.
            let was = self.per_process.get(&pid).copied().filter(|w| w.0 == started).or_else(|| (!self.per_process.is_empty()).then_some((started, 0)));
            e.0 += process_cpu(was, started, used, dt);
            e.1 += mem;
            seen.insert(pid, (started, used));
        }
        self.per_process = seen;
        self.process_total = total;
        self.top_at = Some(now);
        together(&mut by_exe);
        let mut v: Vec<Process> = by_exe.into_iter().map(|(exe, (cpu, memory))| Process { exe, cpu, memory }).collect();
        v.sort_by(|a, b| if by_memory { b.memory.cmp(&a.memory) } else { b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)) });
        v.truncate(n);
        v
    }
}
/// The name of a process. Those of the kernel have a number behind it: `kworker/3:1`.
fn called(stat: &str) -> Option<String> {
    let name = stat.get(stat.find('(')? + 1..stat.rfind(')')?)?;
    name.split('/').next().filter(|n| !n.is_empty()).map(String::from)
}
/// A program that runs for the user and for the system as well is one line, not two of the same name.
fn together(all: &mut HashMap<String, (f32, u64)>) {
    let names: Vec<String> = all.keys().filter(|k| !k.contains('/')).cloned().collect();
    for n in names {
        let Some(path) = all.keys().find(|k| k.rsplit_once('/').is_some_and(|p| p.1 == n)).cloned() else { continue };
        if let (Some(a), Some(b)) = (all.remove(&n), all.get_mut(&path)) {
            b.0 += a.0;
            b.1 += a.1;
        }
    }
}
/// When a process was started, and the time it has used. Its name may contain anything, even brackets.
fn times(stat: &str) -> Option<(u64, u64)> {
    let v: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    let n = |i: usize| v.get(i)?.parse::<u64>().ok();
    Some((n(19)?, n(11)? + n(12)?))
}
fn drive_time(stats: &str, device: &str) -> Option<u64> {
    stats.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|v| v.get(2) == Some(&device))?.get(12)?.parse().ok()
}

/// Device and place of every disk, by its number.
static PLACES: Mutex<Vec<(String, String)>> = Mutex::new(vec![]);
fn index(letter: char) -> usize {
    (letter as usize).saturating_sub('1' as usize)
}
fn device(letter: char) -> String {
    PLACES.lock().unwrap().get(index(letter)).map(|p| p.0.clone()).unwrap_or_default()
}
/// Where a disk is mounted.
pub fn place(letter: char) -> String {
    PLACES.lock().unwrap().get(index(letter)).map(|p| p.1.clone()).unwrap_or_else(|| "/".into())
}
/// Real disks out of the list of what is mounted: device and place. One that is mounted in several places
/// counts once.
fn mounted(mounts: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for l in mounts.lines() {
        let v: Vec<&str> = l.split(' ').collect();
        let [dev, at, kind, ..] = v[..] else { continue };
        let at = at.replace("\\040", " ").replace("\\134", "\\");
        let small = at.starts_with("/boot") || at.starts_with("/efi") || at.starts_with("/var/lib/") || at.starts_with("/sysroot") || ["squashfs", "erofs", "iso9660"].contains(&kind);
        // Silverblue mounts its root in a way of its own, but `/var` is on the disk.
        if !dev.starts_with("/dev/") || dev.starts_with("/dev/loop") || small {
            continue;
        }
        match out.iter_mut().find(|o| o.0 == dev) {
            // The shortest path is the disk itself, `/home` only a part of it.
            Some(o) if at.len() < o.1.len() => o.1 = at,
            Some(_) => {}
            None => out.push((dev.into(), at)),
        }
    }
    out.sort_by_key(|o| (o.1 != "/", o.1.clone()));
    out.truncate(9);
    out
}
pub fn disks() -> Vec<Disk> {
    let all = mounted(&read("/proc/self/mounts"));
    *PLACES.lock().unwrap() = all
        .iter()
        .map(|(d, at)| {
            // `/dev/mapper/…` is a link to the name the kernel uses.
            let real = std::fs::canonicalize(d).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| d.clone());
            (real.trim_start_matches("/dev/").to_string(), at.clone())
        })
        .collect();
    all.iter()
        .enumerate()
        .filter_map(|(i, (_, at))| unsafe {
            let path = std::ffi::CString::new(at.as_str()).ok()?;
            let mut s: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(path.as_ptr(), &mut s) != 0 || s.f_blocks == 0 {
                return None;
            }
            let label = at.rsplit('/').next().unwrap_or("").to_string();
            Some(Disk { letter: char::from(b'1' + i as u8), label, free: s.f_bavail as u64 * s.f_frsize as u64, total: s.f_blocks as u64 * s.f_frsize as u64, busy: 0.0 })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_files_of_the_kernel_are_read() {
        assert_eq!(cpu_times("cpu  10 0 5 80 5 0 0 0 0 0\ncpu0 1 1"), (85, 100));
        assert_eq!(memory("MemTotal:  100 kB\nMemFree: 1 kB\nMemAvailable:   40 kB\n"), (102400, 40960));
        assert_eq!(times("12 (a (b) c) S 1 2 3 4 5 6 7 8 9 10 30 12 0 0 20 0 1 0 777 0 0"), Some((777, 42)));
        assert_eq!(drive_time("   8  0 sda 1 2 3 4 5 6 7 8 9 1234 11", "sda"), Some(1234));
    }
    #[test]
    fn only_real_disks_count_and_only_once() {
        let m = "/dev/sda3 /home btrfs rw 0 0\n/dev/sda3 / btrfs rw 0 0\nproc /proc proc rw 0 0\n/dev/sda1 /boot/efi vfat rw 0 0\n/dev/sdb1 /run/media/me/My\\040Disk ext4 rw 0 0\n/dev/loop1 /snap/x squashfs ro 0 0\n";
        assert_eq!(mounted(m), [("/dev/sda3".to_string(), "/".to_string()), ("/dev/sdb1".into(), "/run/media/me/My Disk".into())]);
    }
    #[test]
    fn programs_of_the_system_have_a_name_and_one_line() {
        assert_eq!(called("12 (a (b) c) S 1"), Some("a (b) c".into()));
        assert_eq!(called("7 (kworker/3:1) I 2"), Some("kworker".into()));
        let mut all = HashMap::from([("/usr/bin/bash".to_string(), (0.1, 5)), ("bash".into(), (0.2, 7)), ("rustc".into(), (0.5, 9))]);
        together(&mut all);
        assert_eq!(all.len(), 2);
        assert_eq!((all["/usr/bin/bash"].1, all["rustc"].1), (12, 9));
    }
    #[test]
    fn a_reused_number_is_another_process() {
        assert_eq!(process_cpu(None, 10, 50, 100), 0.0);
        assert_eq!(process_cpu(Some((10, 20)), 10, 45, 100), 0.25);
        assert_eq!(process_cpu(Some((10, 20)), 99, 45, 100), 0.0);
    }
}
