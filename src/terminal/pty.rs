use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Duration;

const SHELLS: &[(&str, &[&str])] = &[
    ("/bin/zsh", &["-f", "-i"]),
    ("/usr/bin/zsh", &["-f", "-i"]),
    ("/bin/bash", &["--noprofile", "--norc", "-i"]),
    ("/bin/sh", &["-i"]),
    ("/bin/ksh", &["-i"]),
    ("/bin/tcsh", &["-f", "-i"]),
    ("/bin/csh", &["-f", "-i"]),
    (
        "/opt/homebrew/bin/fish",
        &["--no-config", "--private", "--interactive"],
    ),
    (
        "/usr/local/bin/fish",
        &["--no-config", "--private", "--interactive"],
    ),
];

struct Account {
    name: String,
    home: PathBuf,
    shell: String,
}

fn account() -> io::Result<Account> {
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result = ptr::null_mut();
    let mut buffer = vec![0; 16_384];
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            entry.as_mut_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut result,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    if result.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No local user account",
        ));
    }
    // getpwuid_r keeps the three strings in buffer until it goes out of scope.
    let (name, home, shell) = unsafe {
        let entry = entry.assume_init();
        (
            CStr::from_ptr(entry.pw_name).to_string_lossy().into_owned(),
            CStr::from_ptr(entry.pw_dir).to_bytes(),
            CStr::from_ptr(entry.pw_shell)
                .to_string_lossy()
                .into_owned(),
        )
    };
    Ok(Account {
        name,
        home: std::ffi::OsStr::from_bytes(home).into(),
        shell,
    })
}

pub(super) struct Pty {
    master: Option<OwnedFd>,
    child: Option<libc::pid_t>,
}

impl Pty {
    pub(super) fn new(
        cwd: Option<&Path>,
        preference: &str,
        rows: u16,
        cols: u16,
    ) -> io::Result<Self> {
        let user = account()?;
        let requested = match preference {
            "zsh" => "/bin/zsh",
            "bash" => "/bin/bash",
            _ => user.shell.as_str(),
        };
        let (shell, flags) = SHELLS
            .iter()
            .find(|(shell, _)| *shell == requested && Path::new(shell).is_file())
            .unwrap_or(&SHELLS[0]);
        let cwd = cwd.unwrap_or(&user.home);
        if !cwd.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Terminal folder is unavailable",
            ));
        }
        let directory = CString::new(cwd.as_os_str().as_bytes())?;
        let arguments: Vec<_> = std::iter::once(*shell)
            .chain(flags.iter().copied())
            .map(|arg| CString::new(arg).unwrap())
            .collect();
        let mut home = b"HOME=".to_vec();
        home.extend_from_slice(user.home.as_os_str().as_bytes());
        let environment = [
            CString::new(home)?,
            CString::new(format!("USER={}", user.name))?,
            CString::new(format!("LOGNAME={}", user.name))?,
            CString::new(format!("SHELL={shell}"))?,
            CString::new("PATH=/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin")?,
            CString::new("TERM=xterm-256color")?,
            CString::new("COLORTERM=truecolor")?,
            CString::new("LANG=en_US.UTF-8")?,
            CString::new("HISTFILE=/dev/null")?,
        ];
        let pointers = |strings: &[CString]| {
            strings
                .iter()
                .map(|string| string.as_ptr())
                .chain(std::iter::once(ptr::null()))
                .collect::<Vec<_>>()
        };
        let argv = pointers(&arguments);
        let envp = pointers(&environment);
        let mut master = -1;
        let mut size = window_size(rows, cols);
        // Only async-signal-safe operations run in the child between forkpty and execve.
        let child =
            unsafe { libc::forkpty(&mut master, ptr::null_mut(), ptr::null_mut(), &mut size) };
        if child == 0 {
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::signal(libc::SIGQUIT, libc::SIG_DFL);
                libc::signal(libc::SIGTSTP, libc::SIG_DFL);
                if libc::chdir(directory.as_ptr()) == 0 {
                    libc::execve(argv[0], argv.as_ptr(), envp.as_ptr());
                }
                let message = b"Unable to start terminal\r\n";
                libc::write(libc::STDERR_FILENO, message.as_ptr().cast(), message.len());
                libc::_exit(126);
            }
        }
        if child < 0 {
            return Err(io::Error::last_os_error());
        }
        let pty = Self {
            master: Some(unsafe { OwnedFd::from_raw_fd(master) }),
            child: Some(child),
        };
        if unsafe { libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC) } < 0
            || unsafe { libc::fcntl(master, libc::F_SETFL, libc::O_NONBLOCK) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(pty)
    }

    fn fd(&self) -> Option<libc::c_int> {
        self.master.as_ref().map(AsRawFd::as_raw_fd)
    }

    pub(super) fn running(&self) -> bool {
        self.child.is_some()
    }

    pub(super) fn resize(&self, rows: u16, cols: u16) {
        if let Some(fd) = self.fd() {
            unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &window_size(rows, cols)) };
        }
    }

    pub(super) fn read(&mut self, mut output: impl FnMut(&[u8])) {
        if let Some(fd) = self.fd() {
            let mut buffer = [0; 8192];
            for _ in 0..16 {
                let count = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                if count > 0 {
                    output(&buffer[..count as usize]);
                    continue;
                }
                if count < 0 {
                    match io::Error::last_os_error().kind() {
                        io::ErrorKind::Interrupted => continue,
                        io::ErrorKind::WouldBlock => break,
                        _ => (),
                    }
                }
                self.master.take();
                break;
            }
        }
        if let Some(child) = self.child {
            if reaped(child) {
                self.child = None;
            }
        }
    }

    pub(super) fn write(&self, pending: &mut Vec<u8>) {
        let Some(fd) = self.fd() else {
            pending.clear();
            return;
        };
        if pending.is_empty() {
            return;
        }
        let count = unsafe { libc::write(fd, pending.as_ptr().cast(), pending.len()) };
        if count > 0 {
            pending.drain(..count as usize);
        } else if count < 0 {
            match io::Error::last_os_error().kind() {
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock => (),
                _ => pending.clear(),
            }
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.master.take();
        let Some(child) = self.child.take() else {
            return;
        };
        if reaped(child) {
            return;
        }
        unsafe { libc::kill(child, libc::SIGHUP) };
        std::thread::spawn(move || {
            for _ in 0..20 {
                if reaped(child) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            // The child cannot be confused with a reused pid before waitpid reaps it.
            unsafe { libc::kill(child, libc::SIGKILL) };
            loop {
                let result = unsafe { libc::waitpid(child, ptr::null_mut(), 0) };
                if result >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                    break;
                }
            }
        });
    }
}

fn reaped(child: libc::pid_t) -> bool {
    let result = unsafe { libc::waitpid(child, ptr::null_mut(), libc::WNOHANG) };
    result == child
        || (result < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD))
}

fn window_size(rows: u16, cols: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn interactive_shell_uses_selected_folder_and_pty_size() {
        let mut terminal = Pty::new(Some(Path::new("/private/tmp")), "bash", 24, 80).unwrap();
        terminal.resize(37, 96);
        let mut command =
            b"printf 'where=%s size=%s interactive=%s\\n' \"$PWD\" \"$(stty size)\" \"$-\"; exit\n"
                .to_vec();
        let at = Instant::now();
        let mut output = vec![];
        while terminal.running() && at.elapsed() < Duration::from_secs(4) {
            terminal.write(&mut command);
            terminal.read(|chunk| output.extend_from_slice(chunk));
            std::thread::sleep(Duration::from_millis(10));
        }
        terminal.read(|chunk| output.extend_from_slice(chunk));
        let output = String::from_utf8_lossy(&output);
        let result = output
            .lines()
            .find_map(|line| line.strip_prefix("where=/private/tmp size=37 96 interactive="))
            .unwrap_or_else(|| panic!("Unexpected terminal output: {output}"));
        assert!(result.contains('i'), "{output}");
        assert!(!terminal.running());
    }
}
