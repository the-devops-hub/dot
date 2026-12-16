use std::env;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperatingSystem {
    Linux,
    Macos,
}

impl OperatingSystem {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            OperatingSystem::Macos
        } else {
            OperatingSystem::Linux
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            OperatingSystem::Linux => "linux",
            OperatingSystem::Macos => "darwin",
        }
    }

    pub fn title_name(self) -> &'static str {
        match self {
            OperatingSystem::Linux => "Linux",
            OperatingSystem::Macos => "macOS",
        }
    }

    /// Capitalised uname-style name (`Linux`, `Darwin`), used by GoReleaser
    /// projects such as crane, eksctl and act.
    pub fn capital_name(self) -> &'static str {
        match self {
            OperatingSystem::Linux => "Linux",
            OperatingSystem::Macos => "Darwin",
        }
    }

    pub fn zig_name(self) -> &'static str {
        match self {
            OperatingSystem::Linux => "linux",
            OperatingSystem::Macos => "macos",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
    Arm,
    I386,
}

impl Arch {
    pub fn current() -> Self {
        if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else if cfg!(target_arch = "arm") {
            Arch::Arm
        } else if cfg!(target_arch = "x86") {
            Arch::I386
        } else {
            Arch::X86_64
        }
    }

    pub fn go_name(self) -> &'static str {
        match self {
            Arch::X86_64 => "amd64",
            Arch::Aarch64 => "arm64",
            Arch::Arm => "arm",
            Arch::I386 => "386",
        }
    }

    pub fn uname_name(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
            Arch::Arm => "armv7l",
            Arch::I386 => "i686",
        }
    }

    pub fn alt_name(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "arm64",
            Arch::Arm => "arm",
            Arch::I386 => "386",
        }
    }

    /// Suffix appended to asset names by projects that treat amd64 as the
    /// unmarked default (e.g. kube-linter-linux.tar.gz vs kube-linter-linux_arm64.tar.gz).
    pub fn suffix_name(self) -> &'static str {
        match self {
            Arch::X86_64 => "",
            Arch::Aarch64 => "_arm64",
            Arch::Arm => "_arm",
            Arch::I386 => "_386",
        }
    }

    pub fn x64_name(self) -> &'static str {
        match self {
            Arch::X86_64 => "x64",
            Arch::Aarch64 => "arm64",
            Arch::Arm => "arm",
            Arch::I386 => "x86",
        }
    }

    pub fn rust_target(self, os: OperatingSystem) -> &'static str {
        match os {
            OperatingSystem::Linux => match self {
                Arch::X86_64 => "x86_64-unknown-linux-gnu",
                Arch::Aarch64 => "aarch64-unknown-linux-gnu",
                Arch::Arm => "armv7-unknown-linux-gnueabihf",
                Arch::I386 => "i686-unknown-linux-gnu",
            },
            OperatingSystem::Macos => match self {
                Arch::X86_64 => "x86_64-apple-darwin",
                Arch::Aarch64 => "aarch64-apple-darwin",
                Arch::Arm => "arm-apple-darwin",
                Arch::I386 => "i686-apple-darwin",
            },
        }
    }

    /// Like `rust_target`, but the statically linked musl triple on Linux, for
    /// projects that ship only musl builds there (e.g. just). macOS is unchanged.
    pub fn rust_target_musl(self, os: OperatingSystem) -> &'static str {
        match os {
            OperatingSystem::Linux => match self {
                Arch::X86_64 => "x86_64-unknown-linux-musl",
                Arch::Aarch64 => "aarch64-unknown-linux-musl",
                Arch::Arm => "armv7-unknown-linux-musleabihf",
                Arch::I386 => "i686-unknown-linux-musl",
            },
            OperatingSystem::Macos => self.rust_target(os),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
    Unknown,
}

impl Shell {
    pub fn detect() -> Self {
        let shell_env = match env::var("SHELL") {
            Ok(v) => v,
            Err(_) => return Shell::Unknown,
        };
        let name = std::path::Path::new(&shell_env)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        match name {
            "bash" => Shell::Bash,
            "zsh" => Shell::Zsh,
            "fish" => Shell::Fish,
            _ => Shell::Unknown,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
            Shell::Unknown => "unknown",
        }
    }

    pub fn integration_file_name(self) -> &'static str {
        match self {
            Shell::Bash => "shell-integration.bash",
            Shell::Zsh => "shell-integration.zsh",
            Shell::Fish => "shell-integration.fish",
            Shell::Unknown => "shell-integration.sh",
        }
    }

    pub fn path_add_syntax(self, dir: &str) -> String {
        match self {
            Shell::Fish => format!("set -gx PATH {dir} $PATH"),
            _ => format!("export PATH=\"{dir}:$PATH\""),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Pacman,
    Apt,
    Dnf,
    Yum,
    Zypper,
    Apk,
    Brew,
    Flatpak,
    Snap,
    Unknown,
}

impl PackageManager {
    pub fn detect() -> Self {
        let native = [
            PackageManager::Pacman,
            PackageManager::Apt,
            PackageManager::Dnf,
            PackageManager::Yum,
            PackageManager::Zypper,
            PackageManager::Apk,
        ];
        for pm in native {
            if pm.is_available() {
                return pm;
            }
        }
        if PackageManager::Brew.is_available() {
            return PackageManager::Brew;
        }
        if PackageManager::Flatpak.is_available() {
            return PackageManager::Flatpak;
        }
        if PackageManager::Snap.is_available() {
            return PackageManager::Snap;
        }
        PackageManager::Unknown
    }

    pub fn is_available(self) -> bool {
        let cmd = match self.command() {
            Some(c) => c,
            None => return false,
        };
        crate::util::find_in_path(cmd).is_some()
    }

    pub fn command(self) -> Option<&'static str> {
        match self {
            PackageManager::Pacman => Some("pacman"),
            PackageManager::Apt => Some("apt"),
            PackageManager::Dnf => Some("dnf"),
            PackageManager::Yum => Some("yum"),
            PackageManager::Zypper => Some("zypper"),
            PackageManager::Apk => Some("apk"),
            PackageManager::Brew => Some("brew"),
            PackageManager::Flatpak => Some("flatpak"),
            PackageManager::Snap => Some("snap"),
            PackageManager::Unknown => None,
        }
    }

    pub fn install_args(self) -> &'static [&'static str] {
        match self {
            PackageManager::Pacman => &["sudo", "pacman", "-S", "--noconfirm"],
            PackageManager::Apt => &["sudo", "apt-get", "install", "-y"],
            PackageManager::Dnf => &["sudo", "dnf", "install", "-y"],
            PackageManager::Yum => &["sudo", "yum", "install", "-y"],
            PackageManager::Zypper => &["sudo", "zypper", "install", "-y"],
            PackageManager::Apk => &["sudo", "apk", "add"],
            PackageManager::Brew => &["brew", "install"],
            PackageManager::Flatpak => &["flatpak", "install", "-y"],
            PackageManager::Snap => &["snap", "install"],
            PackageManager::Unknown => &[],
        }
    }

    /// Command to upgrade an already-installed package, for package managers where
    /// `install_args` does not do that. dnf5 reports "Nothing to do" (exit 0) when
    /// asked to `install` a package that is already present, even if a newer version
    /// is available. `None` means `install_args` already upgrades.
    pub fn upgrade_args(self) -> Option<&'static [&'static str]> {
        match self {
            PackageManager::Dnf => Some(&["sudo", "dnf", "upgrade", "-y"]),
            _ => None,
        }
    }

    /// The version of `pkg` currently installed via this package manager, if any.
    /// Returns `None` on any failure (command missing, package not installed, output
    /// we can't parse) rather than erroring - callers should fall back gracefully.
    pub fn installed_version(self, pkg: &str) -> Option<String> {
        use std::process::Command;
        match self {
            PackageManager::Apt => {
                let out = Command::new("dpkg-query")
                    .args(["-W", "-f=${Version}", pkg])
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            }
            PackageManager::Dnf | PackageManager::Yum | PackageManager::Zypper => {
                let out = Command::new("rpm")
                    // Include the epoch when there is one, matching how dnf/zypper print
                    // available versions ("5:6.2.0-1.fc45"), so the two compare equal.
                    .args([
                        "-q",
                        "--qf",
                        "%|EPOCH?{%{EPOCH}:}|%{VERSION}-%{RELEASE}",
                        pkg,
                    ])
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            }
            PackageManager::Pacman => {
                let out = Command::new("pacman").args(["-Q", pkg]).output().ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout);
                s.split_whitespace().nth(1).map(|v| v.to_string())
            }
            PackageManager::Apk => {
                let out = Command::new("apk")
                    .args(["list", "--installed", pkg])
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout);
                let first_field = s.lines().next()?.split_whitespace().next()?;
                first_field
                    .strip_prefix(&format!("{pkg}-"))
                    .map(|v| v.to_string())
            }
            _ => None,
        }
    }

    /// The version this package manager would install/upgrade to right now, if any.
    /// Returns `None` on any failure - callers should fall back gracefully.
    pub fn candidate_version(self, pkg: &str) -> Option<String> {
        use std::process::Command;
        match self {
            PackageManager::Apt => {
                let out = Command::new("apt-cache")
                    .args(["policy", pkg])
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout);
                for line in s.lines() {
                    if let Some(v) = line.trim().strip_prefix("Candidate:") {
                        let v = v.trim();
                        return if v.is_empty() || v == "(none)" {
                            None
                        } else {
                            Some(v.to_string())
                        };
                    }
                }
                None
            }
            PackageManager::Dnf | PackageManager::Yum => {
                let cmd = self.command()?;
                let out = Command::new(cmd)
                    .args(["-q", "list", "--available", pkg])
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout);
                let line = s.lines().rev().find(|l| l.contains(pkg))?;
                line.split_whitespace().nth(1).map(|v| v.to_string())
            }
            PackageManager::Zypper => {
                let out = Command::new("zypper")
                    .args(["--non-interactive", "info", pkg])
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout);
                for line in s.lines() {
                    if let Some(v) = line.trim().strip_prefix("Version") {
                        let v = v.trim_start_matches(':').trim();
                        if !v.is_empty() {
                            return Some(v.to_string());
                        }
                    }
                }
                None
            }
            PackageManager::Pacman => {
                let out = Command::new("pacman").args(["-Si", pkg]).output().ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout);
                for line in s.lines() {
                    if let Some(v) = line.trim().strip_prefix("Version") {
                        let v = v.trim_start_matches(':').trim();
                        if !v.is_empty() {
                            return Some(v.to_string());
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_current_does_not_panic() {
        let _ = OperatingSystem::current();
    }

    #[test]
    fn arch_current_does_not_panic() {
        let _ = Arch::current();
    }

    #[test]
    fn shell_detect_does_not_panic() {
        let _ = Shell::detect();
    }

    #[test]
    fn package_manager_command_names() {
        assert_eq!(PackageManager::Pacman.command(), Some("pacman"));
        assert_eq!(PackageManager::Apt.command(), Some("apt"));
        assert_eq!(PackageManager::Unknown.command(), None);
    }

    #[test]
    fn arch_suffix_names() {
        assert_eq!(Arch::X86_64.suffix_name(), "");
        assert_eq!(Arch::Aarch64.suffix_name(), "_arm64");
    }

    #[test]
    fn dnf_upgrades_installed_packages_with_upgrade_not_install() {
        assert_eq!(
            PackageManager::Dnf.upgrade_args(),
            Some(&["sudo", "dnf", "upgrade", "-y"][..])
        );
        assert_eq!(PackageManager::Apt.upgrade_args(), None);
    }

    #[test]
    fn rust_target_linux_x86_64() {
        assert_eq!(
            Arch::X86_64.rust_target(OperatingSystem::Linux),
            "x86_64-unknown-linux-gnu"
        );
    }

    #[test]
    fn rust_target_macos_aarch64() {
        assert_eq!(
            Arch::Aarch64.rust_target(OperatingSystem::Macos),
            "aarch64-apple-darwin"
        );
    }

    #[test]
    fn rust_target_musl_is_musl_on_linux_and_darwin_on_macos() {
        assert_eq!(
            Arch::X86_64.rust_target_musl(OperatingSystem::Linux),
            "x86_64-unknown-linux-musl"
        );
        assert_eq!(
            Arch::Aarch64.rust_target_musl(OperatingSystem::Macos),
            "aarch64-apple-darwin"
        );
    }
}
