use crate::platform::{Arch, OperatingSystem};
use crate::template::{render, TemplateContext};
use crate::ui::output;
use anyhow::Context;
use std::path::{Path, PathBuf};

// ─── InstallContext ───────────────────────────────────────────────────────────

pub struct InstallContext {
    pub tool_id: String,
    pub version: String,
    pub os: OperatingSystem,
    pub arch: Arch,
    pub bin_dir: PathBuf,
    pub tmp_dir: PathBuf,
    /// Reinstall from scratch: set by `dot install --force` (not by `dot upgrade
    /// --force`, which only overrides pins). Venv-based tools wipe their venv.
    pub clean: bool,
}

impl InstallContext {
    pub fn opt_dir(&self) -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("/root"))
            .join(".local/opt")
            .join(&self.tool_id)
    }

    fn tctx<'a>(&'a self, opt_dir_str: &'a str) -> TemplateContext<'a> {
        TemplateContext {
            version: &self.version,
            os: self.os,
            arch: self.arch,
            bin_dir: self.bin_dir.to_str().unwrap_or(""),
            opt_dir: opt_dir_str,
        }
    }
}

// ─── execute() dispatch ───────────────────────────────────────────────────────

pub fn execute(
    strategy: &crate::tool::InstallStrategy,
    ctx: &InstallContext,
) -> anyhow::Result<()> {
    use crate::tool::InstallStrategy;
    match strategy {
        InstallStrategy::GithubRelease(s) => execute_github_release(s, ctx),
        InstallStrategy::DirectBinary(s) => execute_direct_binary(s, ctx),
        InstallStrategy::HashicorpRelease(s) => execute_hashicorp(s, ctx),
        InstallStrategy::SystemPackage(s) => execute_system_package(s, ctx),
        InstallStrategy::PipVenv(s) => execute_pip_venv(s, ctx),
        InstallStrategy::Npm(s) => execute_npm(s, ctx),
        InstallStrategy::Tarball(s) => execute_tarball(s, ctx),
        InstallStrategy::ScriptInstaller(s) => execute_script_installer(s, ctx),
    }
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

pub fn install_binary(src: &Path, tool_id: &str, bin_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(bin_dir)
        .with_context(|| format!("create bin dir {}", bin_dir.display()))?;
    let dest = bin_dir.join(tool_id);
    let tmp_dest = bin_dir.join(format!("{tool_id}.new"));
    std::fs::copy(src, &tmp_dest)
        .with_context(|| format!("copy {} to {}", src.display(), tmp_dest.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&tmp_dest, perms)?;
    }
    std::fs::rename(&tmp_dest, &dest)?;
    Ok(())
}

fn verify_checksum(file_path: &Path, checksum_url: &str) -> anyhow::Result<()> {
    use sha2::{Digest, Sha256};
    let csum_body = crate::http::get(checksum_url)
        .with_context(|| format!("fetch checksum from {checksum_url}"))?;
    let first_space = csum_body
        .find(' ')
        .ok_or_else(|| anyhow::anyhow!("bad checksum format"))?;
    let expected = csum_body[..first_space].trim();
    if expected.len() != 64 {
        anyhow::bail!("bad checksum format: expected 64 hex chars");
    }
    let data = std::fs::read(file_path).with_context(|| format!("read {}", file_path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&data);
    let actual = hex::encode(hasher.finalize());
    if actual != expected {
        anyhow::bail!("checksum mismatch: expected {expected}, got {actual}");
    }
    Ok(())
}

fn extract_archive(archive_path: &Path, dest_dir: &Path, strip: u32) -> anyhow::Result<()> {
    let p = archive_path.to_str().unwrap_or("");
    if crate::archive::is_tar_gz(archive_path) {
        crate::archive::extract_tar_gz(archive_path, dest_dir, strip)?;
    } else if crate::archive::is_tar_xz(archive_path) {
        crate::archive::extract_tar_xz(archive_path, dest_dir, strip)?;
    } else if crate::archive::is_zip(archive_path) {
        crate::archive::extract_zip(archive_path, dest_dir)?;
    } else {
        anyhow::bail!("unrecognised archive format: {p}");
    }
    Ok(())
}

/// Create `bin_dir/<link_name>` as a relative symlink to a sibling binary
/// `bin_dir/<target_name>`. Used for tools that must appear under more than one
/// name on PATH, such as the kubectl plugin link `kubectl-oidc_login` -> `kubelogin`.
pub fn link_alias_in_bin(bin_dir: &Path, link_name: &str, target_name: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(bin_dir)?;
    let dst = bin_dir.join(link_name);
    let _ = std::fs::remove_file(&dst);
    #[cfg(unix)]
    std::os::unix::fs::symlink(target_name, &dst)
        .with_context(|| format!("symlink {} -> {target_name}", dst.display()))?;
    Ok(())
}

fn symlink_into_bin(src: &Path, bin_dir: &Path) -> anyhow::Result<()> {
    let name = src
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("symlink source has no filename: {}", src.display()))?;
    let dst = bin_dir.join(name);
    std::fs::create_dir_all(bin_dir)?;
    let _ = std::fs::remove_file(&dst);
    #[cfg(unix)]
    {
        // Ensure the target is executable - zips built without Unix attributes land as 0o644.
        if src.exists() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(src, std::fs::Permissions::from_mode(0o755));
        }
        std::os::unix::fs::symlink(src, &dst)
            .with_context(|| format!("symlink {} -> {}", src.display(), dst.display()))?;
    }
    Ok(())
}

// ─── Strategy impls ───────────────────────────────────────────────────────────

fn execute_github_release(
    s: &crate::tool::GithubReleaseStrategy,
    ctx: &InstallContext,
) -> anyhow::Result<()> {
    let opt_dir_buf = ctx.opt_dir();
    let opt_dir_str = opt_dir_buf.to_str().unwrap_or("").to_string();
    let tctx = ctx.tctx(&opt_dir_str);

    let url = render(&s.url_template, &tctx)?;
    let filename = Path::new(&url)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&ctx.tool_id)
        .to_string();
    let archive_path = ctx.tmp_dir.join(&filename);

    output::print_step_start("Downloading", &filename);
    crate::ui::progress::download(&url, &archive_path)?;

    if let Some(ref tmpl) = s.checksum_url_template {
        let csum_url = render(tmpl, &tctx)?;
        if let Err(e) = verify_checksum(&archive_path, &csum_url) {
            output::print_checksum_warning(&e.to_string());
        }
    }

    let extract_dir = ctx.tmp_dir.join("extract");
    output::print_step_start("Extracting", &filename);
    extract_archive(&archive_path, &extract_dir, 0)?;

    let bin_subpath = render(&s.binary_in_archive, &tctx)?;
    let src_bin = extract_dir.join(&bin_subpath);
    install_binary(&src_bin, &ctx.tool_id, &ctx.bin_dir)?;

    for link_name in &s.extra_symlinks {
        link_alias_in_bin(&ctx.bin_dir, link_name, &ctx.tool_id)?;
    }
    Ok(())
}

fn execute_direct_binary(
    s: &crate::tool::DirectBinaryStrategy,
    ctx: &InstallContext,
) -> anyhow::Result<()> {
    let opt_dir_buf = ctx.opt_dir();
    let opt_dir_str = opt_dir_buf.to_str().unwrap_or("").to_string();
    let tctx = ctx.tctx(&opt_dir_str);

    let url = render(&s.url_template, &tctx)?;
    let filename = ctx.tool_id.clone();
    let tmp_bin = ctx.tmp_dir.join(&filename);

    output::print_step_start("Downloading", &filename);
    crate::ui::progress::download(&url, &tmp_bin)?;
    install_binary(&tmp_bin, &ctx.tool_id, &ctx.bin_dir)?;
    Ok(())
}

fn execute_hashicorp(
    s: &crate::tool::HashicorpReleaseStrategy,
    ctx: &InstallContext,
) -> anyhow::Result<()> {
    let url = format!(
        "https://releases.hashicorp.com/{0}/{1}/{0}_{1}_{2}_{3}.zip",
        s.product,
        ctx.version,
        ctx.os.name(),
        ctx.arch.go_name()
    );
    let archive_name = format!("{}.zip", s.product);
    let archive_path = ctx.tmp_dir.join(&archive_name);

    output::print_step_start("Downloading", &archive_name);
    crate::ui::progress::download(&url, &archive_path)?;

    let extract_dir = ctx.tmp_dir.join("extract");
    output::print_step_start("Extracting", &archive_name);
    crate::archive::extract_zip(&archive_path, &extract_dir)?;

    let src_bin = extract_dir.join(&s.product);
    install_binary(&src_bin, &ctx.tool_id, &ctx.bin_dir)?;
    Ok(())
}

fn execute_system_package(
    s: &crate::tool::SystemPackageStrategy,
    ctx: &InstallContext,
) -> anyhow::Result<()> {
    let _ = ctx;
    use crate::platform::PackageManager;
    let pm = PackageManager::detect();
    let pkg_name = s.package_for(pm).ok_or_else(|| {
        let pm_name = pm.command().unwrap_or("unknown");
        output::print_no_package_manager(pm_name);
        anyhow::anyhow!(crate::error::DotError::NoPackageForManager)
    })?;

    // For an already-installed package some managers (dnf5) need `upgrade`, as
    // `install` quietly does nothing and still exits 0.
    let base_args = match pm.upgrade_args() {
        Some(upgrade) if pm.installed_version(pkg_name).is_some() => upgrade,
        _ => pm.install_args(),
    };
    let mut args: Vec<&str> = base_args.to_vec();
    args.push(pkg_name);

    let cmd_name = pm.command().unwrap_or("unknown");
    output::print_running_cmd(cmd_name, pkg_name);

    let status = std::process::Command::new(args[0])
        .args(&args[1..])
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status()
        .with_context(|| format!("spawn {cmd_name}"))?;

    if !status.success() {
        output::print_detail("Package install failed");
        anyhow::bail!(crate::error::DotError::PackageInstallFailed);
    }
    Ok(())
}

fn python3_install_hint() -> &'static str {
    use crate::platform::PackageManager;
    match PackageManager::detect() {
        PackageManager::Apt => "sudo apt install python3 python3-venv",
        PackageManager::Dnf | PackageManager::Yum => "sudo dnf install python3",
        PackageManager::Pacman => "sudo pacman -S python",
        PackageManager::Apk => "sudo apk add python3",
        PackageManager::Brew => "brew install python3",
        _ => "install python3 from https://python.org",
    }
}

fn python_devel_hint() -> &'static str {
    use crate::platform::PackageManager;
    match PackageManager::detect() {
        PackageManager::Apt => "sudo apt install python3-dev build-essential",
        PackageManager::Dnf | PackageManager::Yum => "sudo dnf install python3-devel gcc",
        PackageManager::Pacman => "sudo pacman -S base-devel",
        PackageManager::Apk => "sudo apk add python3-dev build-base",
        PackageManager::Zypper => "sudo zypper install python3-devel gcc",
        PackageManager::Brew => "xcode-select --install",
        _ => "install the Python development headers and a C compiler",
    }
}

/// `major.minor` from a venv's `pyvenv.cfg` (`version = 3.14.2`).
fn venv_cfg_python(cfg: &str) -> Option<String> {
    let v = cfg.lines().find_map(|l| {
        l.strip_prefix("version")
            .and_then(|r| r.trim_start().strip_prefix('='))
    })?;
    let mut parts = v.trim().split('.');
    Some(format!("{}.{}", parts.next()?, parts.next()?))
}

/// True if `site_packages` holds an installed distribution of `package`.
fn has_dist(site_packages: &Path, package: &str) -> bool {
    // dist-info directories use the normalised name: lowercase, `-`/`.` as `_`.
    let prefix = format!("{}-", package.to_lowercase().replace(['-', '.'], "_"));
    std::fs::read_dir(site_packages)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            let name = e
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .replace(['-', '.'], "_");
            e.file_name().to_string_lossy().ends_with(".dist-info")
                && name.starts_with(&prefix.replace('-', "_"))
        })
}

/// `major.minor` of a Python interpreter (a command on PATH or a path).
fn python_version_of(python: impl AsRef<std::ffi::OsStr>) -> Option<String> {
    let out = std::process::Command::new(python)
        .args(["-c", "import sys; print('%d.%d' % sys.version_info[:2])"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// A Python interpreter that can host a tool's venv.
#[derive(Debug, Clone, PartialEq)]
struct PyInterp {
    cmd: String,
    version: String,
}

/// Oldest and newest `python3.X` looked for besides `python3`.
const PY_MINOR_RANGE: std::ops::RangeInclusive<u32> = 9..=20;

/// Interpreters to build a venv with, best first: the `python3` on PATH, then the
/// other `python3.X` that are installed, newest first. A new CPython often ships
/// before the native packages a tool pins have wheels for it (oci-cli pins
/// crc32c and python-pkcs11 releases with no cp315 wheels), and an older
/// interpreter installs those from wheels with no compiler.
fn python_candidates() -> Vec<PyInterp> {
    let mut out: Vec<PyInterp> = Vec::new();
    if crate::util::find_in_path("python3").is_some() {
        if let Some(version) = python_version_of("python3") {
            out.push(PyInterp {
                cmd: "python3".into(),
                version,
            });
        }
    }
    for minor in PY_MINOR_RANGE.rev() {
        let cmd = format!("python3.{minor}");
        if out.iter().any(|p| p.version == format!("3.{minor}"))
            || crate::util::find_in_path(&cmd).is_none()
        {
            continue;
        }
        if let Some(version) = python_version_of(&cmd) {
            out.push(PyInterp { cmd, version });
        }
    }
    out
}

/// True when an existing venv can be upgraded in place: its own interpreter still
/// runs and is the version the venv was built for, and the tool's package is
/// installed for that version. After an OS upgrade swaps `python3` the venv's
/// interpreter changes under it and its packages become invisible, so it has to
/// be rebuilt instead.
fn venv_usable(install_dir: &Path, package: &str) -> bool {
    let Ok(cfg) = std::fs::read_to_string(install_dir.join("pyvenv.cfg")) else {
        return false;
    };
    let Some(built_for) = venv_cfg_python(&cfg) else {
        return false;
    };
    python_version_of(install_dir.join("bin/python")).as_deref() == Some(built_for.as_str())
        && has_dist(
            &install_dir.join(format!("lib/python{built_for}/site-packages")),
            package,
        )
}

/// The few lines of pip output that explain a failure: error lines, de-duplicated,
/// or the last lines when none look like errors.
fn summarize_pip_failure(text: &str) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        let lower = line.to_lowercase();
        let interesting = lower.contains("fatal error")
            || lower.starts_with("error:")
            || lower.starts_with("error ")
            || lower.contains("failed to build")
            || lower.contains("no matching distribution")
            || lower.contains("could not find a version");
        if interesting && !errors.iter().any(|e| e == line) {
            errors.push(line.to_string());
        }
    }
    if errors.is_empty() {
        let tail: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        return tail[tail.len().saturating_sub(8)..]
            .iter()
            .map(|l| l.to_string())
            .collect();
    }
    errors.truncate(8);
    errors
}

/// Save the full pip output under the user's cache dir so it can be inspected.
fn write_pip_log(tool_id: &str, text: &str) -> Option<PathBuf> {
    let dir = dirs::cache_dir()?.join("dot");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{tool_id}-pip.log"));
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// Delete a venv so it can be rebuilt. Refuses anything that is not a venv (no
/// `pyvenv.cfg`), so a wrong `install_dir_rel` can never wipe an arbitrary directory.
fn wipe_venv(install_dir: &Path) -> anyhow::Result<()> {
    if install_dir.join("pyvenv.cfg").is_file() {
        std::fs::remove_dir_all(install_dir)
            .with_context(|| format!("remove venv {}", install_dir.display()))?;
    }
    Ok(())
}

/// Where the previous venv is kept while a new one is built at the real path.
/// Venvs cannot be moved (script shebangs hold their absolute path), so the new
/// one is built in place and the old one moved aside, then restored on failure.
fn venv_backup_path(install_dir: &Path) -> PathBuf {
    let name = install_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "venv".into());
    install_dir.with_file_name(format!("{name}.dot-old"))
}

/// Recover from a run that was interrupted mid-rebuild: put the previous venv back
/// unless the one at the real path works.
fn recover_venv_backup(install_dir: &Path, package: &str) -> anyhow::Result<()> {
    let backup = venv_backup_path(install_dir);
    if !backup.exists() {
        return Ok(());
    }
    if venv_usable(install_dir, package) {
        wipe_venv(&backup)
    } else {
        wipe_venv(install_dir)?;
        if !install_dir.exists() {
            std::fs::rename(&backup, install_dir)
                .with_context(|| format!("restore {}", backup.display()))?;
        }
        Ok(())
    }
}

struct PipRun {
    ok: bool,
    log: String,
}

fn pip_install(install_dir: &Path, package: &str, binary_only: bool) -> anyhow::Result<PipRun> {
    let mut args = vec![
        "install",
        "--upgrade",
        "--disable-pip-version-check",
        "--no-input",
    ];
    if binary_only {
        args.push("--only-binary=:all:");
    }
    args.push(package);
    // Capture pip's output: it can run to hundreds of lines (compiler invocations,
    // build logs) that bury the actual error. Show a short summary on failure and
    // keep the full log on disk.
    let out = std::process::Command::new(install_dir.join("bin/pip"))
        .args(&args)
        .stdin(std::process::Stdio::null())
        .output()
        .context("spawn pip install")?;
    Ok(PipRun {
        ok: out.status.success(),
        log: format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    })
}

/// The entry points the tool must have once pip is done.
fn venv_binaries(s: &crate::tool::PipVenvStrategy) -> impl Iterator<Item = &String> {
    std::iter::once(&s.binary_name).chain(&s.extra_binaries)
}

fn missing_venv_binaries(s: &crate::tool::PipVenvStrategy, install_dir: &Path) -> Vec<String> {
    venv_binaries(s)
        .filter(|b| !install_dir.join("bin").join(b).is_file())
        .cloned()
        .collect()
}

fn link_venv_binaries(
    s: &crate::tool::PipVenvStrategy,
    install_dir: &Path,
    bin_dir: &Path,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(bin_dir)?;
    for name in venv_binaries(s) {
        let src = install_dir.join("bin").join(name);
        let dst = bin_dir.join(name);
        let _ = std::fs::remove_file(&dst);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&src, &dst)?;
    }
    Ok(())
}

fn print_pip_failure(text: &str) {
    for line in summarize_pip_failure(text) {
        output::print_detail(&format!("  {line}"));
    }
}

fn build_failed(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("failed to build")
        || lower.contains("failed building wheel")
        || lower.contains("fatal error")
}

fn execute_pip_venv(s: &crate::tool::PipVenvStrategy, ctx: &InstallContext) -> anyhow::Result<()> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/root"));
    let install_dir = if s.install_dir_rel.starts_with("~/") {
        home.join(&s.install_dir_rel[2..])
    } else {
        PathBuf::from(&s.install_dir_rel)
    };

    let candidates = python_candidates();
    if candidates.is_empty() {
        output::print_detail(&format!("python3 is required: {}", python3_install_hint()));
        anyhow::bail!(crate::error::DotError::PythonNotFound);
    }

    recover_venv_backup(&install_dir, &s.package)?;

    // Upgrade a working venv in place. pip builds everything before it removes
    // anything, so a failure here leaves the installed version as it was.
    if !ctx.clean && venv_usable(&install_dir, &s.package) {
        output::print_step_start("pip install", &s.package);
        let run = pip_install(&install_dir, &s.package, false)?;
        if run.ok && missing_venv_binaries(s, &install_dir).is_empty() {
            return link_venv_binaries(s, &install_dir, &ctx.bin_dir);
        }
        output::print_detail("upgrading the venv in place failed: rebuilding it");
    } else if install_dir.join("pyvenv.cfg").is_file() {
        output::print_detail(if ctx.clean {
            "--force: rebuilding the venv from scratch"
        } else {
            "venv is not usable (built for another Python, or incomplete): rebuilding it"
        });
    }

    rebuild_venv(s, ctx, &install_dir, &candidates)?;
    link_venv_binaries(s, &install_dir, &ctx.bin_dir)
}

/// Build a fresh venv at `install_dir`, keeping the previous one aside until the
/// new one works. Wheels only first, on every interpreter (no compiler needed),
/// then source builds. On failure the previous venv is put back untouched.
fn rebuild_venv(
    s: &crate::tool::PipVenvStrategy,
    ctx: &InstallContext,
    install_dir: &Path,
    candidates: &[PyInterp],
) -> anyhow::Result<()> {
    let backup = venv_backup_path(install_dir);
    if install_dir.exists() {
        wipe_venv(&backup)?;
        if backup.exists() {
            anyhow::bail!("{} is in the way: remove it and retry", backup.display());
        }
        std::fs::rename(install_dir, &backup)
            .with_context(|| format!("move {} aside", install_dir.display()))?;
    }
    let restore = || {
        let _ = std::fs::remove_dir_all(install_dir);
        if backup.exists() {
            if let Err(e) = std::fs::rename(&backup, install_dir) {
                output::print_detail(&format!(
                    "could not restore the previous venv from {}: {e}",
                    backup.display()
                ));
            }
        }
    };

    let system = &candidates[0];
    let attempts = candidates
        .iter()
        .map(|p| (p, true))
        .chain(candidates.iter().map(|p| (p, false)));
    let mut log = String::new();
    let mut summary: Option<String> = None;
    let mut any_venv = false;

    for (py, binary_only) in attempts {
        let how = if binary_only {
            "wheels only"
        } else {
            "building from source"
        };
        output::print_step_start(
            "Venv",
            &format!("{} ({}, {how})", install_dir.display(), py.cmd),
        );
        let venv_ok = std::process::Command::new(&py.cmd)
            .args(["-m", "venv", "--clear"])
            .arg(install_dir)
            .stdin(std::process::Stdio::null())
            .status()
            .is_ok_and(|st| st.success());
        if !venv_ok {
            log.push_str(&format!("==> {} -m venv failed\n\n", py.cmd));
            continue;
        }
        any_venv = true;

        output::print_step_start("pip install", &s.package);
        let run = match pip_install(install_dir, &s.package, binary_only) {
            Ok(r) => r,
            Err(e) => {
                restore();
                return Err(e);
            }
        };
        log.push_str(&format!(
            "==> {} ({}), {how}\n{}\n",
            py.cmd, py.version, run.log
        ));
        if !run.ok {
            // Keep the source-build failure on the default Python: it names the
            // package that has no wheel, which is the useful part.
            if !binary_only && (summary.is_none() || py == system) {
                summary = Some(run.log);
            }
            continue;
        }

        let missing = missing_venv_binaries(s, install_dir);
        if !missing.is_empty() {
            restore();
            output::print_detail(&format!(
                "pip installed {} but it has no {} entry point",
                s.package,
                missing.join(", ")
            ));
            anyhow::bail!(crate::error::DotError::PipInstallFailed);
        }
        if py != system {
            output::print_detail(&format!(
                "using {} ({}): {} does not install on Python {} without building from source",
                py.cmd, py.version, s.package, system.version
            ));
        }
        if backup.exists() {
            wipe_venv(&backup)?;
        }
        return Ok(());
    }

    restore();
    if !any_venv {
        output::print_detail(&format!(
            "python3-venv is required: {}",
            python3_install_hint()
        ));
        anyhow::bail!(crate::error::DotError::VenvCreationFailed);
    }
    let tried: Vec<String> = candidates
        .iter()
        .map(|p| format!("{} ({})", p.cmd, p.version))
        .collect();
    output::print_detail(&format!("pip install failed with {}:", tried.join(", ")));
    print_pip_failure(summary.as_deref().unwrap_or(&log));
    if let Some(path) = write_pip_log(&ctx.tool_id, &log) {
        output::print_detail(&format!("full pip output: {}", path.display()));
    }
    if backup_restored(install_dir) {
        output::print_detail("the previous install was kept");
    }
    if summary.as_deref().is_some_and(build_failed) {
        output::print_detail(&format!(
            "a dependency has no prebuilt wheel for Python {} and needs a C compiler to build",
            system.version
        ));
        output::print_detail(&format!(
            "  either install an older Python ({}) and retry, dot picks it up",
            older_python_hint(&system.version)
        ));
        output::print_detail(&format!(
            "  or install the headers and a compiler: {}",
            python_devel_hint()
        ));
    }
    anyhow::bail!(crate::error::DotError::PipInstallFailed)
}

fn backup_restored(install_dir: &Path) -> bool {
    install_dir.join("pyvenv.cfg").is_file()
}

/// How to install the Python one minor release older than `version`.
fn older_python_hint(version: &str) -> String {
    use crate::platform::PackageManager;
    let older = version
        .split_once('.')
        .and_then(|(_, m)| m.parse::<u32>().ok())
        .map(|m| format!("3.{}", m.saturating_sub(1)))
        .unwrap_or_else(|| "3.x".into());
    match PackageManager::detect() {
        PackageManager::Dnf | PackageManager::Yum => format!("sudo dnf install python{older}"),
        PackageManager::Brew => format!("brew install python@{older}"),
        PackageManager::Apt => format!("sudo apt install python{older} python{older}-venv"),
        _ => format!("python{older}"),
    }
}

fn node_install_hint() -> &'static str {
    use crate::platform::PackageManager;
    match PackageManager::detect() {
        PackageManager::Apt => "sudo apt install nodejs npm",
        PackageManager::Dnf | PackageManager::Yum => "sudo dnf install nodejs npm",
        PackageManager::Pacman => "sudo pacman -S nodejs npm",
        PackageManager::Apk => "sudo apk add nodejs npm",
        PackageManager::Brew => "brew install node",
        _ => "install Node.js from https://nodejs.org",
    }
}

/// Major version from `node --version` output such as "v20.11.1".
fn node_major(version: &str) -> Option<u32> {
    version
        .trim()
        .trim_start_matches('v')
        .split('.')
        .next()?
        .parse()
        .ok()
}

fn execute_npm(s: &crate::tool::NpmStrategy, ctx: &InstallContext) -> anyhow::Result<()> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/root"));
    let install_dir = if s.install_dir_rel.starts_with("~/") {
        home.join(&s.install_dir_rel[2..])
    } else {
        PathBuf::from(&s.install_dir_rel)
    };

    if crate::util::find_in_path("node").is_none() || crate::util::find_in_path("npm").is_none() {
        output::print_detail(&format!(
            "node and npm are required: {} (or: dot install node)",
            node_install_hint()
        ));
        anyhow::bail!(crate::error::DotError::NodeNotFound);
    }

    if let Some(required) = s.min_node_major {
        let out = std::process::Command::new("node")
            .arg("--version")
            .output()
            .context("run node --version")?;
        if !out.status.success() {
            output::print_detail("`node --version` failed: is node on PATH working?");
            anyhow::bail!(crate::error::DotError::NodeNotFound);
        }
        let found = String::from_utf8_lossy(&out.stdout).trim().to_string();
        // An unparseable version is let through: npm itself will still complain if
        // the package really cannot run.
        if node_major(&found).is_some_and(|m| m < required) {
            output::print_detail("upgrade with: dot install node --force");
            anyhow::bail!(crate::error::DotError::NodeTooOld {
                found: found.trim_start_matches('v').to_string(),
                required,
            });
        }
    }

    std::fs::create_dir_all(&install_dir)?;
    let spec = format!("{}@{}", s.package, ctx.version);
    output::print_step_start("npm install", &spec);
    let status = std::process::Command::new("npm")
        .args(["install", "--prefix"])
        .arg(&install_dir)
        .args(["--no-fund", "--no-audit", "--loglevel=error", &spec])
        .status()
        .context("spawn npm install")?;
    if !status.success() {
        anyhow::bail!(crate::error::DotError::NpmInstallFailed);
    }

    std::fs::create_dir_all(&ctx.bin_dir)?;
    let npm_bin = install_dir.join("node_modules/.bin");
    for name in std::iter::once(&s.binary_name).chain(s.extra_binaries.iter()) {
        let src = npm_bin.join(name);
        if !src.exists() {
            anyhow::bail!(
                "npm package {} did not provide the '{name}' binary",
                s.package
            );
        }
        let dst = ctx.bin_dir.join(name);
        let _ = std::fs::remove_file(&dst);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&src, &dst)?;
    }
    Ok(())
}

fn execute_tarball(s: &crate::tool::TarballStrategy, ctx: &InstallContext) -> anyhow::Result<()> {
    let opt_dir_buf = ctx.opt_dir();
    let opt_dir_str = opt_dir_buf.to_str().unwrap_or("").to_string();
    let tctx = ctx.tctx(&opt_dir_str);

    let url = render(&s.url_template, &tctx)?;
    let filename = Path::new(&url)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&ctx.tool_id)
        .to_string();
    let archive_path = ctx.tmp_dir.join(&filename);

    output::print_step_start("Downloading", &filename);
    crate::ui::progress::download(&url, &archive_path)?;

    // For sdk_dir installs, extract inside ~/.local/opt so rename is same-filesystem.
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/root"));
    let opt_parent = home.join(".local/opt");

    let extract_dir: PathBuf = if s.sdk_dir.is_some() {
        std::fs::create_dir_all(&opt_parent)?;
        let tmp = opt_parent.join(format!(".tmp-{}", ctx.tool_id));
        let _ = std::fs::remove_dir_all(&tmp);
        tmp
    } else {
        ctx.tmp_dir.join("extract")
    };

    output::print_step_start("Extracting", &filename);
    extract_archive(&archive_path, &extract_dir, s.strip_components)?;

    // Determine the working directory
    let effective_dir: PathBuf = if let Some(ref sd_tmpl) = s.sdk_dir {
        let sd = render(sd_tmpl, &tctx)?;
        let install_name = s.sdk_name.as_deref().unwrap_or(&sd);
        let sdk_path = opt_parent.join(install_name);
        // Remove previous install and rename extracted subdir into place
        let _ = std::fs::remove_dir_all(&sdk_path);
        let src = extract_dir.join(&sd);
        std::fs::rename(&src, &sdk_path)
            .with_context(|| format!("rename {} to {}", src.display(), sdk_path.display()))?;
        let _ = std::fs::remove_dir_all(&extract_dir);
        sdk_path
    } else {
        extract_dir.clone()
    };

    if let Some(ref script_rel) = s.install_script {
        let script_path = effective_dir.join(script_rel);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&script_path, perms)?;
        }
        let mut argv: Vec<String> = vec![script_path.to_str().unwrap_or("").to_string()];
        if let Some(ref args_tmpl) = s.install_script_args {
            for token in args_tmpl.split(' ') {
                if token.is_empty() {
                    continue;
                }
                let expanded = render(token, &tctx)?;
                argv.push(expanded);
            }
        }
        let status = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .status()
            .with_context(|| format!("run install script {}", script_path.display()))?;
        if !status.success() {
            anyhow::bail!(crate::error::DotError::InstallScriptFailed(
                status.code().unwrap_or(-1)
            ));
        }
    } else if let Some(ref rel) = s.binary_rel_path {
        let src = effective_dir.join(rel);
        install_binary(&src, &ctx.tool_id, &ctx.bin_dir)?;
    }

    for sym in &s.symlinks {
        let src = effective_dir.join(sym);
        symlink_into_bin(&src, &ctx.bin_dir)?;
    }
    Ok(())
}

fn execute_script_installer(
    s: &crate::tool::ScriptInstallerStrategy,
    ctx: &InstallContext,
) -> anyhow::Result<()> {
    let opt_dir_buf = ctx.opt_dir();
    let opt_dir_str = opt_dir_buf.to_str().unwrap_or("").to_string();
    let tctx = ctx.tctx(&opt_dir_str);

    let url = render(&s.url_template, &tctx)?;
    let installer_name = Path::new(&url)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("installer")
        .to_string();
    let installer_path = ctx.tmp_dir.join(&installer_name);

    output::print_step_start("Downloading", &installer_name);
    crate::ui::progress::download(&url, &installer_path)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&installer_path, perms)?;
    }

    // Build shell command: [KEY=VAL ...] installer args...
    let mut cmd_parts: Vec<String> = Vec::new();
    for ev in &s.env_vars {
        cmd_parts.push(render(ev, &tctx)?);
    }
    cmd_parts.push(installer_path.to_str().unwrap_or("").to_string());
    for arg in &s.args {
        cmd_parts.push(arg.clone());
    }
    let cmd_str = cmd_parts.join(" ");

    output::print_step_start("Running", &installer_name);
    let status = std::process::Command::new("sh")
        .args(["-c", &cmd_str])
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status()
        .context("spawn sh -c installer")?;
    if !status.success() {
        anyhow::bail!(crate::error::DotError::InstallerFailed);
    }

    for sym_tmpl in &s.symlinks {
        let src_str = render(sym_tmpl, &tctx)?;
        let src = PathBuf::from(&src_str);
        symlink_into_bin(&src, &ctx.bin_dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn summarize_pip_failure_picks_error_lines() {
        let text = "Collecting x\n  gcc -O3 -c foo.c\n      src/_c.c:28:10: fatal error: Python.h: No such file or directory\n      src/_c.c:28:10: fatal error: Python.h: No such file or directory\n  ERROR: Failed building wheel for crc32c\nFailed to build crc32c python-pkcs11\n";
        let got = summarize_pip_failure(text);
        assert_eq!(got.len(), 3);
        assert!(got[0].contains("Python.h"));
        assert!(got[1].starts_with("ERROR:"));
        assert!(got[2].starts_with("Failed to build"));
        // No recognisable error: fall back to the last lines.
        let got = summarize_pip_failure("a\nb\nc\n");
        assert_eq!(got, ["a", "b", "c"]);
    }

    #[test]
    fn wipe_venv_only_removes_real_venvs() {
        let tmp = TempDir::new().unwrap();
        let venv = tmp.path().join("venv");
        std::fs::create_dir_all(venv.join("lib")).unwrap();
        std::fs::write(venv.join("pyvenv.cfg"), "version = 3.15.2\n").unwrap();
        wipe_venv(&venv).unwrap();
        assert!(!venv.exists());

        let other = tmp.path().join("not-a-venv");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("precious.txt"), "x").unwrap();
        wipe_venv(&other).unwrap();
        assert!(other.join("precious.txt").exists());
        // Missing dir is fine.
        wipe_venv(&tmp.path().join("missing")).unwrap();
    }

    #[test]
    fn venv_cfg_python_reads_major_minor() {
        let cfg = "home = /usr/bin\ninclude-system-site-packages = false\nversion = 3.14.2\n";
        assert_eq!(venv_cfg_python(cfg).as_deref(), Some("3.14"));
        assert_eq!(venv_cfg_python("home = /usr/bin\n"), None);
    }

    /// A fake `python3.X` for `rebuild_venv`: `-m venv --clear DIR` lays out a venv
    /// whose `bin/pip` installs `mypkg` (creating `bin/mytool`) only when allowed:
    /// from wheels when `wheels`, from source when `source`.
    fn fake_python(dir: &Path, version: &str, wheels: bool, source: bool) -> PyInterp {
        use std::os::unix::fs::PermissionsExt;
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "-c" ]; then echo {version}; exit 0; fi
venv="$4"
rm -rf "$venv"; mkdir -p "$venv/bin"
echo "version = {version}.1" > "$venv/pyvenv.cfg"
printf '#!/bin/sh\necho {version}\n' > "$venv/bin/python"
cat > "$venv/bin/pip" <<'PIP'
#!/bin/sh
case "$*" in *only-binary*) ok={wheels} ;; *) ok={source} ;; esac
if [ "$ok" != true ]; then echo "ERROR: Failed to build crc32c"; exit 1; fi
d="$(dirname "$0")/.."
mkdir -p "$d/lib/python{version}/site-packages/mypkg-1.0.dist-info"
printf '#!/bin/sh\n' > "$d/bin/mytool"; chmod +x "$d/bin/mytool"
PIP
chmod +x "$venv/bin/python" "$venv/bin/pip"
"#
        );
        let path = dir.join(format!("python{version}"));
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        PyInterp {
            cmd: path.to_string_lossy().into_owned(),
            version: version.to_string(),
        }
    }

    fn fake_strategy() -> crate::tool::PipVenvStrategy {
        crate::tool::PipVenvStrategy {
            package: "mypkg".into(),
            install_dir_rel: String::new(),
            binary_name: "mytool".into(),
            extra_binaries: vec![],
        }
    }

    fn fake_ctx(tmp: &Path) -> InstallContext {
        InstallContext {
            tool_id: "dot-test-mytool".into(),
            version: "1.0".into(),
            os: OperatingSystem::current(),
            arch: Arch::current(),
            bin_dir: tmp.join("bin"),
            tmp_dir: tmp.join("tmp"),
            clean: false,
        }
    }

    /// An old venv, as dot built it, holding `marker` so tests can tell it apart.
    fn old_venv(dir: &Path) {
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("pyvenv.cfg"), "version = 3.14.2\n").unwrap();
        std::fs::write(dir.join("marker"), "old").unwrap();
    }

    #[test]
    fn venv_usable_needs_matching_python_and_package() {
        let tmp = TempDir::new().unwrap();
        let venv = tmp.path().join("v");
        assert!(!venv_usable(&venv, "mypkg"));
        let py = fake_python(tmp.path(), "3.14", true, true);
        std::process::Command::new(&py.cmd)
            .args(["-m", "venv", "--clear"])
            .arg(&venv)
            .status()
            .unwrap();
        // A fresh venv holds only pip: not usable yet.
        assert!(!venv_usable(&venv, "mypkg"));
        std::process::Command::new(venv.join("bin/pip"))
            .args(["install", "mypkg"])
            .status()
            .unwrap();
        assert!(venv_usable(&venv, "mypkg"));
        // The OS swapped the interpreter under the venv: no longer usable.
        std::fs::write(venv.join("pyvenv.cfg"), "version = 3.13.9\n").unwrap();
        assert!(!venv_usable(&venv, "mypkg"));
    }

    #[test]
    fn rebuild_falls_back_to_older_python_with_wheels() {
        let tmp = TempDir::new().unwrap();
        let venv = tmp.path().join("opt/mytool");
        old_venv(&venv);
        let candidates = vec![
            fake_python(tmp.path(), "3.15", false, false),
            fake_python(tmp.path(), "3.14", true, true),
        ];
        rebuild_venv(&fake_strategy(), &fake_ctx(tmp.path()), &venv, &candidates).unwrap();
        assert!(venv.join("bin/mytool").is_file());
        assert!(std::fs::read_to_string(venv.join("pyvenv.cfg"))
            .unwrap()
            .contains("3.14"));
        assert!(!venv_backup_path(&venv).exists());
    }

    #[test]
    fn rebuild_prefers_wheels_over_a_source_build() {
        let tmp = TempDir::new().unwrap();
        let venv = tmp.path().join("opt/mytool");
        // The default Python could build from source, but 3.14 has wheels: take those.
        let candidates = vec![
            fake_python(tmp.path(), "3.15", false, true),
            fake_python(tmp.path(), "3.14", true, true),
        ];
        rebuild_venv(&fake_strategy(), &fake_ctx(tmp.path()), &venv, &candidates).unwrap();
        assert!(std::fs::read_to_string(venv.join("pyvenv.cfg"))
            .unwrap()
            .contains("3.14"));
    }

    #[test]
    fn rebuild_failure_restores_the_previous_venv() {
        let tmp = TempDir::new().unwrap();
        let venv = tmp.path().join("opt/mytool");
        old_venv(&venv);
        let candidates = vec![fake_python(tmp.path(), "3.15", false, false)];
        let err = rebuild_venv(&fake_strategy(), &fake_ctx(tmp.path()), &venv, &candidates);
        assert!(err.is_err());
        assert_eq!(std::fs::read_to_string(venv.join("marker")).unwrap(), "old");
        assert!(!venv_backup_path(&venv).exists());
        if let Some(log) = dirs::cache_dir().map(|d| d.join("dot/dot-test-mytool-pip.log")) {
            let _ = std::fs::remove_file(log);
        }
    }

    #[test]
    fn rebuild_failure_on_fresh_install_leaves_nothing() {
        let tmp = TempDir::new().unwrap();
        let venv = tmp.path().join("opt/mytool");
        let candidates = vec![fake_python(tmp.path(), "3.15", false, false)];
        assert!(rebuild_venv(&fake_strategy(), &fake_ctx(tmp.path()), &venv, &candidates).is_err());
        assert!(!venv.exists());
        if let Some(log) = dirs::cache_dir().map(|d| d.join("dot/dot-test-mytool-pip.log")) {
            let _ = std::fs::remove_file(log);
        }
    }

    #[test]
    fn recover_puts_back_a_backup_left_by_an_interrupted_rebuild() {
        let tmp = TempDir::new().unwrap();
        let venv = tmp.path().join("opt/mytool");
        old_venv(&venv_backup_path(&venv));
        // Half-built venv at the real path.
        std::fs::create_dir_all(venv.join("bin")).unwrap();
        std::fs::write(venv.join("pyvenv.cfg"), "version = 3.15.2\n").unwrap();
        recover_venv_backup(&venv, "mypkg").unwrap();
        assert_eq!(std::fs::read_to_string(venv.join("marker")).unwrap(), "old");
        assert!(!venv_backup_path(&venv).exists());
    }

    #[test]
    fn venv_backup_path_is_a_sibling() {
        let p = venv_backup_path(Path::new("/home/u/.local/opt/oci-cli"));
        assert_eq!(p, Path::new("/home/u/.local/opt/oci-cli.dot-old"));
    }

    #[test]
    fn node_major_parses_versions() {
        assert_eq!(super::node_major("v20.11.1\n"), Some(20));
        assert_eq!(super::node_major("18.0.0"), Some(18));
        assert_eq!(super::node_major("garbage"), None);
    }

    #[cfg(unix)]
    #[test]
    fn link_alias_creates_relative_symlink() {
        let tmp = TempDir::new().unwrap();
        let bin = tmp.path();
        std::fs::write(bin.join("kubelogin"), b"#!/bin/sh\n").unwrap();

        link_alias_in_bin(bin, "kubectl-oidc_login", "kubelogin").unwrap();

        let link = bin.join("kubectl-oidc_login");
        let target = std::fs::read_link(&link).unwrap();
        assert_eq!(target, Path::new("kubelogin"));
        assert!(link.exists(), "link should resolve to the sibling binary");
    }

    #[cfg(unix)]
    #[test]
    fn link_alias_replaces_stale_symlink() {
        let tmp = TempDir::new().unwrap();
        let bin = tmp.path();
        std::fs::write(bin.join("kubelogin"), b"#!/bin/sh\n").unwrap();
        std::os::unix::fs::symlink("gone", bin.join("kubectl-oidc_login")).unwrap();

        link_alias_in_bin(bin, "kubectl-oidc_login", "kubelogin").unwrap();

        assert_eq!(
            std::fs::read_link(bin.join("kubectl-oidc_login")).unwrap(),
            Path::new("kubelogin")
        );
    }
}
