//! Everything that differs between operating systems about running the player.

use anyhow::{Result, bail};
use std::{path::Path, process::{Child, Command}};

/// Spotify's download for this machine, if it publishes one.
pub const SOLOIST_URL: Option<&str> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("https://soloist-builds.spotifycdn.com/soloist_release_x86_64.tar.gz")
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    Some("https://soloist-builds.spotifycdn.com/soloist_release_arm64.tar.gz")
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some("https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip")
} else {
    None
};
pub const SOLOIST: &str = if cfg!(windows) { "soloist.exe" } else { "soloist" };
/// What to call this machine.
pub const HERE: &str = if cfg!(target_os = "macos") { "This Mac" } else { "This Computer" };
/// Whether the renderer can blur what's behind an element.
pub const BLUR: bool = cfg!(any(target_os = "macos", target_os = "linux", target_os = "windows"));

/// Full paths on macOS and Windows, so PATH can't substitute another program.
fn tool(name: &str) -> Command {
    #[cfg(windows)]
    let c = {
        use std::os::windows::process::CommandExt as _;
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let path = match name {
            "powershell" => format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"),
            _ => format!(r"{root}\System32\{name}.exe"),
        };
        let mut c = Command::new(path);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(target_os = "macos")]
    let c = Command::new(if name == "ps" || name == "kill" { format!("/bin/{name}") } else { format!("/usr/bin/{name}") });
    #[cfg(not(any(windows, target_os = "macos")))]
    let c = Command::new(name);
    c
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Keeps a console window from flashing up on Windows.
pub fn hide_window(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Unpacks only the player. Windows' own tar reads zip files.
pub fn extract(archive: &Path, into: &Path) -> Result<bool> {
    Ok(tool("tar").arg("-xf").arg(archive).arg("-C").arg(into).arg(SOLOIST).status()?.success())
}

/// Refuses anything not signed by Spotify, where the platform signs programs.
pub fn verify(binary: &Path) -> Result<()> {
    if !signed(binary)? {
        bail!("The player isn't signed by Spotify, so it won't be run");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn signed(binary: &Path) -> Result<bool> {
    const REQUIREMENT: &str = r#"=anchor apple generic and certificate leaf[subject.OU] = "2FNC3A47ZF""#;
    Ok(tool("codesign").args(["--verify", "--strict", "-R", REQUIREMENT]).arg(binary).output()?.status.success())
}

#[cfg(windows)]
fn signed(binary: &Path) -> Result<bool> {
    // The path travels in the environment so it can't be read as script.
    const SCRIPT: &str = "$s = Get-AuthenticodeSignature -LiteralPath $env:SPOTIFLY_VERIFY; \
if ($s.Status -eq 'Valid' -and $s.SignerCertificate.Subject -match '(^|, )O=Spotify AB(,|$)') { exit 0 } else { exit 1 }";
    Ok(tool("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("SPOTIFLY_VERIFY", binary)
        .output()?.status.success())
}

/// Linux programs carry no signature and Spotify publishes no checksum, so this
/// rests on the HTTPS download; only check that it's a program at all.
#[cfg(not(any(windows, target_os = "macos")))]
fn signed(binary: &Path) -> Result<bool> {
    use std::io::Read as _;
    let mut magic = [0; 4];
    std::fs::File::open(binary)?.read_exact(&mut magic)?;
    Ok(&magic == b"\x7fELF")
}

/// Asks a process to finish. On Windows there's no polite way; the caller kills.
pub fn ask_to_stop(pid: u32) {
    if cfg!(unix) {
        let _ = tool("kill").arg(pid.to_string()).status();
    }
}

/// Ends a player left behind if the app was killed. Only ever touches a process
/// whose executable is our own copy.
pub fn end_orphan(pid: u32, binary: &Path) {
    #[cfg(target_os = "macos")]
    let ours = tool("ps").args(["-p", &pid.to_string(), "-o", "comm="]).output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == binary.to_string_lossy());
    #[cfg(target_os = "linux")]
    let ours = std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe == binary);
    // The job object already took care of it.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let ours = {
        let _ = (pid, binary);
        false
    };
    if ours {
        ask_to_stop(pid);
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
}

/// Ends the player if this app dies, however it dies.
pub struct Guard {
    /// A tiny process whose stdin closes when we go away.
    #[cfg(unix)]
    pub watchdog: Child,
    /// Killing everything in the job is what closing its last handle does.
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
}

impl Guard {
    #[cfg(unix)]
    pub fn new(player: &Child) -> Result<Guard> {
        use anyhow::Context as _;
        use std::{os::unix::process::CommandExt as _, process::Stdio};
        let watchdog = Command::new("/bin/sh")
            .args(["-c", "read _; kill -KILL \"$1\"", "sh", &player.id().to_string()])
            // Survive the terminal signalling the app's process group.
            .process_group(0)
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().context("Couldn't start the Spotify player watchdog")?;
        Ok(Guard { watchdog })
    }

    #[cfg(windows)]
    pub fn new(player: &Child) -> Result<Guard> {
        use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if raw.is_null() {
                bail!("Couldn't create a job for Spotify's player");
            }
            let job = OwnedHandle::from_raw_handle(raw);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = std::mem::size_of_val(&info) as u32;
            if SetInformationJobObject(raw, JobObjectExtendedLimitInformation, &info as *const _ as *const _, size) == 0
                || AssignProcessToJobObject(raw, player.as_raw_handle()) == 0
            {
                bail!("Couldn't supervise Spotify's player");
            }
            Ok(Guard { _job: job })
        }
    }
}

#[cfg(unix)]
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.watchdog.kill();
        let _ = self.watchdog.wait();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(not(target_os = "linux"))]
    fn rejects_other_signatures() {
        let other = if cfg!(windows) { r"C:\Windows\System32\tar.exe" } else { "/bin/ls" };
        assert!(super::verify(std::path::Path::new(other)).is_err());
    }
    #[test]
    #[cfg(target_os = "linux")]
    fn rejects_non_programs() {
        assert!(super::verify(std::path::Path::new("/etc/passwd")).is_err());
    }
}
