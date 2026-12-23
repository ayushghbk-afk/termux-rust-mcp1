//! OS differences live here. Windows is the target; the Unix branch allows local testing.
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub fn home() -> Option<String> {
    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok()
}

/// cmd.exe cannot use a `\\?\C:\...` path (from canonicalize) as its working directory.
pub fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

pub fn shell(command: &str) -> Command {
    #[cfg(windows)]
    {
        // raw_arg: cmd.exe does not understand Rust's default argument escaping.
        let mut c = Command::new("cmd");
        c.raw_arg("/D /S /C").raw_arg(format!("\"{command}\""));
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("sh");
        c.arg("-c").arg(command);
        c
    }
}

pub fn new_group(c: &mut Command) {
    #[cfg(windows)]
    c.creation_flags(0x0000_0200); // CREATE_NEW_PROCESS_GROUP
    #[cfg(unix)]
    c.process_group(0);
}

#[cfg(windows)]
pub fn pid_alive(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        // If tasklist itself fails, do not declare a running job dead.
        .map(|o| !o.status.success() || String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
        .unwrap_or(true)
}

#[cfg(unix)]
pub fn pid_alive(pid: i64) -> bool {
    pid > 0 && Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(windows)]
pub fn kill_tree(pid: i64) {
    let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
}

#[cfg(unix)]
pub fn kill_tree(pid: i64) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let pid = pid as i32;
    if pid > 0 && unsafe { kill(-pid, 15) } != 0 {
        unsafe { kill(pid, 15) };
    }
}
