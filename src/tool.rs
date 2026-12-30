use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ─── Method name constants (serialized into state.json) ───────────────────────

pub const METHOD_GITHUB_RELEASE: &str = "github_release";
pub const METHOD_DIRECT_BINARY: &str = "direct_binary";
pub const METHOD_HASHICORP: &str = "hashicorp_release";
pub const METHOD_SYSTEM_PACKAGE: &str = "system_package";
pub const METHOD_PIP_VENV: &str = "pip_venv";
pub const METHOD_NPM: &str = "npm";
pub const METHOD_TARBALL: &str = "tarball";
pub const METHOD_SCRIPT_INSTALLER: &str = "script_installer";

// ─── Groups ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    K8s,
    Cloud,
    Iac,
    Containers,
    Utils,
    Terminal,
    Cm,
    Security,
    Dev,
    Ai,
}

impl Group {
    pub fn name(&self) -> &'static str {
        match self {
            Group::K8s => "k8s",
            Group::Cloud => "cloud",
            Group::Iac => "iac",
            Group::Containers => "containers",
            Group::Utils => "utils",
            Group::Terminal => "terminal",
            Group::Cm => "cm",
            Group::Security => "security",
            Group::Dev => "dev",
            Group::Ai => "ai",
        }
    }
}

// ─── Version sources ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GithubSourceParams {
    pub repo: String,
    #[serde(default)]
    pub filter: Option<String>,
    #[serde(default)]
    pub strip_prefix: Option<String>,
    #[serde(default)]
    pub require_asset: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GitlabSourceParams {
    /// Project path on gitlab.com, e.g. `gitlab-org/cli`.
    pub project: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HashicorpSourceParams {
    pub product: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PypiSourceParams {
    pub package: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NpmSourceParams {
    pub package: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StaticSourceParams {
    pub version: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VersionSource {
    GithubRelease(GithubSourceParams),
    GithubTags(GithubSourceParams),
    GitlabRelease(GitlabSourceParams),
    Hashicorp(HashicorpSourceParams),
    K8sStableTxt,
    Pypi(PypiSourceParams),
    Npm(NpmSourceParams),
    Static(StaticSourceParams),
    GcloudSdk,
    Ziglang,
    GoDl,
    NodeLts,
    RustStable,
}

// ─── Version source API endpoints ────────────────────────────────────────────

const GITHUB_API_RELEASES: &str = "https://api.github.com/repos/{}/releases";
const GITHUB_API_TAGS: &str = "https://api.github.com/repos/{}/tags";
const GITLAB_API_RELEASES: &str = "https://gitlab.com/api/v4/projects/{}/releases?per_page=20";
const HASHICORP_LATEST: &str = "https://api.releases.hashicorp.com/v1/releases/{}/latest";
const K8S_STABLE_TXT: &str = "https://dl.k8s.io/release/stable.txt";
const PYPI_JSON: &str = "https://pypi.org/pypi/{}/json";
const NPM_LATEST: &str = "https://registry.npmjs.org/{}/latest";
const GCLOUD_COMPONENTS: &str =
    "https://dl.google.com/dl/cloudsdk/channels/rapid/components-2.json";
const ZIGLANG_INDEX: &str = "https://ziglang.org/download/index.json";
const NODE_INDEX: &str = "https://nodejs.org/dist/index.json";
const GO_DOWNLOADS: &str = "https://go.dev/dl/?mode=json";
const RUST_STABLE_CHANNEL: &str = "https://static.rust-lang.org/dist/channel-rust-stable.toml";

impl VersionSource {
    pub fn resolve(&self) -> Result<String, crate::error::DotError> {
        use crate::error::DotError;
        use crate::http;

        match self {
            VersionSource::Static(p) => Ok(p.version.clone()),

            VersionSource::GithubRelease(p) => {
                let url = GITHUB_API_RELEASES.replace("{}", &p.repo);
                let body = http::get(&url).map_err(|_| DotError::VersionFetchFailed)?;
                resolve_github_release(&body, p)
            }

            VersionSource::GithubTags(p) => {
                let url = GITHUB_API_TAGS.replace("{}", &p.repo);
                let body = http::get(&url).map_err(|_| DotError::VersionFetchFailed)?;
                resolve_github_tags(&body, p)
            }

            VersionSource::GitlabRelease(p) => {
                // The project path goes into the URL as one segment: `a/b` -> `a%2Fb`.
                let url = GITLAB_API_RELEASES.replace("{}", &p.project.replace('/', "%2F"));
                let body = http::get(&url).map_err(|_| DotError::VersionFetchFailed)?;
                resolve_gitlab_release(&body)
            }

            VersionSource::Hashicorp(p) => {
                let url = HASHICORP_LATEST.replace("{}", &p.product);
                let body = http::get(&url).map_err(|_| DotError::VersionFetchFailed)?;
                resolve_hashicorp_release(&body)
            }

            VersionSource::K8sStableTxt => {
                let body = http::get(K8S_STABLE_TXT).map_err(|_| DotError::VersionFetchFailed)?;
                let trimmed = body.trim();
                let ver = trimmed.strip_prefix('v').unwrap_or(trimmed);
                Ok(ver.to_string())
            }

            VersionSource::Pypi(p) => {
                let url = PYPI_JSON.replace("{}", &p.package);
                let body = http::get(&url).map_err(|_| DotError::VersionFetchFailed)?;
                #[derive(serde::Deserialize)]
                struct Info {
                    #[serde(default)]
                    version: String,
                }
                #[derive(serde::Deserialize)]
                struct Resp {
                    info: Info,
                }
                let r: Resp =
                    serde_json::from_str(&body).map_err(|_| DotError::VersionParseFailed)?;
                if r.info.version.is_empty() {
                    return Err(DotError::VersionNotFound);
                }
                Ok(r.info.version)
            }

            VersionSource::Npm(p) => {
                let url = NPM_LATEST.replace("{}", &p.package);
                let body = http::get(&url).map_err(|_| DotError::VersionFetchFailed)?;
                #[derive(serde::Deserialize)]
                struct Resp {
                    #[serde(default)]
                    version: String,
                }
                let r: Resp =
                    serde_json::from_str(&body).map_err(|_| DotError::VersionParseFailed)?;
                if r.version.is_empty() {
                    return Err(DotError::VersionNotFound);
                }
                Ok(r.version)
            }

            VersionSource::GcloudSdk => {
                let body =
                    http::get(GCLOUD_COMPONENTS).map_err(|_| DotError::VersionFetchFailed)?;
                #[derive(serde::Deserialize)]
                struct Resp {
                    #[serde(default)]
                    version: String,
                }
                let r: Resp =
                    serde_json::from_str(&body).map_err(|_| DotError::VersionParseFailed)?;
                if r.version.is_empty() {
                    return Err(DotError::VersionNotFound);
                }
                Ok(r.version)
            }

            VersionSource::Ziglang => {
                let body = http::get(ZIGLANG_INDEX).map_err(|_| DotError::VersionFetchFailed)?;
                let map: serde_json::Map<String, serde_json::Value> =
                    serde_json::from_str(&body).map_err(|_| DotError::VersionParseFailed)?;
                // Pick the highest semver key (map may be BTreeMap-sorted, so don't rely on order)
                let best = map
                    .keys()
                    .filter(|k| k.as_str() != "master")
                    .max_by(|a, b| semver_cmp(a, b));
                best.cloned().ok_or(DotError::VersionNotFound)
            }

            VersionSource::GoDl => {
                let body = http::get(GO_DOWNLOADS).map_err(|_| DotError::VersionFetchFailed)?;
                #[derive(serde::Deserialize)]
                struct Entry {
                    #[serde(default)]
                    version: String,
                    #[serde(default)]
                    stable: bool,
                }
                let entries: Vec<Entry> =
                    serde_json::from_str(&body).map_err(|_| DotError::VersionParseFailed)?;
                for e in entries {
                    if !e.stable {
                        continue;
                    }
                    let ver = e
                        .version
                        .strip_prefix("go")
                        .unwrap_or(&e.version)
                        .to_string();
                    return Ok(ver);
                }
                Err(DotError::VersionNotFound)
            }

            VersionSource::NodeLts => {
                let body = http::get(NODE_INDEX).map_err(|_| DotError::VersionFetchFailed)?;
                #[derive(serde::Deserialize)]
                struct Entry {
                    #[serde(default)]
                    version: String,
                    // `false` for non-LTS releases, the codename string for LTS ones.
                    #[serde(default)]
                    lts: serde_json::Value,
                }
                let entries: Vec<Entry> =
                    serde_json::from_str(&body).map_err(|_| DotError::VersionParseFailed)?;
                entries
                    .into_iter()
                    .find(|e| e.lts.is_string())
                    .map(|e| e.version.trim_start_matches('v').to_string())
                    .ok_or(DotError::VersionNotFound)
            }

            VersionSource::RustStable => {
                let body =
                    http::get(RUST_STABLE_CHANNEL).map_err(|_| DotError::VersionFetchFailed)?;
                // Find [pkg.rust] section, parse the version = "..." line within it
                let pkg_marker = "[pkg.rust]\n";
                let ver_marker = "version = \"";
                let pkg_start = body.find(pkg_marker).ok_or(DotError::VersionParseFailed)?;
                let in_section = &body[pkg_start + pkg_marker.len()..];
                let ver_pos = in_section
                    .find(ver_marker)
                    .ok_or(DotError::VersionParseFailed)?;
                let after_quote = &in_section[ver_pos + ver_marker.len()..];
                let ver_len = after_quote
                    .find([' ', '"'])
                    .ok_or(DotError::VersionParseFailed)?;
                if ver_len == 0 {
                    return Err(DotError::VersionParseFailed);
                }
                Ok(after_quote[..ver_len].to_string())
            }
        }
    }
}

/// Version from the HashiCorp releases API `/latest` response, which already
/// leaves out prereleases.
fn resolve_hashicorp_release(body: &str) -> Result<String, crate::error::DotError> {
    use crate::error::DotError;
    #[derive(serde::Deserialize)]
    struct Release {
        #[serde(default)]
        version: String,
    }
    let r: Release = serde_json::from_str(body).map_err(|_| DotError::VersionParseFailed)?;
    if r.version.is_empty() {
        return Err(DotError::VersionNotFound);
    }
    Ok(r.version)
}

/// Newest released version from a GitLab `/releases` listing (newest first).
/// Releases flagged `upcoming_release` (scheduled for a future date) are skipped.
fn resolve_gitlab_release(body: &str) -> Result<String, crate::error::DotError> {
    use crate::error::DotError;
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
        #[serde(default)]
        upcoming_release: bool,
    }
    let releases: Vec<Release> =
        serde_json::from_str(body).map_err(|_| DotError::VersionParseFailed)?;
    releases
        .into_iter()
        .find(|r| !r.upcoming_release && !r.tag_name.is_empty())
        .map(|r| crate::template::tag_to_version(&r.tag_name, None).to_string())
        .ok_or(DotError::VersionNotFound)
}

fn resolve_github_release(
    body: &str,
    p: &GithubSourceParams,
) -> Result<String, crate::error::DotError> {
    use crate::error::DotError;
    use crate::template::tag_to_version;

    #[derive(serde::Deserialize)]
    struct Asset {
        name: String,
    }
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
        #[serde(default)]
        prerelease: bool,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        assets: Vec<Asset>,
    }

    let releases: Vec<Release> =
        serde_json::from_str(body).map_err(|_| DotError::VersionParseFailed)?;
    let candidates: Vec<&str> = releases
        .iter()
        .filter(|rel| !rel.prerelease && !rel.draft)
        .filter(|rel| {
            p.filter
                .as_deref()
                .is_none_or(|prefix| rel.tag_name.starts_with(prefix))
        })
        .filter(|rel| {
            p.require_asset
                .as_deref()
                .is_none_or(|req| rel.assets.iter().any(|a| a.name.contains(req)))
        })
        .map(|rel| tag_to_version(&rel.tag_name, p.strip_prefix.as_deref()))
        .collect();

    // GitHub lists releases newest first by date, but a project may publish a
    // patch for an older line after a newer release (velero 1.18.5 after
    // 1.19.0), or release other components from the same repo
    // (`process-daemon-v0.6.1` in opencode). So take the highest version, and
    // skip tags that don't start with a number. Ties go to the newer release.
    candidates
        .iter()
        .enumerate()
        .filter_map(|(i, v)| numeric_key(v).map(|k| (k, std::cmp::Reverse(i), *v)))
        .max()
        .map(|(_, _, v)| v)
        .or_else(|| candidates.first().copied())
        .map(str::to_string)
        .ok_or(DotError::VersionNotFound)
}

/// Leading dotted-number part of a version as integers: `1.19.0` -> [1, 19, 0],
/// `2.0.0-rc1` -> [2, 0, 0]. `None` if it doesn't start with a digit.
fn numeric_key(v: &str) -> Option<Vec<u64>> {
    let head: &str = v
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()
        .unwrap_or("");
    let parts: Vec<u64> = head.split('.').map_while(|p| p.parse().ok()).collect();
    (!parts.is_empty()).then_some(parts)
}

fn resolve_github_tags(
    body: &str,
    p: &GithubSourceParams,
) -> Result<String, crate::error::DotError> {
    use crate::error::DotError;
    use crate::template::tag_to_version;

    #[derive(serde::Deserialize)]
    struct Tag {
        name: String,
    }

    let tags: Vec<Tag> = serde_json::from_str(body).map_err(|_| DotError::VersionParseFailed)?;
    for tag in tags {
        if let Some(ref prefix) = p.filter {
            if !tag.name.starts_with(prefix.as_str()) {
                continue;
            }
        }
        let ver = tag_to_version(&tag.name, p.strip_prefix.as_deref());
        return Ok(ver.to_string());
    }
    Err(DotError::VersionNotFound)
}

// ─── Install strategies ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GithubReleaseStrategy {
    pub url_template: String,
    #[serde(default)]
    pub binary_in_archive: String,
    #[serde(default)]
    pub checksum_url_template: Option<String>,
    /// Extra names to symlink to the installed binary in the bin dir. Used for
    /// tools that must be visible under more than one name on PATH, e.g. the
    /// kubectl plugin link `kubectl-oidc_login` -> `kubelogin`.
    #[serde(default)]
    pub extra_symlinks: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DirectBinaryStrategy {
    pub url_template: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HashicorpReleaseStrategy {
    pub product: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SystemPackageStrategy {
    #[serde(default)]
    pub pacman: Option<String>,
    #[serde(default)]
    pub apt: Option<String>,
    #[serde(default)]
    pub dnf: Option<String>,
    #[serde(default)]
    pub yum: Option<String>,
    #[serde(default)]
    pub zypper: Option<String>,
    #[serde(default)]
    pub apk: Option<String>,
    #[serde(default)]
    pub brew: Option<String>,
    #[serde(default)]
    pub flatpak: Option<String>,
    #[serde(default)]
    pub snap: Option<String>,
}

impl SystemPackageStrategy {
    pub fn package_for(&self, pm: crate::platform::PackageManager) -> Option<&str> {
        use crate::platform::PackageManager;
        match pm {
            PackageManager::Pacman => self.pacman.as_deref(),
            PackageManager::Apt => self.apt.as_deref(),
            PackageManager::Dnf => self.dnf.as_deref(),
            PackageManager::Yum => self.yum.as_deref(),
            PackageManager::Zypper => self.zypper.as_deref(),
            PackageManager::Apk => self.apk.as_deref(),
            PackageManager::Brew => self.brew.as_deref(),
            PackageManager::Flatpak => self.flatpak.as_deref(),
            PackageManager::Snap => self.snap.as_deref(),
            PackageManager::Unknown => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PipVenvStrategy {
    pub package: String,
    pub install_dir_rel: String,
    pub binary_name: String,
    #[serde(default)]
    pub extra_binaries: Vec<String>,
}

/// Installs an npm package into its own prefix (`npm install --prefix <dir>`)
/// and symlinks its binaries into the bin dir. Requires `node` and `npm`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NpmStrategy {
    pub package: String,
    pub install_dir_rel: String,
    pub binary_name: String,
    #[serde(default)]
    pub extra_binaries: Vec<String>,
    /// Minimum Node.js major version the package supports; the install fails early
    /// with a clear message when the `node` on PATH is older.
    #[serde(default)]
    pub min_node_major: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TarballStrategy {
    pub url_template: String,
    #[serde(default = "default_strip_components")]
    pub strip_components: u32,
    #[serde(default)]
    pub binary_rel_path: Option<String>,
    #[serde(default)]
    pub install_script: Option<String>,
    #[serde(default)]
    pub sdk_dir: Option<String>,
    #[serde(default)]
    pub sdk_name: Option<String>,
    #[serde(default)]
    pub install_script_args: Option<String>,
    #[serde(default)]
    pub symlinks: Vec<String>,
}

fn default_strip_components() -> u32 {
    1
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ScriptInstallerStrategy {
    pub url_template: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env_vars: Vec<String>,
    #[serde(default)]
    pub symlinks: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InstallStrategy {
    GithubRelease(GithubReleaseStrategy),
    DirectBinary(DirectBinaryStrategy),
    HashicorpRelease(HashicorpReleaseStrategy),
    SystemPackage(SystemPackageStrategy),
    PipVenv(PipVenvStrategy),
    Npm(NpmStrategy),
    Tarball(TarballStrategy),
    ScriptInstaller(ScriptInstallerStrategy),
}

impl InstallStrategy {
    pub fn method_name(&self) -> &'static str {
        match self {
            InstallStrategy::GithubRelease(_) => METHOD_GITHUB_RELEASE,
            InstallStrategy::DirectBinary(_) => METHOD_DIRECT_BINARY,
            InstallStrategy::HashicorpRelease(_) => METHOD_HASHICORP,
            InstallStrategy::SystemPackage(_) => METHOD_SYSTEM_PACKAGE,
            InstallStrategy::PipVenv(_) => METHOD_PIP_VENV,
            InstallStrategy::Npm(_) => METHOD_NPM,
            InstallStrategy::Tarball(_) => METHOD_TARBALL,
            InstallStrategy::ScriptInstaller(_) => METHOD_SCRIPT_INSTALLER,
        }
    }

    pub fn execute(&self, ctx: &crate::install::InstallContext) -> anyhow::Result<()> {
        crate::install::execute(self, ctx)
    }

    /// Extra bin-dir names that should point at the primary binary via symlink.
    /// Non-empty only for strategies that support it (currently `github_release`).
    pub fn extra_symlinks(&self) -> &[String] {
        match self {
            InstallStrategy::GithubRelease(s) => &s.extra_symlinks,
            _ => &[],
        }
    }

    /// Every name this strategy links into the bin dir besides the tool's own
    /// binary, for uninstall cleanup. Unlike `extra_symlinks` these are real
    /// separate binaries (not aliases of the primary one), so they must not be
    /// recreated by pointing at it.
    pub fn extra_bin_links(&self) -> Vec<String> {
        match self {
            InstallStrategy::GithubRelease(s) => s.extra_symlinks.clone(),
            InstallStrategy::PipVenv(s) => s.extra_binaries.clone(),
            InstallStrategy::Npm(s) => s.extra_binaries.clone(),
            // Tarball symlinks are paths inside the SDK (e.g. "bin/npm"); the link
            // in the bin dir is named after the file.
            InstallStrategy::Tarball(s) => s
                .symlinks
                .iter()
                .filter_map(|p| p.rsplit('/').next().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        }
    }
}

// ─── Tool definition ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ShellCompletions {
    #[serde(default)]
    pub bash_cmd: Option<String>,
    #[serde(default)]
    pub zsh_cmd: Option<String>,
    #[serde(default)]
    pub fish_cmd: Option<String>,
}

impl ShellCompletions {
    pub fn for_shell(&self, shell: crate::platform::Shell) -> Option<&str> {
        use crate::platform::Shell;
        match shell {
            Shell::Bash => self.bash_cmd.as_deref(),
            Shell::Zsh => self.zsh_cmd.as_deref(),
            Shell::Fish => self.fish_cmd.as_deref(),
            Shell::Unknown => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Resource {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Tool {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub groups: Vec<Group>,
    #[serde(default)]
    pub homepage: String,
    pub version_source: VersionSource,
    pub strategy: InstallStrategy,
    #[serde(default)]
    pub brew_formula: Option<String>,
    #[serde(default)]
    pub shell_completions: Option<ShellCompletions>,
    /// Per-shell init commands that are not completions (e.g. `direnv hook zsh`).
    /// Unlike completions, these do not wait for zsh's compinit.
    #[serde(default)]
    pub shell_hooks: Option<ShellCompletions>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub post_install: Vec<String>,
    #[serde(default)]
    pub post_upgrade: Vec<String>,
    #[serde(default)]
    pub quick_start: Vec<String>,
    #[serde(default)]
    pub resources: Vec<Resource>,
    /// Environment variables to export in the shell integration section.
    /// Each entry is `KEY=VALUE`; `$HOME` is expanded by the shell at runtime.
    #[serde(default)]
    pub shell_env: Vec<String>,
    /// Directories to prepend to PATH in the shell integration section.
    /// `$HOME` is expanded by the shell at runtime.
    #[serde(default)]
    pub shell_path_dirs: Vec<String>,
    /// If true, installation is skipped when no graphical display is available
    /// (i.e. neither $DISPLAY nor $WAYLAND_DISPLAY is set).
    #[serde(default)]
    pub requires_display: bool,
    /// Alternate install strategies, keyed by name (e.g. "remote"), selectable via
    /// `dot install <tool> --variant <name>`. Each can be auto-selected on a fresh
    /// install when its `auto_detect` shell condition is true - see `ToolVariant`.
    #[serde(default)]
    pub variants: HashMap<String, ToolVariant>,
    /// Shell command that prints the version actually installed (e.g.
    /// `kubectl version --client`). Defaults to `<binary> --version`; set to an
    /// empty string to disable detection for tools with no usable version output.
    /// Needed because self-updating tools make the version recorded in state stale.
    #[serde(default)]
    pub version_command: Option<String>,
}

/// Where an installed tool's binary actually is: `~/.local/bin/<id>`, else PATH or
/// the tool's own extra dirs. Links are followed, so a dangling link (a venv that
/// was wiped, say) counts as missing.
pub fn locate_binary(tool_id: &str, tool: Option<&Tool>) -> Option<String> {
    let names = match tool {
        Some(t) => t.binary_names(),
        None => vec![tool_id.to_string()],
    };
    let home = dirs::home_dir().unwrap_or_default();
    let local = home.join(".local/bin").join(tool_id);
    if local.exists() {
        return Some(local.to_string_lossy().into_owned());
    }
    for name in &names {
        if let Some(found) = crate::util::find_in_path(name) {
            return Some(found);
        }
        for dir in tool.map(|t| t.shell_path_dirs.as_slice()).unwrap_or(&[]) {
            let dir = dir.replace("$HOME", home.to_str().unwrap_or(""));
            let candidate = std::path::Path::new(&dir).join(name);
            if candidate.is_file() {
                return candidate.to_str().map(str::to_string);
            }
        }
    }
    None
}

impl Tool {
    /// The command used to detect the on-disk version, if any. System packages are
    /// skipped (the package manager is the source of truth for those).
    fn effective_version_command(&self) -> Option<String> {
        match self.version_command.as_deref() {
            Some("") => return None,
            Some(c) => return Some(c.to_string()),
            None => {}
        }
        let bin = match &self.strategy {
            InstallStrategy::SystemPackage(_) => return None,
            InstallStrategy::PipVenv(p) => p.binary_name.as_str(),
            InstallStrategy::Npm(n) => n.binary_name.as_str(),
            _ => self.id.as_str(),
        };
        Some(format!("{bin} --version"))
    }

    /// Binary names `doctor` should look for: the tool id, plus the executable named
    /// by `version_command` when it differs (e.g. tool `rust` ships `rustc`).
    pub fn binary_names(&self) -> Vec<String> {
        let mut names = vec![self.id.clone()];
        if let Some(first) = self
            .effective_version_command()
            .and_then(|c| c.split_whitespace().next().map(str::to_string))
        {
            if !names.contains(&first) {
                names.push(first);
            }
        }
        names
    }

    /// Version of the tool as it is on disk right now: the output of its version
    /// command if it runs and parses, otherwise the version recorded in state.
    pub fn installed_version(&self, recorded: Option<&str>) -> Option<String> {
        if let Some(cmd) = self.effective_version_command() {
            if let Some(v) = run_version_command(&cmd, VERSION_COMMAND_TIMEOUT) {
                return Some(v);
            }
        }
        recorded.map(str::to_string)
    }
}

/// How long a version command may run before it is killed and the recorded
/// version is used instead (a hung or prompting command must not block `dot`).
const VERSION_COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Run `cmd` via `sh -c` and parse a version from its stdout. Returns `None` if it
/// fails, prints nothing parseable, or does not finish within `timeout` (in which
/// case the whole process group is killed).
fn run_version_command(cmd: &str, timeout: std::time::Duration) -> Option<String> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let mut child = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Own process group, so a timeout can kill the command and its children.
        .process_group(0)
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Read on a thread so a chatty command cannot fill the pipe and stall `wait`.
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        buf
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => {
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{}", child.id())])
                    .stderr(Stdio::null())
                    .status();
                let _ = child.kill();
                let _ = child.wait();
                // The reader thread ends once the killed group closes the pipe.
                return None;
            }
        }
    };
    let out = reader.join().ok()?;
    status.success().then(|| parse_version(&out)).flatten()
}

/// Extract the first dotted-number version from command output, e.g. "2.1.5" from
/// "2.1.5 (Claude Code)", "3.14.0" from "v3.14.0+g3f4e7a5" or "1.22.1" from
/// "go1.22.1". Any prefix before the first digit is dropped, and build metadata or
/// pre-release suffixes after the numeric part are ignored.
pub fn parse_version(output: &str) -> Option<String> {
    output.split_whitespace().find_map(|tok| {
        let tok = tok.trim_start_matches(|c: char| !c.is_ascii_digit());
        let end = tok
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(tok.len());
        let v = tok[..end].trim_end_matches('.');
        let parts: Vec<&str> = v.split('.').collect();
        (parts.len() >= 2 && parts.iter().all(|p| !p.is_empty())).then(|| v.to_string())
    })
}

/// An alternate install strategy for a `Tool`, selectable by name.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ToolVariant {
    pub strategy: InstallStrategy,
    /// Shell condition (`sh -c`, exit 0 = true) - when true on a fresh install with
    /// no explicit `--variant` flag, this variant is used automatically instead of
    /// the tool's primary strategy.
    #[serde(default)]
    pub auto_detect: Option<String>,
    /// Broader shell condition - when true but `auto_detect` is false, `hint` is
    /// printed and the primary strategy is used, instead of installing silently.
    #[serde(default)]
    pub context_detect: Option<String>,
    /// Message printed when `context_detect` is true but `auto_detect` is false.
    #[serde(default)]
    pub hint: Option<String>,
}

/// Compare two version strings like "0.16.0" > "0.1.1" semantically.
fn semver_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> { s.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parse(a).cmp(&parse(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserialize_github_release_version_source() {
        let json = r#"{"type":"github_release","repo":"org/repo"}"#;
        let vs: VersionSource = serde_json::from_str(json).unwrap();
        assert!(matches!(vs, VersionSource::GithubRelease(_)));
    }

    #[test]
    fn deserialize_k8s_stable_txt() {
        let json = r#"{"type":"k8s_stable_txt"}"#;
        let vs: VersionSource = serde_json::from_str(json).unwrap();
        assert!(matches!(vs, VersionSource::K8sStableTxt));
    }

    #[test]
    fn deserialize_rust_stable() {
        let json = r#"{"type":"rust_stable"}"#;
        let vs: VersionSource = serde_json::from_str(json).unwrap();
        assert!(matches!(vs, VersionSource::RustStable));
    }

    #[test]
    fn deserialize_node_lts() {
        let vs: VersionSource = serde_json::from_str(r#"{"type":"node_lts"}"#).unwrap();
        assert!(matches!(vs, VersionSource::NodeLts));
    }

    #[test]
    fn deserialize_go_dl() {
        let json = r#"{"type":"go_dl"}"#;
        let vs: VersionSource = serde_json::from_str(json).unwrap();
        assert!(matches!(vs, VersionSource::GoDl));
    }

    #[test]
    fn deserialize_github_release_strategy() {
        let json = r#"{"type":"github_release","url_template":"https://example.com/v{version}/tool.tar.gz","binary_in_archive":"tool"}"#;
        let s: InstallStrategy = serde_json::from_str(json).unwrap();
        assert!(matches!(s, InstallStrategy::GithubRelease(_)));
    }

    #[test]
    fn deserialize_script_installer_strategy() {
        let json =
            r#"{"type":"script_installer","url_template":"https://sh.rustup.rs","args":["-y"]}"#;
        let s: InstallStrategy = serde_json::from_str(json).unwrap();
        assert!(matches!(s, InstallStrategy::ScriptInstaller(_)));
    }

    #[test]
    fn parse_version_extracts_semver() {
        assert_eq!(
            parse_version("2.1.5 (Claude Code)\n").as_deref(),
            Some("2.1.5")
        );
        assert_eq!(
            parse_version("tool version v1.2.3").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(parse_version("no version here"), None);
        assert_eq!(parse_version("v3.14.0+g3f4e7a5").as_deref(), Some("3.14.0"));
        assert_eq!(
            parse_version("argocd: v2.10.1+a79e0ea").as_deref(),
            Some("2.10.1")
        );
        assert_eq!(
            parse_version("go version go1.22.1 linux/amd64").as_deref(),
            Some("1.22.1")
        );
        assert_eq!(
            parse_version("aws-cli/2.40.0 Python/3.14.8").as_deref(),
            Some("2.40.0")
        );
        assert_eq!(parse_version("1.2.3-rc1").as_deref(), Some("1.2.3"));
    }

    #[test]
    fn deserialize_npm_strategy_and_source() {
        let json = r#"{"type":"npm","package":"wrangler","install_dir_rel":"~/.local/opt/wrangler","binary_name":"wrangler"}"#;
        let s: InstallStrategy = serde_json::from_str(json).unwrap();
        assert!(matches!(s, InstallStrategy::Npm(_)));
        assert_eq!(s.method_name(), "npm");
        let vs: VersionSource =
            serde_json::from_str(r#"{"type":"npm","package":"wrangler"}"#).unwrap();
        assert!(matches!(vs, VersionSource::Npm(_)));
    }

    #[test]
    fn deserialize_gitlab_release_source() {
        let vs: VersionSource =
            serde_json::from_str(r#"{"type":"gitlab_release","project":"gitlab-org/cli"}"#)
                .unwrap();
        assert!(matches!(vs, VersionSource::GitlabRelease(ref p) if p.project == "gitlab-org/cli"));
    }

    fn gh_params(repo: &str) -> GithubSourceParams {
        serde_json::from_str(&format!(r#"{{"repo":"{repo}"}}"#)).unwrap()
    }

    #[test]
    fn github_release_picks_highest_not_newest() {
        // velero: a 1.18 backport published after 1.19.0.
        let body = r#"[
            {"tag_name":"v1.18.5"},
            {"tag_name":"v1.18.5-rc.1","prerelease":true},
            {"tag_name":"v1.19.0"},
            {"tag_name":"v1.18.4"}
        ]"#;
        assert_eq!(
            resolve_github_release(body, &gh_params("x/velero")).unwrap(),
            "1.19.0"
        );
    }

    #[test]
    fn github_release_skips_non_numeric_component_tags() {
        // opencode: other components are released from the same repo.
        let body = r#"[
            {"tag_name":"process-daemon-v0.6.1"},
            {"tag_name":"cli-rs-v0.1.0-preview.6"},
            {"tag_name":"v2.5.1"}
        ]"#;
        assert_eq!(
            resolve_github_release(body, &gh_params("x/opencode")).unwrap(),
            "2.5.1"
        );
    }

    #[test]
    fn github_release_compares_numerically_not_as_text() {
        let body = r#"[{"tag_name":"v1.9.0"},{"tag_name":"v1.10.0"}]"#;
        assert_eq!(
            resolve_github_release(body, &gh_params("x/y")).unwrap(),
            "1.10.0"
        );
    }

    #[test]
    fn github_release_filter_still_applies() {
        let body = r#"[{"tag_name":"v4.0.0"},{"tag_name":"v3.19.2"}]"#;
        let p: GithubSourceParams =
            serde_json::from_str(r#"{"repo":"helm/helm","filter":"v3."}"#).unwrap();
        assert_eq!(resolve_github_release(body, &p).unwrap(), "3.19.2");
    }

    #[test]
    fn numeric_key_parses_leading_numbers() {
        assert_eq!(numeric_key("1.19.0"), Some(vec![1, 19, 0]));
        assert_eq!(numeric_key("2.0.0-rc1"), Some(vec![2, 0, 0]));
        assert_eq!(numeric_key("process-daemon-v0.6.1"), None);
        assert_eq!(numeric_key(""), None);
    }

    #[test]
    fn hashicorp_release_reads_version() {
        let body = r#"{"builds":[{"arch":"amd64","os":"linux"}],"is_prerelease":false,
            "license_class":"oss","name":"terraform","version":"1.17.3"}"#;
        assert_eq!(resolve_hashicorp_release(body).unwrap(), "1.17.3");
    }

    #[test]
    fn hashicorp_release_rejects_missing_version_and_non_json() {
        use crate::error::DotError;
        assert!(matches!(
            resolve_hashicorp_release(r#"{"name":"terraform"}"#),
            Err(DotError::VersionNotFound)
        ));
        assert!(matches!(
            resolve_hashicorp_release("<html>502 Bad Gateway</html>"),
            Err(DotError::VersionParseFailed)
        ));
    }

    #[test]
    fn gitlab_release_skips_upcoming_and_strips_v() {
        let body = r#"[
            {"tag_name":"v2.0.0","upcoming_release":true},
            {"tag_name":"v1.140.0","upcoming_release":false},
            {"tag_name":"v1.139.0"}
        ]"#;
        assert_eq!(resolve_gitlab_release(body).unwrap(), "1.140.0");
    }

    #[test]
    fn gitlab_release_empty_list_is_not_found() {
        assert!(resolve_gitlab_release("[]").is_err());
    }

    #[test]
    fn version_command_times_out_and_kills_slow_commands() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        assert_eq!(
            run_version_command("sleep 30", Duration::from_millis(200)),
            None
        );
        assert!(start.elapsed() < Duration::from_secs(5));
        // A slow command with a child process is killed as a group too.
        let start = Instant::now();
        assert_eq!(
            run_version_command("sleep 30 && echo 1.2.3", Duration::from_millis(200)),
            None
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn version_command_returns_version_when_fast() {
        use std::time::Duration;
        assert_eq!(
            run_version_command("echo tool 1.2.3", Duration::from_secs(5)).as_deref(),
            Some("1.2.3")
        );
        assert_eq!(
            run_version_command("echo 1.2.3; exit 1", Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn binary_names_include_version_command_executable() {
        let tools = crate::repository::loader::parse_repository_json(include_bytes!(
            "repository/builtin-repository.json"
        ))
        .unwrap();
        let rust = tools.iter().find(|t| t.id == "rust").unwrap();
        assert_eq!(rust.binary_names(), ["rust", "rustc"]);
        let jq = tools.iter().find(|t| t.id == "jq").unwrap();
        assert_eq!(jq.binary_names(), ["jq"]);
    }

    #[test]
    fn group_name_roundtrip() {
        let g = Group::K8s;
        let json = serde_json::to_string(&g).unwrap();
        assert_eq!(json, r#""k8s""#);
        let back: Group = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Group::K8s);
    }
}
