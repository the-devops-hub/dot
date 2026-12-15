use crate::platform::PackageManager;
use crate::state::{State, ToolEntry};
use crate::tool::{InstallStrategy, Tool};
use crate::ui::format::{self, OutputFormat};
use crate::ui::output;
use clap::Args;
use console::style;

/// For system_package tools, compare against the package manager's own candidate
/// version instead of the upstream GitHub tag - the two are unrelated version
/// schemes, and the tag is often well ahead of what the distro repo can install.
/// Uses whichever variant (see `Tool::variants`) the tool was actually installed
/// under, so this matches what `dot upgrade` would actually do.
pub fn resolve_latest(tool: &Tool, state: &State) -> Option<String> {
    let strategy = match state
        .get_variant(&tool.id)
        .and_then(|n| tool.variants.get(n))
    {
        Some(v) => &v.strategy,
        None => &tool.strategy,
    };
    if let InstallStrategy::SystemPackage(s) = strategy {
        let pm = PackageManager::detect();
        if let Some(pkg) = s.package_for(pm) {
            if let Some(v) = pm.candidate_version(pkg) {
                return Some(v);
            }
        }
    }
    tool.version_source.resolve().ok()
}

/// Result of comparing one installed tool against its upstream.
pub struct UpdateCheck {
    /// Version on disk right now (falls back to the one recorded in state).
    pub installed: String,
    /// Newest available version, or `None` if the lookup failed.
    pub latest: Option<String>,
}

impl UpdateCheck {
    pub fn is_outdated(&self) -> bool {
        self.latest.as_ref().is_some_and(|l| *l != self.installed)
    }
}

/// Check each installed tool for updates. The version command and the upstream
/// lookup are slow (a subprocess and a network call), so they run on a small
/// worker pool. Results come back in the same order as `items`.
pub fn check_updates(items: &[(&Tool, &ToolEntry)], state: &State) -> Vec<UpdateCheck> {
    crate::util::parallel_map(items, |(t, entry)| UpdateCheck {
        installed: t
            .installed_version(Some(&entry.version))
            .unwrap_or_else(|| entry.version.clone()),
        latest: resolve_latest(t, state),
    })
}

#[derive(Debug, Args)]
pub struct OutdatedArgs {
    /// Output format
    #[arg(short, long, value_enum, default_value_t = OutputFormat::Table)]
    pub output: OutputFormat,
}

pub fn run(args: &OutdatedArgs, state: &State, tools: &[Tool]) -> anyhow::Result<()> {
    struct OutdatedEntry<'a> {
        id: &'a str,
        name: &'a str,
        installed: String,
        latest: String,
        pinned: bool,
    }

    let installed_tools: Vec<(&Tool, &ToolEntry)> = tools
        .iter()
        .filter_map(|t| match state.get_entry(&t.id) {
            Some(e) if !e.version.is_empty() => Some((t, e)),
            _ => None,
        })
        .collect();
    let checked = installed_tools.len();
    let checks = check_updates(&installed_tools, state);

    let mut outdated: Vec<OutdatedEntry> = Vec::new();
    for ((t, entry), check) in installed_tools.iter().zip(checks) {
        if !check.is_outdated() {
            continue;
        }
        outdated.push(OutdatedEntry {
            id: &t.id,
            name: &t.name,
            installed: check.installed,
            latest: check.latest.unwrap_or_default(),
            pinned: entry.pinned,
        });
    }

    outdated.sort_by(|a, b| a.id.cmp(b.id));

    if !args.output.is_table() {
        let records: Vec<serde_json::Value> = outdated
            .iter()
            .map(|e| {
                serde_json::json!({
                    "id": e.id,
                    "name": e.name,
                    "installed": e.installed,
                    "latest": e.latest,
                    "pinned": e.pinned,
                })
            })
            .collect();
        return format::emit_list(
            args.output,
            &records,
            &["id", "installed", "latest", "pinned"],
        );
    }

    if outdated.is_empty() {
        let s = if checked == 1 { "" } else { "s" };
        output::print_section_header(&format!("All {checked} installed tool{s} are up to date."));
        eprintln!();
        return Ok(());
    }

    let s = if outdated.len() == 1 { "" } else { "s" };
    output::print_section_header(&format!(
        "{} tool{s} have updates available",
        outdated.len()
    ));

    let colored = output::get_render_mode() == output::RenderMode::Rich;
    let w_name = outdated
        .iter()
        .map(|e| e.name.len())
        .chain([4])
        .max()
        .unwrap_or(4);
    let w_cur = outdated
        .iter()
        .map(|e| e.installed.len())
        .chain([7])
        .max()
        .unwrap_or(7);
    let w_lat = outdated
        .iter()
        .map(|e| e.latest.len())
        .chain([6])
        .max()
        .unwrap_or(6);
    let bold = |s: &str| {
        if colored {
            style(s).bold().to_string()
        } else {
            s.to_string()
        }
    };
    eprintln!(
        "\n  {}  {}  {}  {}",
        output::pad_to(&bold("Tool"), w_name),
        output::pad_to(&bold("Current"), w_cur),
        output::pad_to(&bold("Latest"), w_lat),
        bold("Pinned"),
    );
    for e in &outdated {
        let latest = if colored {
            style(&e.latest).yellow().bold().to_string()
        } else {
            e.latest.clone()
        };
        let pin = if e.pinned { "yes" } else { "" };
        let line = format!(
            "  {:<w_name$}  {:<w_cur$}  {}  {pin}",
            e.name,
            e.installed,
            output::pad_to(&latest, w_lat),
        );
        eprintln!("{}", line.trim_end());
    }

    eprintln!("\nRun 'dot upgrade' to upgrade all (pinned skipped unless --force).\n");
    Ok(())
}
