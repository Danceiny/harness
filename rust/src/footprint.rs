//! What processes use, asked of the system itself: with it `harness gc` says how much memory and how many
//! cores it gave back, and the notice about a shortage names the task that holds the most.
//!
//! **Memory** is what exists only because the processes run: the pages they have written, in RAM, compressed
//! or swapped out, each at its full size, and a page that several of them share once. Program files and other
//! pages the system can read again from the disk are its cache, not theirs. Resident size (RSS) is not used:
//! added up it counts a shared page in every process, it includes those files, and it loses what was swapped.
//!
//! - Linux has it in `/proc/<pid>/smaps_rollup`: `Pss_Anon`, `Pss_Shmem` and `SwapPss`, where a page that three
//!   processes share is a third in each.
//! - macOS has the physical footprint, the number `top` and Activity Monitor show. It counts a shared page in
//!   every process that touched it, so what a family shares is taken out again ([`once`]). On an Intel Mac
//!   with macOS 15 it leaves out copy-on-write memory that only one process maps any more, such as a large
//!   variable of a shell; that is put back ([`whole`]).
//!
//! **Cores** are processor time between two looks over the time between them: 7.2 are 7.2 processors kept busy.
//! What children used that came and went in between counts for their parent.
//!
//! What the system does not tell is left out and marked, never guessed. No program is started for any of this:
//! on a busy machine one `ps` takes longer than the whole reading.
use std::collections::{HashMap, HashSet};
use std::ops::AddAssign;
use std::time::{Duration, Instant};

use crate::lineage;
use crate::util;

#[cfg(not(target_os = "macos"))]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;

/// The least time between the two looks.
const WINDOW: Duration = Duration::from_millis(500);

// --- adding up ------------------------------------------------------------------------------------

/// What was given back, or is held, as far as it was measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally {
    /// Bytes.
    pub disk: u64,
    /// Bytes.
    pub memory: u64,
    pub cores: f64,
    /// There was more, and nobody could measure it.
    pub unmeasured: bool,
}

impl AddAssign for Tally {
    fn add_assign(&mut self, other: Self) {
        self.disk += other.disk;
        self.memory += other.memory;
        self.cores += other.cores;
        self.unmeasured |= other.unmeasured;
    }
}

impl Tally {
    /// Bytes on a disk; None for something whose size nobody can tell.
    pub fn on_disk(bytes: Option<u64>) -> Self {
        Self {
            disk: bytes.unwrap_or(0),
            unmeasured: bytes.is_none(),
            ..Self::default()
        }
    }

    /// `Reclaimed 1.1 GB of disk, 2.8 GB of memory and 7.2 cores.` — it names what was measured and is more
    /// than nothing, and says so when that is not all.
    pub fn sentence(&self, verb: &str) -> String {
        let mut parts = Vec::new();
        for (bytes, what) in [(self.disk, "disk"), (self.memory, "memory")] {
            if bytes > 0 {
                parts.push(format!("{} of {what}", util::human_size(bytes)));
            }
        }
        if self.cores >= 0.05 {
            parts.push(format!("{:.1} cores", self.cores));
        }
        let what = match parts.pop() {
            None if self.unmeasured => {
                return format!(
                    "{verb} what is listed above; how much that is could not be measured."
                );
            }
            None => "nothing".to_string(),
            Some(last) if parts.is_empty() => last,
            Some(last) => format!("{} and {last}", parts.join(", ")),
        };
        let least = if self.unmeasured { "at least " } else { "" };
        format!("{verb} {least}{what}.")
    }
}

// --- looking --------------------------------------------------------------------------------------

/// One process at one moment.
#[derive(Clone, Copy, Debug)]
struct Seen {
    parent: u32,
    /// When it started, as the system counts: the same number with another start is another process.
    start: u64,
    /// Processor time so far in nanoseconds: its own, and that of the children it has collected.
    time: Option<(u64, u64)>,
    /// It has ended and its parent has not collected it yet: it holds nothing any more.
    over: bool,
    at: Instant,
}

/// Every process there is, read one after the other in a few milliseconds.
struct Look {
    began: Instant,
    all: HashMap<u32, Seen>,
}

impl Look {
    fn now() -> Self {
        let began = Instant::now();
        let pids = system::pids().into_iter();
        let all = pids
            .filter_map(|pid| Some((pid, system::seen(pid)?)))
            .collect();
        Self { began, all }
    }

    /// This process is in it, and not a later one with its number.
    fn has(&self, pid: u32, one: &Seen) -> bool {
        self.all
            .get(&pid)
            .is_some_and(|other| other.start == one.start)
    }

    /// The process that was seen still runs.
    fn runs(&self, pid: u32) -> bool {
        system::seen(pid).is_some_and(|now| !now.over && self.has(pid, &now))
    }
}

/// The cores each process kept busy between two looks; one whose time the system does not tell is not in it.
fn cores(earlier: &Look, later: &Look) -> HashMap<u32, f64> {
    // Who ends hands all the time it ever used to the parent that collects it. What it had used before the
    // first look is no part of these cores: it is charged to the nearest one above that is still there.
    let mut old: HashMap<u32, Option<u64>> = HashMap::new();
    for (pid, one) in &earlier.all {
        if later.has(*pid, one) {
            continue;
        }
        let mut above = one.parent;
        for _ in 0..lineage::MAX_DEPTH {
            let Some(parent) = earlier.all.get(&above) else {
                break;
            };
            if later.has(above, parent) {
                let sum = old.entry(above).or_insert(Some(0));
                *sum = sum.zip(one.time).map(|(sum, time)| sum + time.0 + time.1);
                break;
            }
            above = parent.parent;
        }
    }
    let mut out = HashMap::new();
    for (pid, one) in &later.all {
        let was = earlier.all.get(pid).filter(|was| was.start == one.start);
        let before = was.map_or(Some((0, 0)), |was| was.time);
        let (Some((own, collected)), Some(before)) = (one.time, before) else {
            continue;
        };
        let mut used = own.saturating_sub(before.0);
        // One that ended without saying what it had used spoils this part: it is left out.
        if let Some(old) = old.get(pid).copied().unwrap_or(Some(0)) {
            used += collected.saturating_sub(before.1 + old);
        }
        let since = was.map_or(earlier.began, |was| was.at);
        let window = one.at.duration_since(since).as_nanos().max(1);
        out.insert(*pid, used as f64 / window as f64);
    }
    // What has ended and waits to be collected: its parent has it as well, only a little later.
    for (pid, one) in later.all.iter().filter(|(_, one)| one.over) {
        if let (Some(used), Some(parent)) = (out.remove(pid), out.get_mut(&one.parent)) {
            *parent += used;
        }
    }
    out
}

/// The first of the two looks.
pub struct Meter(Look);

impl Meter {
    pub fn begin() -> Self {
        Self(Look::now())
    }

    /// The second look: what these processes and everything below them use. Waits for what is missing of
    /// the time between the two.
    pub fn read(self, roots: &[u32]) -> Reading {
        self.read_after(roots, std::thread::sleep)
    }

    /// `nap` is that wait. It is not called when there is nothing to measure.
    fn read_after(self, roots: &[u32], nap: impl FnOnce(Duration)) -> Reading {
        // Process 1 and what runs this command have half of the machine below them, and are never stopped.
        let mut spared = HashSet::from([0, 1]);
        let mut above = std::process::id();
        while spared.insert(above) {
            above = self.0.all.get(&above).map_or(0, |one| one.parent);
        }
        let roots: Vec<u32> = roots
            .iter()
            .copied()
            .filter(|root| !spared.contains(root))
            .collect();
        if !roots.is_empty() {
            nap(WINDOW.saturating_sub(self.0.began.elapsed()));
        }
        let look = Look::now();
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (pid, one) in &look.all {
            children.entry(one.parent).or_default().push(*pid);
        }
        let mut families: HashMap<u32, Vec<u32>> = HashMap::new();
        for root in roots {
            let mut family = crate::reclaim::family(&children, root);
            family.retain(|pid| look.all.get(pid).is_some_and(|one| !one.over));
            families.insert(root, family);
        }
        let mut memory = HashMap::new();
        for (root, family) in &families {
            let inside = |(other, all): (&u32, &Vec<u32>)| other != root && all.contains(root);
            if !families.iter().any(inside) {
                memory.extend(system::memory(family));
            }
        }
        for family in families.values_mut() {
            // One that ended since the look has nothing left to measure.
            family.retain(|pid| memory.contains_key(pid) || look.runs(*pid));
        }
        Reading {
            cores: cores(&self.0, &look),
            memory,
            families,
            look,
        }
    }
}

/// What processes use, one by one.
pub struct Reading {
    look: Look,
    /// Those asked about, each with everything below it.
    families: HashMap<u32, Vec<u32>>,
    cores: HashMap<u32, f64>,
    memory: HashMap<u32, u64>,
}

impl Reading {
    /// The process and everything below it that ran when it was read; nothing for one that was not.
    pub fn family(&self, root: u32) -> Vec<u32> {
        self.families.get(&root).cloned().unwrap_or_default()
    }

    pub fn sum(&self, pids: impl IntoIterator<Item = u32>) -> Tally {
        let mut out = Tally::default();
        for pid in pids {
            let (memory, cores) = (self.memory.get(&pid), self.cores.get(&pid));
            out += Tally {
                disk: 0,
                memory: memory.copied().unwrap_or(0),
                cores: cores.copied().unwrap_or(0.0),
                unmeasured: memory.is_none() || cores.is_none(),
            };
        }
        out
    }

    /// Does what stops a process, and says what that gave back: the use of those from `root` down that ran
    /// before and do not run after.
    pub fn stopped<T>(&self, root: u32, stop: impl FnOnce() -> T) -> (T, Tally) {
        let mut family = self.family(root);
        family.retain(|pid| self.look.runs(*pid));
        let out = stop();
        if self.look.runs(root) && crate::leases::denied(root) {
            family.clear(); // nothing was stopped: what ended below it meanwhile did so by itself
        }
        family.retain(|pid| !self.look.runs(*pid));
        (out, self.sum(family))
    }
}

/// The process that started this one, or has taken it over since.
pub fn parent(pid: u32) -> Option<u32> {
    system::seen(pid).map(|one| one.parent)
}

/// How much of the memory of this machine is in use, in percent.
pub fn machine() -> Option<f64> {
    system::machine()
}

// --- macOS ----------------------------------------------------------------------------------------

/// What one process has written, by who else may have the same pages.
#[cfg(any(test, target_os = "macos"))]
#[derive(Default)]
struct Pages {
    /// Bytes, as the system counts them: what it shares in full, as far as it has touched it.
    footprint: u64,
    /// Bytes that only it has.
    own: u64,
    /// Bytes that others may have as well, by the object they belong to, touched or not.
    common: HashMap<u32, u64>,
}

/// The footprint with what it left out: `alone` is the written copy-on-write memory that no other process
/// maps. Where the footprint is smaller than that, it cannot hold it.
#[cfg(any(test, target_os = "macos"))]
fn whole(footprint: u64, alone: u64) -> u64 {
    if footprint < alone {
        footprint + alone
    } else {
        footprint
    }
}

/// What each process of a family holds when a page that several of them share counts once: each has its part
/// of it.
///
/// What the family shares of an object is at least the most that one of them has of it. The rest of what they
/// count of it is taken for the same pages over again, so the sum is too low rather than too high.
#[cfg(any(test, target_os = "macos"))]
fn once(family: &[Pages]) -> Vec<u64> {
    let mut objects: HashMap<u32, (usize, u64)> = HashMap::new();
    for (object, bytes) in family.iter().flat_map(|one| &one.common) {
        let entry = objects.entry(*object).or_default();
        *entry = (entry.0 + 1, entry.1.max(*bytes));
    }
    // How much of each footprint is shared: a page is in the memory map before it is touched, but not in
    // the footprint, so it is no more than the footprint has room for.
    let shared: Vec<u64> = family
        .iter()
        .map(|one| {
            let (mut own, mut common) = (one.own, 0);
            for (object, bytes) in &one.common {
                *(if objects[object].0 > 1 {
                    &mut common
                } else {
                    &mut own
                }) += bytes;
            }
            one.footprint.saturating_sub(own).min(common)
        })
        .collect();
    let there: u64 = objects
        .values()
        .filter(|one| one.0 > 1)
        .map(|one| one.1)
        .sum();
    let counted: u64 = shared.iter().sum();
    let part = (there as f64 / counted.max(1) as f64).min(1.0);
    let held = family.iter().zip(shared);
    held.map(|(one, shared)| one.footprint - shared + (shared as f64 * part) as u64)
        .collect()
}

#[cfg(target_os = "macos")]
mod macos {
    use std::collections::HashMap;
    use std::mem::{size_of, zeroed};
    use std::time::Instant;

    use libc::c_int;

    use super::{once, Pages, Seen};

    /// `struct proc_regioninfo` and its flavor from `sys/proc_info.h`; the `libc` crate has neither yet.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Region {
        protection: [u32; 4],
        offset: u64,
        behavior: [u32; 3],
        pages_resident: u32,
        pages_shared_now_private: u32,
        pages_swapped_out: u32,
        pages_dirtied: u32,
        counts: [u32; 5],
        object: u32,
        depth: u32,
        address: u64,
        size: u64,
    }
    const PROC_PIDREGIONINFO: c_int = 7;
    const SM_COW: u32 = 1;

    /// One question about one process. `T` is the plain C structure that `flavor` fills in.
    fn ask<T: Copy>(pid: u32, flavor: c_int, argument: u64) -> Option<T> {
        // SAFETY: the structure is plain numbers, for which all zeroes are a value, and the call is told its size.
        unsafe {
            let mut out: T = zeroed();
            let size = size_of::<T>() as c_int;
            let got = libc::proc_pidinfo(
                pid as c_int,
                flavor,
                argument,
                (&mut out as *mut T).cast(),
                size,
            );
            (got == size).then_some(out)
        }
    }

    /// Told only for processes of the same user.
    fn usage(pid: u32) -> Option<libc::rusage_info_v2> {
        // SAFETY: as above; this call knows the size from the version asked for.
        unsafe {
            let mut out: libc::rusage_info_v2 = zeroed();
            let into = (&mut out as *mut libc::rusage_info_v2).cast();
            let failed = libc::proc_pid_rusage(pid as c_int, libc::RUSAGE_INFO_V2, into) != 0;
            (!failed).then_some(out)
        }
    }

    /// The clock of the processor, which counts in ticks of its own, as nanoseconds.
    #[allow(deprecated)] // `libc` points at another crate for it
    fn nanoseconds(ticks: u64) -> u64 {
        let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: fills in the two numbers it is given.
        unsafe { libc::mach_timebase_info(&mut base) };
        (u128::from(ticks) * u128::from(base.numer) / u128::from(base.denom.max(1))) as u64
    }

    fn page() -> u64 {
        // SAFETY: reads a constant of the system.
        unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64
    }

    pub fn pids() -> Vec<u32> {
        // SAFETY: without room it says how many there are; then it is given room for some more, and its size.
        let found = unsafe {
            let room = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize + 100;
            let mut found = vec![0 as c_int; room];
            let size = (room * size_of::<c_int>()) as c_int;
            let count = libc::proc_listallpids(found.as_mut_ptr().cast(), size);
            found.truncate(count.max(0) as usize);
            found
        };
        found
            .into_iter()
            .filter_map(|pid| pid.try_into().ok())
            .collect()
    }

    pub fn seen(pid: u32) -> Option<Seen> {
        // 1: also one that has ended and is not collected yet.
        let one: libc::proc_bsdshortinfo = ask(pid, libc::PROC_PIDT_SHORTBSDINFO, 1)?;
        let used = usage(pid);
        let time = |used: libc::rusage_info_v2| {
            (
                nanoseconds(used.ri_user_time + used.ri_system_time),
                nanoseconds(used.ri_child_user_time + used.ri_child_system_time),
            )
        };
        Some(Seen {
            parent: one.pbsi_ppid,
            start: used.map_or(0, |used| used.ri_proc_start_abstime),
            time: used.map(time),
            over: one.pbsi_status == libc::SZOMB,
            at: Instant::now(),
        })
    }

    /// The bytes each process of one family holds; one the system does not tell about is not in it.
    pub fn memory(family: &[u32]) -> HashMap<u32, u64> {
        let told = |pid: &u32| Some((*pid, usage(*pid)?.ri_phys_footprint));
        let held: Vec<(u32, u64)> = family.iter().filter_map(told).collect();
        // A process alone shares with no one of its family; only on Intel may its footprint lack something.
        if held.len() < 2 && !cfg!(target_arch = "x86_64") {
            return held.into_iter().collect();
        }
        let pages: Vec<Pages> = held.iter().map(|one| pages(one.0, one.1)).collect();
        held.iter().map(|one| one.0).zip(once(&pages)).collect()
    }

    fn pages(pid: u32, footprint: u64) -> Pages {
        let mut out = Pages {
            footprint,
            ..Pages::default()
        };
        let (size, mut at, mut alone) = (page(), 0, 0);
        while let Some(region) = ask::<Region>(pid, PROC_PIDREGIONINFO, at) {
            let written = region.pages_dirtied as u64 + region.pages_swapped_out as u64;
            let [references, _, mode, ..] = region.counts;
            if mode == SM_COW && references <= 1 && region.protection[3] == 0 {
                alone += written * size;
            }
            // Pages it had in common and has written since are its own.
            let own = written.min(region.pages_shared_now_private as u64);
            out.own += own * size;
            if written > own {
                *out.common.entry(region.object).or_default() += (written - own) * size;
            }
            match region.address.checked_add(region.size) {
                Some(next) if next > at => at = next,
                _ => break,
            }
        }
        out.footprint = super::whole(footprint, alone);
        out
    }

    /// What Activity Monitor calls memory used: what programs wrote, what is wired and what the compressor
    /// takes. Cached files are not in it.
    pub fn machine() -> Option<f64> {
        // SAFETY: both calls are given a structure or a number to fill in, and its size.
        let (now, total) = unsafe {
            let mut now: libc::vm_statistics64 = zeroed();
            let mut count = libc::HOST_VM_INFO64_COUNT;
            #[allow(deprecated)] // `libc` points at another crate for it
            let host = libc::mach_host_self();
            let into = (&mut now as *mut libc::vm_statistics64).cast();
            if libc::host_statistics64(host, libc::HOST_VM_INFO64, into, &mut count) != 0 {
                return None;
            }
            let (mut total, mut size) = (0u64, size_of::<u64>());
            let into = (&mut total as *mut u64).cast();
            let nothing = std::ptr::null_mut();
            if libc::sysctlbyname(c"hw.memsize".as_ptr(), into, &mut size, nothing, 0) != 0 {
                return None;
            }
            (now, total)
        };
        let written = u64::from(now.internal_page_count).saturating_sub(now.purgeable_count.into());
        let used = written + u64::from(now.wire_count) + u64::from(now.compressor_page_count);
        (total > 0).then(|| 100.0 * (used * page()) as f64 / total as f64)
    }
}

// --- Linux ----------------------------------------------------------------------------------------

/// What Linux writes down in `/proc`. Where there is none, nothing is told.
#[cfg(any(test, not(target_os = "macos")))]
mod linux {
    use std::collections::HashMap;
    use std::path::Path;
    use std::time::Instant;

    use super::Seen;
    use crate::lineage::proc_root;

    fn read(path: &Path) -> Option<String> {
        Some(String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned())
    }

    /// The number behind `name` at the start of a line.
    fn number(text: &str, name: &str) -> Option<u64> {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        line.split_whitespace().next()?.parse().ok()
    }

    pub fn pids() -> Vec<u32> {
        let entries = std::fs::read_dir(proc_root())
            .into_iter()
            .flatten()
            .flatten();
        entries
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect()
    }

    pub fn seen(pid: u32) -> Option<Seen> {
        let text = read(&proc_root().join(pid.to_string()).join("stat"))?;
        // The name may hold spaces and brackets; what follows it are fields 3 (state), 4 (parent), ...
        let fields: Vec<&str> = text[text.rfind(')')? + 1..].split_whitespace().collect();
        let field = |at: usize| fields.get(at - 3)?.parse::<u64>().ok();
        // SAFETY: reads a constant of the system.
        let rate = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
        let time =
            |one: usize, other: usize| Some((field(one)? + field(other)?) * (1_000_000_000 / rate));
        Some(Seen {
            parent: field(4)? as u32,
            start: field(22)?,
            time: time(14, 15).zip(time(16, 17)),
            over: matches!(fields[0], "Z" | "X"),
            at: Instant::now(),
        })
    }

    /// The bytes each process of one family holds; one the system does not tell about is not in it.
    pub fn memory(family: &[u32]) -> HashMap<u32, u64> {
        let told = |pid: &u32| {
            let text = read(&proc_root().join(pid.to_string()).join("smaps_rollup"))?;
            let kib = |name: &str| number(&text, name);
            let held = kib("Pss_Anon:")? + kib("Pss_Shmem:")? + kib("SwapPss:")?;
            Some((*pid, held * 1024))
        };
        family.iter().filter_map(told).collect()
    }

    #[cfg(not(target_os = "macos"))]
    pub fn machine() -> Option<f64> {
        used(&proc_root(), Path::new("/sys/fs/cgroup"))
    }

    /// Everything but what the kernel says is available. In a container with a limit of its own that limit
    /// can be nearer: then it is what counts, without the cached files.
    pub(super) fn used(proc: &Path, groups: &Path) -> Option<f64> {
        let percent = |used: u64, of: u64| (of > 0).then(|| 100.0 * used as f64 / of as f64);
        let machine = read(&proc.join("meminfo"))?;
        let total = number(&machine, "MemTotal:")?;
        let mut most = percent(
            total.saturating_sub(number(&machine, "MemAvailable:")?),
            total,
        )?;
        let mine = read(&proc.join("self/cgroup")).unwrap_or_default();
        let mine = mine.lines().find_map(|line| line.strip_prefix("0::/"));
        let own = groups.join(mine.unwrap_or_default());
        for group in own
            .ancestors()
            .take_while(|group| group.starts_with(groups))
        {
            let told = |name: &str| read(&group.join(name));
            let limit = told("memory.max").and_then(|text| text.trim().parse().ok());
            let now = told("memory.current").and_then(|text| text.trim().parse::<u64>().ok());
            let (Some(limit), Some(now)) = (limit, now) else {
                continue; // `max`, or the machine's own group, which has no limit
            };
            let files = told("memory.stat").unwrap_or_default();
            let cached =
                ["inactive_file ", "active_file "].map(|name| number(&files, name).unwrap_or(0));
            let used = percent(now.saturating_sub(cached[0] + cached[1]), limit);
            most = most.max(used.unwrap_or(0.0));
        }
        Some(most)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::process::{Child, Command, Stdio};

    use super::*;
    use crate::testutil::{Env, Home};

    const MB: u64 = 1024 * 1024;

    #[test]
    fn the_sentence_names_what_was_measured_and_nothing_else() {
        let (disk, memory) = (1_181_116_006, 3_006_477_107);
        for (disk, memory, cores, unmeasured, said) in [
            (
                disk,
                memory,
                7.21,
                false,
                "Reclaimed 1.1 GB of disk, 2.8 GB of memory and 7.2 cores.",
            ),
            (disk, 0, 0.0, false, "Reclaimed 1.1 GB of disk."),
            (0, memory, 0.04, false, "Reclaimed 2.8 GB of memory."),
            (
                0,
                memory,
                0.3,
                false,
                "Reclaimed 2.8 GB of memory and 0.3 cores.",
            ),
            (
                disk,
                memory,
                0.0,
                true,
                "Reclaimed at least 1.1 GB of disk and 2.8 GB of memory.",
            ),
            (0, 0, 1.0, true, "Reclaimed at least 1.0 cores."),
            (0, 0, 0.0, false, "Reclaimed nothing."),
            (
                0,
                0,
                0.0,
                true,
                "Reclaimed what is listed above; how much that is could not be measured.",
            ),
        ] {
            let tally = Tally {
                disk,
                memory,
                cores,
                unmeasured,
            };
            assert_eq!(tally.sentence("Reclaimed"), said);
        }
        assert_eq!(
            Tally::default().sentence("Would reclaim"),
            "Would reclaim nothing."
        );
    }

    /// pid, parent, start, and the seconds of processor time it has used itself and through its children.
    type Row = (u32, u32, u64, Option<(f64, f64)>);

    fn look(at: Instant, rows: &[Row]) -> Look {
        let nanoseconds = |seconds: f64| (seconds * 1e9) as u64;
        let all = rows.iter().map(|(pid, parent, start, time)| {
            let time = time.map(|time| (nanoseconds(time.0), nanoseconds(time.1)));
            let one = Seen {
                parent: *parent,
                start: *start,
                time,
                over: false,
                at,
            };
            (*pid, one)
        });
        Look {
            began: at,
            all: all.collect(),
        }
    }

    /// What two looks two seconds apart say of a process, in hundredths of a core.
    fn hundredths(first: &[Row], second: &[Row], over: &[u32], pid: u32) -> Option<i64> {
        let began = Instant::now();
        let mut later = look(began + Duration::from_secs(2), second);
        for pid in over {
            later.all.get_mut(pid).unwrap().over = true;
        }
        let cores = cores(&look(began, first), &later);
        cores.get(&pid).map(|cores| (cores * 100.0).round() as i64)
    }

    #[test]
    fn cores_are_the_time_used_between_the_two_looks() {
        let first = [
            (10, 1, 7, Some((100.0, 50.0))),
            (20, 1, 8, Some((9.0, 0.0))),
            (30, 1, 9, None),
        ];
        let second = [
            (10, 1, 7, Some((103.0, 50.0))),
            (20, 1, 99, Some((0.5, 0.0))), // the number of one that ended, given to another
            (30, 1, 9, None),              // somebody else's: the system does not tell
            (40, 10, 98, Some((1.0, 0.0))), // began in between
        ];
        let of = |pid| hundredths(&first, &second, &[], pid);
        assert_eq!(
            (of(10), of(20), of(30), of(40)),
            (Some(150), Some(25), None, Some(50))
        );
    }

    #[test]
    fn what_a_child_used_before_the_first_look_is_not_counted_when_its_parent_collects_it() {
        // 11 ran for 30 s before the first look, 12 below it for 4 s; both end, and used 2 s more until then.
        let first = [
            (10, 1, 7, Some((100.0, 50.0))),
            (11, 10, 8, Some((30.0, 5.0))),
            (12, 11, 9, Some((4.0, 0.0))),
        ];
        let second = [(10, 1, 7, Some((101.0, 50.0 + 39.0 + 2.0)))];
        assert_eq!(hundredths(&first, &second, &[], 10), Some(150));
        // Ended, but not collected yet: the same.
        let second = [
            (10, 1, 7, Some((101.0, 50.0))),
            (11, 10, 8, Some((32.0, 9.0))),
        ];
        assert_eq!(hundredths(&first, &second, &[11], 10), Some(150));
        assert_eq!(hundredths(&first, &second, &[11], 11), None);
        // A child that came and went in between is all from this time.
        let second = [(20, 1, 6, Some((0.0, 1.0)))];
        assert_eq!(
            hundredths(&[(20, 1, 6, Some((0.0, 0.0)))], &second, &[], 20),
            Some(50)
        );
    }

    #[test]
    fn a_child_that_did_not_say_what_it_used_does_not_become_a_thousand_cores() {
        let first = [(10, 1, 7, Some((100.0, 0.0))), (11, 10, 8, None)];
        let second = [(10, 1, 7, Some((101.0, 3600.0)))];
        assert_eq!(hundredths(&first, &second, &[], 10), Some(50));
    }

    fn pages(footprint: u64, own: u64, common: &[(u32, u64)]) -> Pages {
        Pages {
            footprint,
            own,
            common: common.iter().copied().collect(),
        }
    }

    #[test]
    fn memory_a_footprint_left_out_is_put_back() {
        assert_eq!(whole(7, 20), 27);
        assert_eq!(whole(27, 20), 27);
        assert_eq!(whole(5, 0), 5);
    }

    #[test]
    fn a_page_that_a_family_shares_counts_once() {
        let sum = |family: &[Pages]| once(family).iter().sum::<u64>();
        // 6400 in common and 100 of its own in each of four, all touched.
        let four: Vec<Pages> = (0..4).map(|_| pages(6500, 100, &[(7, 6400)])).collect();
        assert_eq!(once(&four), [1700; 4]);
        // The same after a fork: the three have not touched it, and their footprints do not have it.
        let mut forked: Vec<Pages> = (0..3).map(|_| pages(100, 100, &[(7, 6400)])).collect();
        forked.push(pages(6500, 100, &[(7, 6400)]));
        assert_eq!(sum(&forked), 6800);
        // Each of the three has written 800 of it since: those are its own now.
        let mut written: Vec<Pages> = (0..3).map(|_| pages(6500, 900, &[(7, 5600)])).collect();
        written.push(pages(6500, 100, &[(7, 6400)]));
        assert!(
            (sum(&written) as i64 - (6400 + 3 * 900 + 100)).abs() < 4,
            "{}",
            sum(&written)
        );
        // What only one of them has is not shared, whoever else on the machine may have it.
        assert_eq!(
            once(&[pages(6500, 100, &[(7, 6400)]), pages(400, 0, &[(8, 400)])]),
            [6500, 400]
        );
        assert_eq!(once(&[]), [0; 0]);
    }

    /// Lays out what Linux says of a process, and of the machine, for as long as it lives.
    struct Laid(Home);

    impl Laid {
        fn out(prefix: &str) -> Self {
            let home = Home::new(prefix);
            lineage::set_proc_root(Some(&home.dir.path().join("proc")));
            Self(home)
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.0.dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    impl Drop for Laid {
        fn drop(&mut self) {
            lineage::set_proc_root(None);
        }
    }

    #[test]
    fn linux_tells_the_time_and_the_memory_of_a_process_in_proc() {
        let laid = Laid::out("footprint-proc-");
        let stat = |state: &str| {
            format!("42 (a) b (c) {state} 7 42 42 0 -1 4194304 1 2 3 4 150 50 300 100 20 0 1 0 12345 0 0\n")
        };
        laid.write("proc/42/stat", &stat("S"));
        let one = linux::seen(42).unwrap();
        // SAFETY: reads a constant of the system.
        let tick = 1_000_000_000 / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as u64;
        assert_eq!((one.parent, one.start, one.over), (7, 12345, false));
        assert_eq!(one.time, Some((200 * tick, 400 * tick)));
        laid.write("proc/42/stat", &stat("Z"));
        assert!(linux::seen(42).unwrap().over);
        assert_eq!(linux::pids(), [42]);
        assert!(linux::seen(43).is_none());

        let rollup = "55d0-7ffc ---p 00000000 00:00 0    [rollup]\nRss:  8840 kB\nPss:  3850 kB\n";
        let parts = "Pss_Dirty:  70 kB\nPss_Anon:  3000 kB\nPss_File:  800 kB\nPss_Shmem:  50 kB\n";
        let swap = "Shared_Clean:  690 kB\nSwap:  200 kB\nSwapPss:  100 kB\nLocked:  0 kB\n";
        laid.write("proc/42/smaps_rollup", &format!("{rollup}{parts}{swap}"));
        // An older kernel does not say what of it are files, and 44 is not ours to read.
        laid.write("proc/43/smaps_rollup", &format!("{rollup}{swap}"));
        let told = linux::memory(&[42, 43, 44]);
        assert_eq!(told, HashMap::from([(42, 3150 * 1024)]));
    }

    #[test]
    fn linux_tells_the_memory_in_use_and_the_nearer_limit_of_a_container() {
        let laid = Laid::out("footprint-machine-");
        let (proc, groups) = (
            laid.0.dir.path().join("proc"),
            laid.0.dir.path().join("groups"),
        );
        let used = || linux::used(&proc, &groups).map(|percent| percent.round());
        assert_eq!(used(), None);
        laid.write(
            "proc/meminfo",
            "MemTotal: 1000 kB\nMemFree: 50 kB\nMemAvailable: 400 kB\n",
        );
        assert_eq!(used(), Some(60.0));
        laid.write("proc/self/cgroup", "0::/work/agent\n");
        laid.write("groups/work/agent/memory.max", "max\n");
        laid.write("groups/work/agent/memory.current", "900\n");
        assert_eq!(used(), Some(60.0), "a group without a limit");
        laid.write("groups/work/memory.max", "1000\n");
        laid.write("groups/work/memory.current", "950\n");
        assert_eq!(
            used(),
            Some(95.0),
            "the limit of the group above holds for it too"
        );
        laid.write(
            "groups/work/memory.stat",
            "anon 1\ninactive_file 100\nactive_file 50\n",
        );
        assert_eq!(used(), Some(80.0), "cached files give way");
        laid.write(
            "groups/work/memory.stat",
            "inactive_file 900\nactive_file 50\n",
        );
        assert_eq!(used(), Some(60.0), "then the machine is nearer to its end");
    }

    // --- the system this runs on ------------------------------------------------------------------

    struct Running(Child);

    impl Running {
        /// It outlives the test on any machine.
        fn idle() -> Self {
            Self(Command::new("sleep").arg("3600").spawn().unwrap())
        }

        /// A loop that keeps one processor busy, and has begun.
        fn busy() -> Self {
            let mut child = Command::new("sh")
                .args(["-c", "echo; while :; do :; done"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let begun = child.stdout.as_mut().unwrap().read_exact(&mut [0]);
            let running = Self(child);
            begun.unwrap();
            running
        }

        fn pid(&self) -> u32 {
            self.0.id()
        }

        fn end(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            self.end();
        }
    }

    /// The limit ends what hangs.
    fn wait_until(done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < util::HANGS, "it never came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn only_what_ran_before_and_is_gone_after_was_given_back() {
        let _env = Env::none();
        let (stays, mut goes) = (Running::idle(), Running::idle());
        let reading = Meter::begin().read(&[stays.pid(), goes.pid()]);
        assert_eq!(reading.stopped(stays.pid(), || ()).1, Tally::default());
        // Ended is gone, whether its parent has collected it or not.
        let (_, given) = reading.stopped(goes.pid(), || {
            goes.0.kill().unwrap();
            wait_until(|| !reading.look.runs(goes.0.id()));
        });
        assert!(
            given.memory > 0 && given.memory < 64 * MB && !given.unmeasured,
            "{given:?}"
        );
        assert!(given.cores < 0.5, "it slept: {given:?}");
        assert_eq!(
            reading.stopped(goes.pid(), || goes.end()).1,
            Tally::default(),
            "once"
        );
        assert!(reading.look.runs(stays.pid()));
        // The number of a process that was never read says nothing about it.
        let other = Running::idle();
        assert!(!reading.look.runs(other.pid()));
    }

    /// Below process 1 is the whole machine, where something ends at any moment.
    #[test]
    fn what_ends_by_itself_below_process_1_was_not_given_back() {
        let _env = Env::none();
        let mut goes = Running::idle();
        let reading = Meter::begin().read(&[1, goes.pid()]);
        assert!(reading.family(1).is_empty() && !reading.family(goes.pid()).is_empty());
        assert_eq!(reading.stopped(1, || goes.end()).1, Tally::default());
    }

    #[test]
    fn what_ends_by_itself_below_a_process_of_somebody_else_was_not_given_back() {
        let _env = Env::none();
        let seen = Look::now().all.into_keys();
        let Some(denied) = seen.filter(|pid| crate::leases::denied(*pid)).min() else {
            return; // root may signal every process there is
        };
        let mut goes = Running::idle();
        let mut reading = Meter::begin().read(&[goes.pid()]);
        reading.families.insert(denied, vec![denied, goes.pid()]);
        assert!(reading.look.runs(denied));
        assert_eq!(reading.stopped(denied, || goes.end()).1, Tally::default());
    }

    #[test]
    fn what_was_not_measured_is_left_out_and_said() {
        let at = Instant::now();
        let rows = [(50, 1, 5, None), (51, 50, 6, None), (52, 50, 7, None)];
        let reading = Reading {
            look: look(at, &rows),
            families: HashMap::from([(50, vec![50, 51, 52])]),
            cores: HashMap::from([(50, 1.5), (51, 0.5)]),
            memory: HashMap::from([(50, 100), (52, 11)]),
        };
        assert_eq!(reading.family(50), [50, 51, 52]);
        assert!(reading.family(51).is_empty(), "nobody asked about it");
        let sum = |pids: &[u32]| reading.sum(pids.iter().copied());
        let tally = |memory, cores, unmeasured| Tally {
            disk: 0,
            memory,
            cores,
            unmeasured,
        };
        assert_eq!(sum(&[50]), tally(100, 1.5, false));
        assert_eq!(sum(&[50, 51, 52]), tally(111, 2.0, true));
        assert_eq!(sum(&[53]), tally(0, 0.0, true));
        assert_eq!(sum(&[]), Tally::default());
    }

    /// The unit of the system's clock, and that the cores are really those of the process: they are compared with
    /// what the system says it had used when it is over.
    #[test]
    fn a_busy_process_is_given_the_time_it_used() {
        let _env = Env::none();
        let busy = Running::busy();
        let reading = Meter::begin().read(&[busy.pid()]);
        // SAFETY: stops and ends the process this test started, and collects it with what it used.
        let (seen, used) = unsafe {
            libc::kill(busy.pid() as libc::pid_t, libc::SIGSTOP);
            let stopped = std::ptr::null_mut();
            libc::waitpid(busy.pid() as libc::pid_t, stopped, libc::WUNTRACED);
            let seen = system::seen(busy.pid()).unwrap().time.unwrap().0;
            libc::kill(busy.pid() as libc::pid_t, libc::SIGKILL);
            let mut usage: libc::rusage = std::mem::zeroed();
            libc::wait4(
                busy.pid() as libc::pid_t,
                std::ptr::null_mut(),
                0,
                &mut usage,
            );
            let parts = [usage.ru_utime, usage.ru_stime];
            (
                seen,
                parts
                    .iter()
                    .map(|part| part.tv_sec as f64 + part.tv_usec as f64 / 1e6)
                    .sum::<f64>(),
            )
        };
        let seen = seen as f64 / 1e9;
        assert!(
            (seen - used).abs() < 0.03 + used * 0.05,
            "{seen} s seen, {used} s used"
        );
        let cores = reading.sum([busy.pid()]).cores;
        assert!(
            cores > 0.0 && cores < 1.2,
            "one loop keeps one processor busy at most: {cores}"
        );
    }

    /// A process that has written 64 MB, and three forks of it that have read them.
    struct Sharing(u32);

    impl Sharing {
        fn start() -> Self {
            let bytes = 64 * MB as usize;
            // SAFETY: between fork and the end the children only map, touch, write to a pipe and wait.
            unsafe {
                let mut ready = [0; 2];
                assert_eq!(libc::pipe(ready.as_mut_ptr()), 0);
                let pid = libc::fork();
                assert!(pid >= 0);
                if pid == 0 {
                    let (rights, how) = (
                        libc::PROT_READ | libc::PROT_WRITE,
                        libc::MAP_PRIVATE | libc::MAP_ANON,
                    );
                    let at =
                        libc::mmap(std::ptr::null_mut(), bytes, rights, how, -1, 0).cast::<u8>();
                    for offset in (0..bytes).step_by(4096) {
                        at.add(offset).write_volatile((offset >> 12) as u8 | 1);
                    }
                    for _ in 0..3 {
                        if libc::fork() == 0 {
                            for offset in (0..bytes).step_by(4096) {
                                at.add(offset).read_volatile();
                            }
                            libc::write(ready[1], at.cast(), 1);
                            break;
                        }
                    }
                    libc::alarm(util::HANGS.as_secs() as u32); // whatever becomes of the test
                    loop {
                        libc::pause();
                    }
                }
                libc::close(ready[1]);
                let mut byte = 0u8;
                for _ in 0..3 {
                    assert_eq!(libc::read(ready[0], (&mut byte as *mut u8).cast(), 1), 1);
                }
                libc::close(ready[0]);
                Self(pid as u32)
            }
        }
    }

    #[test]
    fn a_family_that_shares_its_memory_is_not_counted_four_times() {
        let _env = Env::none();
        let sharing = Sharing::start();
        let reading = Meter::begin().read(&[sharing.0]);
        let family = reading.family(sharing.0);
        let (_, given) = reading.stopped(sharing.0, || {
            for pid in &family {
                // SAFETY: ends the processes this test started.
                unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL) };
            }
            wait_until(|| !family.iter().any(|pid| reading.look.runs(*pid)));
        });
        // SAFETY: collects the process this test started.
        unsafe { libc::waitpid(sharing.0 as libc::pid_t, std::ptr::null_mut(), 0) };
        assert_eq!(family.len(), 4);
        assert!(
            given.memory >= 63 * MB && given.memory < 128 * MB && !given.unmeasured,
            "{given:?}"
        );
    }

    #[test]
    fn the_machine_says_how_much_of_its_memory_is_in_use() {
        let _env = Env::none();
        let used = machine().unwrap();
        assert!(used > 1.0 && used <= 100.0, "{used}");
    }

    #[test]
    fn what_runs_this_command_is_not_measured_with_all_that_is_below_it() {
        let _env = Env::none();
        // SAFETY: asks for this process's parent.
        let parent = unsafe { libc::getppid() } as u32;
        let ours = [1, parent, std::process::id()];
        let nap = |_| panic!("there is nothing to wait for");
        assert!(Meter::begin().read_after(&ours, nap).memory.is_empty());
    }
}
