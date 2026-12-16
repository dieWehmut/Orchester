use std::io;

use tokio::process::{Child, Command};

#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

#[cfg(windows)]
use windows_sys::Win32::Foundation::HANDLE;
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

/// Owns the operating-system primitive used to terminate a command and its
/// descendants as one unit.
pub struct ProcessTree {
    #[cfg(windows)]
    job: OwnedHandle,
}

impl ProcessTree {
    /// Start a standard-library background command inside this Windows job
    /// before its initial thread executes. Keep this tree alive until the
    /// capture completes; dropping it also ends descendants after root exit.
    #[cfg(windows)]
    pub fn spawn_std(
        &self,
        command: &mut std::process::Command,
    ) -> io::Result<std::process::Child> {
        super::std_windows::spawn_in_job(command, &self.job)
    }

    /// End the complete job of a synchronous helper, including wrappers whose
    /// initial process has already exited. The caller can still wait on child.
    #[cfg(windows)]
    pub fn terminate_std(&self, child: &mut std::process::Child) {
        let _ = unsafe { TerminateJobObject(self.job.as_raw_handle() as HANDLE, 1) };
        let _ = child.kill();
    }

    /// Attach a PTY child, whose handle is owned by a portable PTY backend.
    /// On Unix the PTY backend has already made the child a session leader.
    pub fn attach_pid(&self, pid: u32) -> io::Result<()> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::{
                OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
            };
            let handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let process = unsafe { OwnedHandle::from_raw_handle(handle as _) };
            if unsafe {
                AssignProcessToJobObject(
                    self.job.as_raw_handle() as HANDLE,
                    process.as_raw_handle() as HANDLE,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        #[cfg(not(windows))]
        let _ = pid;
        Ok(())
    }

    /// Interactive job control puts foreground/background jobs in separate
    /// process groups. Terminate all processes in the PTY session, including
    /// disowned jobs, rather than only the shell's process group.
    pub fn terminate_pty(&self, leader: u32, candidates: &[u32]) {
        #[cfg(windows)]
        {
            let _ = (leader, candidates);
            let _ = unsafe { TerminateJobObject(self.job.as_raw_handle() as HANDLE, 1) };
        }
        #[cfg(unix)]
        if let Ok(leader) = i32::try_from(leader) {
            if leader <= 1 || leader == std::process::id() as i32 {
                return;
            }
            let members: Vec<_> = candidates
                .iter()
                .filter_map(|pid| i32::try_from(*pid).ok())
                .filter(|pid| *pid > 1 && *pid != leader && unsafe { libc::getsid(*pid) } == leader)
                .collect();
            for pid in members {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
            unsafe {
                libc::kill(-leader, libc::SIGKILL);
            }
        }
        #[cfg(not(any(unix, windows)))]
        let _ = (leader, candidates);
    }

    pub fn new() -> io::Result<Self> {
        #[cfg(windows)]
        {
            // NULL security attributes create a non-inheritable, unnamed job.
            // Only this owner holds it, so process exit also closes the last
            // handle and terminates its tree even in detached worker threads.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = unsafe { OwnedHandle::from_raw_handle(handle as _) };
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let configured = unsafe {
                SetInformationJobObject(
                    job.as_raw_handle() as HANDLE,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if configured == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { job })
        }

        #[cfg(not(windows))]
        Ok(Self {})
    }

    pub fn configure_command(&self, command: &mut Command) {
        #[cfg(unix)]
        {
            command.process_group(0);
            // Keep descendants whose intermediate parent exits discoverable
            // under the root until terminate has collected and killed them.
            #[cfg(target_os = "linux")]
            unsafe {
                command.pre_exec(|| {
                    // Best effort: even when this is blocked, the process-group
                    // kill and /proc walk still terminate live descendants.
                    let _ = libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0);
                    Ok(())
                });
            }
        }
        #[cfg(windows)]
        {
            // A GUI parent must not create a separate console for each tool
            // invocation. The child stays suspended until attach assigns it
            // to the job and resumes its initial thread, so it cannot spawn a
            // descendant outside the job first.
            command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = command;
        }
    }

    pub fn attach(&self, child: &Child) -> io::Result<()> {
        #[cfg(windows)]
        {
            let process = child.raw_handle().ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "child process already exited")
            })?;
            let pid = child.id().ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "child process already exited")
            })?;
            if let Err(error) = super::std_windows::attach_suspended(
                process as HANDLE,
                pid,
                &self.job,
            ) {
                // configure_command spawned this child suspended, so it has run
                // no user code and has no descendants. Kill it through the
                // original handle before reporting that its tree is unmanaged.
                super::std_windows::terminate_process(process as HANDLE);
                return Err(error);
            }
        }
        #[cfg(not(windows))]
        {
            let _ = child;
        }
        Ok(())
    }

    pub fn terminate(&self, child: &mut Child) {
        #[cfg(windows)]
        {
            let _ = unsafe { TerminateJobObject(self.job.as_raw_handle() as HANDLE, 1) };
        }
        #[cfg(target_os = "linux")]
        if let Some(pid) = child.id() {
            linux::terminate_descendants(pid);
        }
        #[cfg(unix)]
        {
            if let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) {
                if pid > 1 {
                    unsafe {
                        libc::kill(-pid, libc::SIGKILL);
                    }
                }
            }
        }
        let _ = child.start_kill();
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        collections::{HashMap, HashSet},
        fs, io,
        os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        time::Duration,
    };

    #[derive(Clone, Copy)]
    struct ProcEntry {
        ppid: u32,
        state: char,
        starttime: u64,
    }

    impl ProcEntry {
        fn dead(self) -> bool {
            matches!(self.state, 'Z' | 'X' | 'x')
        }
    }

    fn parse_stat(contents: &str) -> Option<(u32, ProcEntry)> {
        let open = contents.find('(')?;
        let close = contents.rfind(')')?;
        if close <= open {
            return None;
        }
        let pid = contents[..open].trim().parse().ok()?;
        let mut fields = contents[close + 1..].split_whitespace();
        let state = fields.next()?.chars().next()?;
        let ppid = fields.next()?.parse().ok()?;
        // After comm, field 3 is state and field 22 is starttime.
        let starttime = fields.nth(17)?.parse().ok()?;
        Some((
            pid,
            ProcEntry {
                ppid,
                state,
                starttime,
            },
        ))
    }

    fn snapshot() -> HashMap<u32, ProcEntry> {
        let mut processes = HashMap::new();
        let Ok(entries) = fs::read_dir("/proc") else {
            return processes;
        };
        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(contents) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
                continue;
            };
            if let Some((parsed, stat)) = parse_stat(&contents) {
                if parsed == pid {
                    processes.insert(pid, stat);
                }
            }
        }
        processes
    }

    /// Collect live descendants of root from the current /proc snapshot.
    /// Parent links, unlike process groups and sessions, survive setsid()
    /// and setpgid(); root is a subreaper so orphaned descendants stay under
    /// it until termination. Returned children-before-parents so parents do
    /// not orphan children while the set is being killed.
    fn descendants(processes: &HashMap<u32, ProcEntry>, root: u32) -> Vec<(u32, u64)> {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (&pid, entry) in processes {
            children.entry(entry.ppid).or_default().push(pid);
        }
        let mut ordered = Vec::new();
        let mut stack = vec![root];
        let mut seen = HashSet::from([root]);
        while let Some(parent) = stack.pop() {
            let Some(list) = children.get(&parent) else {
                continue;
            };
            for &pid in list {
                if !seen.insert(pid) {
                    continue;
                }
                stack.push(pid);
                if let Some(entry) = processes.get(&pid) {
                    if pid > 1 && pid != std::process::id() && !entry.dead() {
                        ordered.push((pid, entry.starttime));
                    }
                }
            }
        }
        ordered.reverse();
        ordered
    }

    /// Kill one collected pid only if it is still the same process identified
    /// by the snapshot start time. A held pidfd prevents PID reuse from
    /// redirecting the signal to an unrelated process.
    fn signal_verified(pid: u32, expected_start: u64) {
        if pid <= 1 || pid == std::process::id() {
            return;
        }
        let raw_fd = unsafe {
            libc::syscall(
                libc::SYS_pidfd_open,
                pid as libc::c_long,
                0 as libc::c_long,
            )
        };
        let pidfd = if raw_fd >= 0 {
            Some(unsafe { OwnedFd::from_raw_fd(raw_fd as RawFd) })
        } else {
            let errno = io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if errno == libc::ESRCH {
                return;
            }
            None
        };
        let current = fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|contents| parse_stat(&contents).map(|(_, entry)| entry));
        let Some(current) = current else {
            return;
        };
        if current.starttime != expected_start || current.dead() {
            return;
        }
        match pidfd {
            Some(fd) => {
                let sent = unsafe {
                    libc::syscall(
                        libc::SYS_pidfd_send_signal,
                        fd.as_raw_fd() as libc::c_long,
                        libc::SIGKILL as libc::c_long,
                        std::ptr::null::<libc::siginfo_t>(),
                        0 as libc::c_long,
                    )
                };
                if sent != 0
                    && io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS)
                {
                    unsafe {
                        libc::kill(pid as libc::pid_t, libc::SIGKILL);
                    }
                }
            }
            None => {
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGKILL);
                }
            }
        }
    }

    /// Freeze root and kill all of its live descendants, re-scanning for
    /// children forked while the set is being terminated. The caller kills
    /// root and its process group afterwards; keeping root stopped until then
    /// prevents it from spawning another generation.
    pub(super) fn terminate_descendants(root: u32) {
        if root <= 1 || root == std::process::id() {
            return;
        }
        let Ok(root_pid) = i32::try_from(root) else {
            return;
        };
        unsafe {
            libc::kill(root_pid, libc::SIGSTOP);
        }
        for _ in 0..64 {
            let processes = snapshot();
            let targets = descendants(&processes, root);
            if targets.is_empty() {
                break;
            }
            for (pid, starttime) in targets {
                signal_verified(pid, starttime);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        process::Stdio,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };

    const PROBE: &str = "ORCHESTER_PROCESS_TREE_PROBE";
    const ROOT: &str = "ORCHESTER_PROCESS_TREE_PROBE_ROOT";
    const TEST: &str = "process::tree::tests::job_probe";

    #[test]
    fn job_handle_is_not_inheritable() {
        use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT};
        let tree = ProcessTree::new().unwrap();
        let mut flags = 0;
        assert_ne!(
            unsafe { GetHandleInformation(tree.job.as_raw_handle() as HANDLE, &mut flags) },
            0
        );
        assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);
    }

    #[test]
    fn job_probe() {
        let Ok(mode) = std::env::var(PROBE) else {
            return;
        };
        let root = PathBuf::from(std::env::var_os(ROOT).unwrap());
        if mode == "parent" {
            // Start the descendant only after the test attached this parent to
            // its job, so the assertion exercises inherited membership.
            for _ in 0..500 {
                if root.join("start").exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(root.join("start").exists());
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(PROBE, "descendant")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            fs::write(root.join("descendant.pid"), child.id().to_string()).unwrap();
            let _ = child.wait();
        } else {
            fs::write(root.join("ready"), "ready").unwrap();
            std::thread::sleep(Duration::from_secs(30));
        }
    }

    #[tokio::test]
    async fn termination_stops_windows_child_and_descendant() {
        let root = std::env::temp_dir().join(format!(
            "orchester-job-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let tree = ProcessTree::new().unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", TEST, "--nocapture"])
            .env(PROBE, "parent")
            .env(ROOT, &root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tree.configure_command(&mut command);
        let mut child = command.spawn().unwrap();
        tree.attach(&child).unwrap();
        fs::write(root.join("start"), "start").unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !root.join("ready").exists() || !root.join("descendant.pid").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let pid: u32 = fs::read_to_string(root.join("descendant.pid"))
            .unwrap()
            .parse()
            .unwrap();
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        assert!(!handle.is_null());
        let descendant = unsafe { OwnedHandle::from_raw_handle(handle as _) };
        assert_eq!(
            unsafe { WaitForSingleObject(descendant.as_raw_handle() as HANDLE, 0) },
            WAIT_TIMEOUT
        );
        tree.terminate(&mut child);
        assert!(!tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success());
        assert_eq!(
            unsafe { WaitForSingleObject(descendant.as_raw_handle() as HANDLE, 5000) },
            WAIT_OBJECT_0
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::*;
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Stdio,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "orchester-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[cfg(target_os = "linux")]
    fn setsid_available() -> bool {
        std::process::Command::new("sh")
            .args(["-c", "command -v setsid >/dev/null 2>&1"])
            .status()
            .is_ok_and(|status| status.success())
    }

    fn process_is_gone(pid: u32) -> bool {
        #[cfg(target_os = "linux")]
        {
            let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return true;
            };
            let Some((_, rest)) = stat.rsplit_once(')') else {
                return true;
            };
            matches!(rest.trim_start().chars().next(), Some('Z' | 'X' | 'x'))
        }
        #[cfg(not(target_os = "linux"))]
        {
            !std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .is_ok_and(|status| status.success())
        }
    }

    #[cfg(target_os = "linux")]
    fn proc_stat(pid: u32) -> Option<Vec<String>> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, rest) = stat.rsplit_once(')')?;
        Some(rest.split_whitespace().map(str::to_owned).collect())
    }

    #[cfg(target_os = "linux")]
    fn proc_ppid(pid: u32) -> Option<u32> {
        proc_stat(pid)?.get(1)?.parse().ok()
    }

    #[cfg(target_os = "linux")]
    fn proc_session(pid: u32) -> Option<u32> {
        proc_stat(pid)?.get(3)?.parse().ok()
    }

    async fn wait_for_pids(path: &Path) -> (u32, u32) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(text) = fs::read_to_string(path) {
                    let mut parts = text.split_whitespace();
                    if let (Some(parent), Some(child)) = (
                        parts.next().and_then(|value| value.parse::<u32>().ok()),
                        parts.next().and_then(|value| value.parse::<u32>().ok()),
                    ) {
                        if parent != child {
                            return (parent, child);
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("fixture writes its process ids")
    }

    async fn wait_for_gone(pids: &[u32]) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while pids.iter().any(|pid| !process_is_gone(*pid)) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("termination must include escaped descendants");
    }

    #[tokio::test]
    async fn termination_stops_a_process_group_descendant() {
        let root = temp_root("group");
        let pid_file = root.join("pids");
        let tree = ProcessTree::new().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                "sleep 30 & echo $$ $! > \"$1\"; wait",
                "sh",
                pid_file.to_str().unwrap(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tree.configure_command(&mut command);
        let mut child = command.spawn().unwrap();
        tree.attach(&child).unwrap();
        let (shell, descendant) = wait_for_pids(&pid_file).await;
        assert_eq!(child.id(), Some(shell));
        assert!(!process_is_gone(shell) && !process_is_gone(descendant));
        tree.terminate(&mut child);
        let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        wait_for_gone(&[shell, descendant]).await;
        fs::remove_dir_all(root).ok();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn termination_stops_a_setsid_grandchild() {
        if !setsid_available() {
            return;
        }
        let root = temp_root("setsid");
        let pid_file = root.join("pids");
        let tree = ProcessTree::new().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                "setsid sleep 30 & echo $$ $! > \"$1\"; wait",
                "sh",
                pid_file.to_str().unwrap(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tree.configure_command(&mut command);
        let mut child = command.spawn().unwrap();
        tree.attach(&child).unwrap();
        let (shell, escaped) = wait_for_pids(&pid_file).await;
        assert_eq!(child.id(), Some(shell));
        assert!(!process_is_gone(shell) && !process_is_gone(escaped));
        assert_eq!(
            proc_session(escaped),
            Some(escaped),
            "grandchild must have left the root session"
        );
        tree.terminate(&mut child);
        let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        wait_for_gone(&[shell, escaped]).await;
        fs::remove_dir_all(root).ok();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn termination_stops_a_reparented_setsid_descendant() {
        if !setsid_available() {
            return;
        }
        let root = temp_root("reparented");
        let script = root.join("spawner.sh");
        fs::write(
            &script,
            "#!/bin/sh\nsetsid sleep 30 &\necho $! > \"$1\"\n",
        )
        .unwrap();
        let escaped_file = root.join("escaped.pid");
        let root_file = root.join("root.pid");
        let tree = ProcessTree::new().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                // Keep the root alive after the intermediate parent exits so
                // its orphaned setsid child reparents to the root subreaper.
                "sh \"$1\" \"$2\" & echo $$ > \"$3\"; exec sleep 30",
                "sh",
                script.to_str().unwrap(),
                escaped_file.to_str().unwrap(),
                root_file.to_str().unwrap(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tree.configure_command(&mut command);
        let mut child = command.spawn().unwrap();
        tree.attach(&child).unwrap();
        let mut last = (None, None, None);
        let waited = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let escaped = fs::read_to_string(&escaped_file)
                    .ok()
                    .and_then(|text| text.trim().parse::<u32>().ok());
                let root_pid = fs::read_to_string(&root_file)
                    .ok()
                    .and_then(|text| text.trim().parse::<u32>().ok());
                last = (escaped, root_pid, escaped.and_then(proc_ppid));
                if let (Some(escaped), Some(root_pid)) = (escaped, root_pid) {
                    if proc_ppid(escaped) == Some(root_pid) {
                        return (escaped, root_pid);
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        let (escaped, root_pid) = match waited {
            Ok(pids) => pids,
            Err(_) => panic!(
                "orphaned setsid descendant must reparent to the root subreaper: {last:?}"
            ),
        };
        assert_eq!(child.id(), Some(root_pid));
        assert_eq!(proc_session(escaped), Some(escaped));
        assert!(!process_is_gone(root_pid) && !process_is_gone(escaped));
        tree.terminate(&mut child);
        let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        wait_for_gone(&[root_pid, escaped]).await;
        fs::remove_dir_all(root).ok();
    }
}
