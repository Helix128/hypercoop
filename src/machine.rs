//! What the machine can take: available memory, free disk and the size of the build and
//! dependency folders in the main checkout. Every value is optional; an unknown one limits nothing.

use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::config::Config;

pub const GIB: u64 = 1 << 30;
const MEMORY_PER_WORKER: u64 = 4 * GIB;
const DISK_RESERVE: u64 = 10 * GIB;
const MEASURE_BUDGET: Duration = Duration::from_secs(2);
const BUILD_FOLDERS: [&str; 11] = [
    "target",
    "node_modules",
    ".venv",
    "venv",
    "build",
    "dist",
    "out",
    ".next",
    ".gradle",
    "obj",
    "Pods",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Machine {
    pub available_memory_bytes: Option<u64>,
    /// The lower of the Linux figure and, under WSL, the Windows drive's.
    pub free_disk_bytes: Option<u64>,
    /// Under WSL, the drive that holds the virtual disk could not be read.
    pub windows_drive_unknown: bool,
    pub build_folder_bytes: Option<u64>,
    /// Measuring ran out of time, so the build folders are at least this big.
    pub build_folder_at_least: bool,
}

/// The measurement with what it allows, as shown by `dispatch` and `ready`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct MachineReport {
    #[serde(flatten)]
    pub machine: Machine,
    pub impl_workers: usize,
    pub limited_by: String,
    pub summary: String,
}

impl Machine {
    fn memory_workers(&self) -> Option<usize> {
        self.available_memory_bytes
            .map(|bytes| (bytes / MEMORY_PER_WORKER) as usize)
    }

    fn disk_workers(&self) -> Option<usize> {
        let free = self.free_disk_bytes?;
        if free < DISK_RESERVE {
            return Some(0);
        }
        let size = self.build_folder_bytes.filter(|size| *size > 0)?;
        Some(((free - DISK_RESERVE) / size) as usize)
    }

    /// Implementation workers that memory and disk allow; `None` when neither sets a limit.
    pub fn workers(&self) -> Option<usize> {
        [self.memory_workers(), self.disk_workers()]
            .into_iter()
            .flatten()
            .min()
    }

    /// Whether one more task worktree fits next to the ones already open.
    pub fn has_room_for_one_more(&self) -> bool {
        let needed = DISK_RESERVE.saturating_add(self.build_folder_bytes.unwrap_or(0));
        self.available_memory_bytes
            .is_none_or(|bytes| bytes >= MEMORY_PER_WORKER)
            && self.free_disk_bytes.is_none_or(|free| free >= needed)
    }

    /// What was measured, in one line.
    pub fn describe(&self) -> String {
        let gb = |bytes: u64| format!("{:.1} GB", bytes as f64 / GIB as f64);
        let memory = self.available_memory_bytes.map_or_else(
            || "memory unknown".into(),
            |b| format!("{} memory available", gb(b)),
        );
        let mut disk = self.free_disk_bytes.map_or_else(
            || "free disk unknown".into(),
            |b| format!("{} disk free", gb(b)),
        );
        if self.windows_drive_unknown {
            disk.push_str(" (Windows drive unknown)");
        }
        let at_least = if self.build_folder_at_least {
            "at least "
        } else {
            ""
        };
        let build = self.build_folder_bytes.map_or_else(
            || "build folders unknown".into(),
            |b| format!("build folders {at_least}{}", gb(b)),
        );
        format!("{memory}, {disk}, {build}")
    }

    /// The lowest of memory, disk, the configured limit and the client's limit, never under 1.
    /// An explicit limit replaces the machine's numbers and the configured one.
    pub fn report(
        &self,
        explicit: Option<usize>,
        configured: usize,
        client: Option<usize>,
    ) -> MachineReport {
        let mut limits = vec![match explicit {
            Some(n) => (n, "the explicit limit"),
            None => (configured, "the configured limit"),
        }];
        limits.extend(client.map(|n| (n, "the client's limit")));
        if explicit.is_none() {
            limits.extend(self.memory_workers().map(|n| (n, "memory")));
            limits.extend(self.disk_workers().map(|n| (n, "disk")));
        }
        let (workers, limited_by) = limits
            .into_iter()
            .min_by_key(|(n, _)| *n)
            .expect("at least one limit");
        let impl_workers = workers.max(1);
        MachineReport {
            machine: self.clone(),
            impl_workers,
            limited_by: limited_by.into(),
            summary: format!(
                "{}; up to {impl_workers} implementation worker(s), limited by {limited_by}",
                self.describe()
            ),
        }
    }
}

/// Measures the machine for the project at `root`.
pub fn measure(root: &Path, config: &Config) -> Machine {
    let worktrees = root.join(&config.worktree_dir);
    let disk_at = worktrees
        .ancestors()
        .find(|path| path.is_dir())
        .unwrap_or(root);
    let linux_disk = free_disk(disk_at);
    let (windows_disk, windows_drive_unknown) = match wsl_distro() {
        None => (None, false),
        Some(distro) => {
            let free = distro.and_then(|distro| {
                let mounts = fs::read_to_string("/proc/mounts").ok()?;
                let mut reg = Command::new("reg.exe");
                reg.args([
                    "query",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss",
                    "/s",
                ]);
                let answer = output_within(reg, MEASURE_BUDGET)?;
                free_disk(&wsl_drive(&answer, &distro, &mounts)?)
            });
            (free, free.is_none())
        }
    };
    let (build_folder_bytes, build_folder_at_least) =
        match build_folder_size(root, &worktrees, MEASURE_BUDGET) {
            Some((bytes, at_least)) => (Some(bytes), at_least),
            None => (None, false),
        };
    Machine {
        available_memory_bytes: available_memory(),
        free_disk_bytes: [linux_disk, windows_disk].into_iter().flatten().min(),
        windows_drive_unknown,
        build_folder_bytes,
        build_folder_at_least,
    }
}

#[cfg(target_os = "linux")]
fn available_memory() -> Option<u64> {
    let info = fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    Some(line.split_whitespace().next()?.parse::<u64>().ok()? * 1024)
}

#[cfg(target_os = "linux")]
fn free_disk(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` is plain data, and the call only writes into it.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the whole call.
    let ok = unsafe { libc::statvfs(path.as_ptr(), &mut stat) } == 0;
    ok.then(|| stat.f_bavail.saturating_mul(stat.f_frsize))
}

#[cfg(windows)]
fn available_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data; `dwLength` is set as the call requires.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: the pointer is valid for the whole call.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    ok.then_some(status.ullAvailPhys)
}

#[cfg(windows)]
fn free_disk(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    // A relative `.` works too; the API takes any folder on the volume.
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `wide` ends in NUL, and the unused outputs may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0;
    ok.then_some(free)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn available_memory() -> Option<u64> {
    None
}

#[cfg(not(any(target_os = "linux", windows)))]
fn free_disk(_path: &Path) -> Option<u64> {
    None
}

/// `None` outside WSL; inside it, the distribution's name when the environment has it.
fn wsl_distro() -> Option<Option<String>> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let name = std::env::var("WSL_DISTRO_NAME")
        .ok()
        .filter(|name| !name.is_empty());
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    (name.is_some() || kernel.to_ascii_lowercase().contains("microsoft")).then_some(name)
}

/// The command's output, or `None` when it fails or does not answer in time.
fn output_within(mut command: Command, limit: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = stdout.read_to_end(&mut bytes);
        let _ = send.send(read.map(|_| bytes));
    });
    let answer = receive.recv_timeout(limit).ok().and_then(Result::ok);
    if answer.is_none() {
        let _ = child.kill();
    }
    let success = child.wait().ok()?.success();
    answer
        .filter(|_| success)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// Mount point of the Windows drive that holds `distro`'s virtual disk, from the output of
/// `reg query ...\Lxss /s` and the text of `/proc/mounts`.
fn wsl_drive(registry: &str, distro: &str, mounts: &str) -> Option<PathBuf> {
    let base_path = registry.split("HKEY_").find_map(|key| {
        let value = |name: &str| {
            key.lines().find_map(|line| {
                let (found, value) = line.split_once("REG_SZ")?;
                (found.trim() == name).then_some(value.trim())
            })
        };
        value("DistributionName")?
            .eq_ignore_ascii_case(distro)
            .then(|| value("BasePath"))?
    })?;
    let drive = base_path.strip_prefix(r"\\?\").unwrap_or(base_path);
    let drive = drive
        .get(..2)
        .filter(|d| d.starts_with(|c: char| c.is_ascii_alphabetic()) && d.ends_with(':'))?;
    // `/proc/mounts` escapes spaces and backslashes in octal.
    let unescape = |field: &str| field.replace(r"\040", " ").replace(r"\134", r"\");
    mounts.lines().find_map(|line| {
        let mut fields = line.split(' ');
        let source = unescape(fields.next()?);
        let target = unescape(fields.next()?);
        source
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(drive)
            .then(|| PathBuf::from(target))
    })
}

/// Total size of the folders that Git ignores and that have a build or dependency folder's name,
/// and whether time ran out. `None` when Git cannot say what is ignored. Links are not followed.
fn build_folder_size(root: &Path, worktrees: &Path, budget: Duration) -> Option<(u64, bool)> {
    let start = Instant::now();
    // Finding the folders gets half of the time, so that some of it is left to size them.
    let find_until = start + budget / 2;
    let end = start + budget;
    let mut at_least = false;
    let mut found = Vec::new();
    let mut queue = VecDeque::from([(root.to_path_buf(), root.to_path_buf())]);
    while !queue.is_empty() && !at_least {
        // Candidates by repository: a submodule answers for its own folders.
        let mut candidates: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        while let Some((dir, repo)) = queue.pop_front() {
            if Instant::now() >= find_until {
                at_least = true;
                break;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                if !entry.file_type().is_ok_and(|kind| kind.is_dir())
                    || name == ".git"
                    || name == ".hypercoop"
                {
                    continue;
                }
                let path = entry.path();
                if path == worktrees {
                    continue;
                }
                if BUILD_FOLDERS.iter().any(|folder| name == *folder) {
                    candidates.entry(repo.clone()).or_default().push(path);
                } else if path.join(".git").exists() {
                    queue.push_back((path.clone(), path));
                } else {
                    queue.push_back((path, repo.clone()));
                }
            }
        }
        // Without any candidate, still ask Git, so a folder that is no repository reads unknown.
        candidates.entry(root.to_path_buf()).or_default();
        for (repo, folders) in candidates {
            let Some(ignored) = ignored_by_git(&repo, &folders) else {
                if repo == root {
                    return None;
                }
                continue;
            };
            for folder in folders {
                if ignored.contains(&folder) {
                    found.push(folder);
                } else if folder.join(".git").exists() {
                    queue.push_back((folder.clone(), folder));
                } else {
                    queue.push_back((folder, repo.clone()));
                }
            }
        }
    }

    let mut total = 0u64;
    while let Some(dir) = found.pop() {
        if Instant::now() >= end {
            return Some((total, true));
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            // Neither call follows a link.
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => found.push(entry.path()),
                Ok(kind) if kind.is_file() => {
                    total += entry.metadata().map_or(0, |meta| meta.len());
                }
                _ => {}
            }
        }
    }
    Some((total, at_least))
}

/// The folders among `folders` that `repo` ignores, or `None` when Git cannot answer.
fn ignored_by_git(repo: &Path, folders: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let mut input = Vec::new();
    for folder in folders {
        input.extend_from_slice(
            folder
                .strip_prefix(repo)
                .ok()?
                .as_os_str()
                .as_encoded_bytes(),
        );
        input.push(0);
    }
    let mut child = Command::new("git")
        .current_dir(repo)
        .args(["check-ignore", "-z", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let writer = thread::spawn(move || stdin.write_all(&input));
    let output = child.wait_with_output().ok()?;
    let _ = writer.join();
    // 1 means that nothing is ignored.
    if !matches!(output.status.code(), Some(0 | 1)) {
        return None;
    }
    Some(
        output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
            .map(|path| repo.join(path_from_git(path)))
            .collect(),
    )
}

#[cfg(unix)]
fn path_from_git(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(bytes).into()
}

#[cfg(not(unix))]
fn path_from_git(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGISTRY: &str = "\r\n\
HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\r\n\
    DefaultDistribution    REG_SZ    {a}\r\n\
\r\n\
HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{a}\r\n\
    DistributionName    REG_SZ    Ubuntu\r\n\
    BasePath    REG_SZ    C:\\Users\\me\\AppData\\Local\\Packages\\Ubuntu\\LocalState\r\n\
\r\n\
HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{b}\r\n\
    BasePath    REG_SZ    \\\\?\\F:\\WSL\\arch linux\r\n\
    DistributionName    REG_SZ    archlinux\r\n";

    const MOUNTS: &str = "none /usr/lib/wsl overlay rw 0 0\n\
C:\\134 /mnt/c 9p rw,aname=drvfs;path=C:\\ 0 0\n\
F:\\134 /mnt/f 9p rw,aname=drvfs;path=F:\\ 0 0\n";

    #[test]
    fn the_drive_comes_from_the_entry_of_this_distribution() {
        let drive = |distro| wsl_drive(REGISTRY, distro, MOUNTS);
        assert_eq!(drive("archlinux"), Some(PathBuf::from("/mnt/f")));
        // Another distribution, on another drive, with no verbatim prefix.
        assert_eq!(drive("Ubuntu"), Some(PathBuf::from("/mnt/c")));
        assert_eq!(drive("Debian"), None);
        // Drive not mounted.
        assert_eq!(wsl_drive(REGISTRY, "archlinux", ""), None);
        assert_eq!(wsl_drive("", "archlinux", MOUNTS), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_does_not_answer_in_time_is_unknown() {
        let mut slow = Command::new("sleep");
        slow.arg("5");
        let start = Instant::now();
        assert_eq!(output_within(slow, Duration::from_millis(50)), None);
        assert!(start.elapsed() < Duration::from_secs(4));
        let mut quick = Command::new("echo");
        quick.arg("hi");
        assert_eq!(
            output_within(quick, Duration::from_secs(5)).as_deref(),
            Some("hi\n")
        );
    }

    fn machine(memory_gib: u64, disk_gib: u64, build_gib: u64) -> Machine {
        Machine {
            available_memory_bytes: Some(memory_gib * GIB),
            free_disk_bytes: Some(disk_gib * GIB),
            build_folder_bytes: Some(build_gib * GIB),
            ..Machine::default()
        }
    }

    #[test]
    fn workers_are_the_lowest_limit_and_never_under_one() {
        let plan = |m: &Machine| {
            let report = m.report(None, 3, None);
            (report.impl_workers, report.limited_by)
        };
        for (memory, workers, by) in [
            (4, 1, "memory"),
            (8, 2, "memory"),
            (16, 3, "the configured limit"),
            (64, 3, "the configured limit"),
        ] {
            assert_eq!(plan(&machine(memory, 500, 1)), (workers, by.into()));
        }
        // Little disk, with and without build folders.
        assert_eq!(plan(&machine(64, 9, 0)), (1, "disk".into()));
        assert_eq!(plan(&machine(64, 11, 0)).0, 3);
        // Large build folders: two copies of 20 GB fit with 10 GB left.
        assert_eq!(plan(&machine(64, 55, 20)), (2, "disk".into()));
        assert_eq!(plan(&machine(64, 25, 20)), (1, "disk".into()));
        assert_eq!(plan(&Machine::default()).0, 3);

        let small = machine(4, 500, 0);
        assert_eq!(small.report(Some(4), 3, None).impl_workers, 4);
        assert_eq!(small.report(Some(4), 3, Some(2)).impl_workers, 2);
        assert_eq!(small.report(None, 3, Some(2)).limited_by, "memory");
    }

    #[test]
    fn room_for_one_more_needs_memory_and_a_copy_of_the_build_folders() {
        assert!(Machine::default().has_room_for_one_more());
        assert!(machine(4, 15, 5).has_room_for_one_more());
        assert!(!machine(3, 500, 5).has_room_for_one_more());
        assert!(!machine(64, 14, 5).has_room_for_one_more());
    }

    #[test]
    fn the_line_says_what_is_unknown_and_what_is_a_minimum() {
        assert_eq!(
            Machine::default().report(None, 3, None).summary,
            "memory unknown, free disk unknown, build folders unknown; \
             up to 3 implementation worker(s), limited by the configured limit"
        );
        let partial = Machine {
            windows_drive_unknown: true,
            build_folder_at_least: true,
            ..machine(8, 20, 2)
        };
        assert_eq!(
            partial.describe(),
            "8.0 GB memory available, 20.0 GB disk free (Windows drive unknown), \
             build folders at least 2.0 GB"
        );
    }

    fn git_init(dir: &Path) {
        let ok = Command::new("git")
            .current_dir(dir)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(ok.success());
    }

    fn write(root: &Path, path: &str, bytes: usize) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn only_ignored_build_folders_are_counted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let size = |root: &Path| build_folder_size(root, &root.join("wt"), Duration::from_secs(60));
        assert_eq!(size(root), None, "not a repository");
        git_init(root);
        assert_eq!(size(root), Some((0, false)));
        fs::write(
            root.join(".gitignore"),
            "target/\nnode_modules/\ncache/\nwt/\n",
        )
        .unwrap();
        write(root, "target/a/b", 1);
        write(root, "web/node_modules/x", 2);
        write(root, "cache/deep/target/y", 4);
        // Not ignored, not a listed name, or outside the main checkout.
        write(root, "build/source.rs", 100);
        write(root, "build/target/z", 8);
        write(root, "cache/plain", 100);
        write(root, ".hypercoop/worktrees/T001/target/big", 100);
        write(root, "wt/T001/target/big", 100);
        // A nested repository answers for its own folders.
        write(root, "sub/dist/d", 16);
        git_init(&root.join("sub"));
        fs::write(root.join("sub/.gitignore"), "dist/\n").unwrap();
        // So does a submodule with a listed name, which Git refuses to look into from outside.
        write(root, "build/dist/out/e", 32);
        git_init(&root.join("build/dist"));
        fs::write(root.join("build/dist/.gitignore"), "out/\n").unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let done = Command::new("git")
                .current_dir(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success(), "git {args:?}: {done:?}");
        };
        git(&root.join("build/dist"), &["add", "."]);
        git(&root.join("build/dist"), &["commit", "-qm", "sub"]);
        git(root, &["add", "build/dist"]);
        #[cfg(unix)]
        {
            write(root, "elsewhere/big", 100);
            std::os::unix::fs::symlink(root.join("elsewhere"), root.join("target/link")).unwrap();
            std::os::unix::fs::symlink(root.join("target"), root.join("web/target")).unwrap();
        }
        assert_eq!(size(root), Some((1 + 2 + 4 + 8 + 16 + 32, false)));
        assert_eq!(
            build_folder_size(root, &root.join("wt"), Duration::ZERO),
            Some((0, true))
        );
    }

    // macOS only takes file names in UTF-8.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_name_that_is_not_utf8_does_not_hide_the_size() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git_init(root);
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        write(root, "target/a", 1);
        let odd = root.join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        write(&odd, "target/b", 2);
        assert_eq!(
            build_folder_size(root, &root.join("wt"), Duration::from_secs(60)),
            Some((3, false))
        );
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_real_measurement_finds_memory_and_disk() {
        let dir = tempfile::tempdir().unwrap();
        git_init(dir.path());
        let found = measure(dir.path(), &Config::default());
        // Printed for the record: run with `--nocapture`.
        println!("measured: {}", found.describe());
        assert!(found.available_memory_bytes.is_some_and(|b| b > 0));
        assert!(found.free_disk_bytes.is_some());
        assert_eq!(found.build_folder_bytes, Some(0));
    }
}
