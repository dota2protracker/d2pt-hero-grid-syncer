use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

/// Check if Dota 2 (`dota2.exe` on Windows, `dota2` on Linux/macOS) is currently running.
pub fn is_dota2_running() -> bool {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());

    sys.processes().values().any(|proc_| {
        let name = proc_.name().to_string_lossy().to_ascii_lowercase();
        name == "dota2" || name == "dota2.exe"
    })
}
