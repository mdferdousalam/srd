//! Management actions that need no screen.

use std::process::Command;
use std::time::Duration;

use srd_proto::peer::{Action, PowerOp, Process, Reply, Stats};
use sysinfo::{Disks, Pid, ProcessesToUpdate, System};

/// May block for a moment. Permissions are checked by the caller.
pub fn perform(action: &Action) -> Reply {
    match action {
        Action::Stats => stats(),
        Action::Processes => processes(),
        Action::Kill { pid, start_time } => kill(*pid, *start_time),
        Action::Power { op } => power(*op),
    }
}

fn failed(message: impl ToString) -> Reply {
    Reply::Failed {
        message: message.to_string(),
    }
}

fn stats() -> Reply {
    let mut system = System::new();
    system.refresh_memory();
    // CPU use is the difference between two readings.
    system.refresh_cpu_usage();
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    system.refresh_cpu_usage();
    let disks = Disks::new_with_refreshed_list();
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    let (disk_total, disk_free) = disks
        .iter()
        .find(|d| d.mount_point().as_os_str() == root)
        .map_or((0, 0), |d| (d.total_space(), d.available_space()));
    Reply::Stats(Stats {
        cpu_percent: system.global_cpu_usage(),
        memory_used: system.used_memory(),
        memory_total: system.total_memory(),
        disk_used: disk_total.saturating_sub(disk_free),
        disk_total,
        uptime_secs: System::uptime(),
    })
}

fn processes() -> Reply {
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.max(Duration::from_millis(200)));
    system.refresh_processes(ProcessesToUpdate::All, true);
    let mut list: Vec<Process> = system
        .processes()
        .values()
        .filter(|p| p.thread_kind().is_none())
        .map(|p| Process {
            pid: p.pid().as_u32(),
            start_time: p.start_time(),
            name: p.name().to_string_lossy().chars().take(80).collect(),
            cpu_percent: p.cpu_usage(),
            memory: p.memory(),
        })
        .collect();
    list.sort_by(|a, b| {
        b.cpu_percent
            .total_cmp(&a.cpu_percent)
            .then(b.memory.cmp(&a.memory))
    });
    // Keeps the reply below the 64 KiB message limit.
    list.truncate(200);
    Reply::Processes { list }
}

fn kill(pid: u32, start_time: u64) -> Reply {
    if pid == std::process::id() {
        return failed("that is SRD itself");
    }
    let pid = Pid::from_u32(pid);
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    match system.process(pid) {
        Some(p) if p.start_time() == start_time => {
            if p.kill() {
                Reply::Done
            } else {
                failed("the system refused")
            }
        }
        _ => failed("the process has already ended"),
    }
}

fn power(op: PowerOp) -> Reply {
    let (program, args) = power_command(op);
    match Command::new(program).args(args).output() {
        Ok(o) if o.status.success() => Reply::Done,
        Ok(o) => failed(String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => failed(format!("{program}: {e}")),
    }
}

fn power_command(op: PowerOp) -> (&'static str, &'static [&'static str]) {
    if cfg!(target_os = "macos") {
        match op {
            // There is no public lock call. Turning the display off locks the Mac when
            // "require password" is on, which is the default.
            PowerOp::Lock => ("/usr/bin/pmset", &["displaysleepnow"]),
            PowerOp::Sleep => ("/usr/bin/pmset", &["sleepnow"]),
            PowerOp::Restart => (
                "/usr/bin/osascript",
                &["-e", "tell application \"System Events\" to restart"],
            ),
            PowerOp::ShutDown => (
                "/usr/bin/osascript",
                &["-e", "tell application \"System Events\" to shut down"],
            ),
        }
    } else if cfg!(windows) {
        match op {
            PowerOp::Lock => ("rundll32.exe", &["user32.dll,LockWorkStation"]),
            PowerOp::Sleep => ("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
            PowerOp::Restart => ("shutdown.exe", &["/r", "/t", "0"]),
            PowerOp::ShutDown => ("shutdown.exe", &["/s", "/t", "0"]),
        }
    } else {
        match op {
            PowerOp::Lock => ("loginctl", &["lock-session"]),
            PowerOp::Sleep => ("systemctl", &["suspend"]),
            PowerOp::Restart => ("systemctl", &["reboot"]),
            PowerOp::ShutDown => ("systemctl", &["poweroff"]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_real_numbers() {
        let Reply::Stats(s) = stats() else { panic!() };
        assert!(s.memory_total > 0 && s.memory_used <= s.memory_total);
        let Reply::Processes { list } = processes() else {
            panic!()
        };
        assert!(!list.is_empty());
        assert!(serde_json::to_string(&list).unwrap().len() < srd_proto::MAX_MESSAGE);
    }

    #[test]
    fn kills_only_the_exact_process() {
        let mut child = if cfg!(windows) {
            Command::new("ping")
                .args(["-n", "30", "127.0.0.1"])
                .spawn()
                .unwrap()
        } else {
            Command::new("sleep").arg("30").spawn().unwrap()
        };
        let pid = Pid::from_u32(child.id());
        let mut system = System::new();
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        let start = system.process(pid).unwrap().start_time();
        assert!(matches!(kill(child.id(), start + 1), Reply::Failed { .. }));
        assert!(
            child.try_wait().unwrap().is_none(),
            "wrong process was killed"
        );
        assert_eq!(kill(child.id(), start), Reply::Done);
        child.wait().unwrap();
    }
}
