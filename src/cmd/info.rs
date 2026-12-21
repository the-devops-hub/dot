use crate::state::State;
use crate::tool::Tool;
use crate::ui::format::{self, OutputFormat};
use crate::ui::output;
use clap::Args;
use console::style;

#[derive(Debug, Args)]
pub struct InfoArgs {
    /// Tool ID to show info for
    pub tool: String,
    /// Output format
    #[arg(short, long, value_enum, default_value_t = OutputFormat::Table)]
    pub output: OutputFormat,
}

pub fn run(args: &InfoArgs, state: &State, tools: &[Tool]) -> anyhow::Result<()> {
    let query = &args.tool;

    // Find by id or alias
    let found = tools
        .iter()
        .find(|t| t.id == query.as_str() || t.aliases.iter().any(|a| a == query));

    let t = match found {
        Some(t) => t,
        None if !args.output.is_table() => {
            anyhow::bail!("unknown tool '{query}'");
        }
        None => {
            output::print_unknown_tool(query);
            // Suggest closest
            if let Some(suggestion) = closest_tool(query, tools) {
                eprintln!("Did you mean '{suggestion}'?");
            }
            return Ok(());
        }
    };

    if !args.output.is_table() {
        return format::emit_one(
            args.output,
            &record(t, state),
            &[
                "id", "name", "status", "version", "latest", "outdated", "pinned", "method",
                "homepage", "groups",
            ],
        );
    }

    let colored = output::get_render_mode() == output::RenderMode::Rich;
    let bold_label = |s: &str| -> String {
        if colored {
            style(s).bold().to_string()
        } else {
            s.to_string()
        }
    };

    // Header: "Name - Description" (or just "Name" if no description)
    if t.description.is_empty() {
        output::print_section_header(&t.name);
    } else {
        output::print_section_header(&format!("{} - {}", t.name, t.description));
    }
    eprintln!();
    if !t.homepage.is_empty() {
        eprintln!("  {}     {}", bold_label("Homepage:"), t.homepage);
    }

    let groups_str = t
        .groups
        .iter()
        .map(|g| g.name())
        .collect::<Vec<_>>()
        .join(", ");
    if !groups_str.is_empty() {
        eprintln!("  {}       {groups_str}", bold_label("Groups:"));
    }

    if !t.aliases.is_empty() {
        eprintln!("  {}      {}", bold_label("Aliases:"), t.aliases.join(", "));
    }

    // Status section
    output::print_section_header("Status");
    eprintln!();

    let entry = state.get_entry(&t.id);
    if let Some(e) = entry {
        let home = dirs::home_dir().unwrap_or_default();
        let bin_path = home.join(".local/bin").join(&t.id);

        let version_str = if colored {
            style(&e.version).green().to_string()
        } else {
            e.version.clone()
        };
        eprintln!("  {}    {version_str}", bold_label("Installed:"));
        if crate::tool::locate_binary(&t.id, Some(t)).is_some() {
            eprintln!("  {}       {}", bold_label("Binary:"), bin_path.display());
        } else {
            let missing = format!("missing - run: dot install {} --force", t.id);
            let missing = if colored {
                style(missing).red().bold().to_string()
            } else {
                missing
            };
            eprintln!("  {}       {missing}", bold_label("Binary:"));
        }

        if !e.installed_at.is_empty() {
            let date = output::fmt_timestamp(&e.installed_at);
            eprintln!("  {} {date}", bold_label("Installed at:"));
        }
        eprintln!("  {}       {}", bold_label("Method:"), e.method);
        eprintln!(
            "  {}       {}",
            bold_label("Pinned:"),
            if e.pinned { "yes" } else { "no" }
        );

        // Resolve latest version (non-fatal)
        if let Ok(latest) = t.version_source.resolve() {
            if latest == e.version {
                let up_str = if colored {
                    style("up to date").green().to_string()
                } else {
                    "up to date".to_string()
                };
                eprintln!("  {}       {up_str}", bold_label("Latest:"));
            } else {
                let avail_str = if colored {
                    format!("{latest} {}", style("(update available)").yellow())
                } else {
                    format!("{latest} (update available)")
                };
                eprintln!("  {}       {avail_str}", bold_label("Latest:"));
            }
        }
    } else {
        eprintln!("  not installed");
        eprintln!("\n  Run 'dot install {}'  to install.", t.id);
    }

    // Quick start
    if !t.quick_start.is_empty() {
        output::print_section_header("Quick Start");
        eprintln!();
        for line in &t.quick_start {
            eprintln!("  {line}");
        }
    }

    // Resources
    if !t.resources.is_empty() {
        output::print_section_header("Resources");
        eprintln!();
        for r in &t.resources {
            let label_str = if colored {
                style(&r.label).bold().to_string()
            } else {
                r.label.clone()
            };
            eprintln!("  {label_str}: {}", r.url);
        }
    }

    eprintln!();
    Ok(())
}

/// Everything `dot info` shows, as one machine-readable record. Installation
/// details are flattened to top-level keys so TSV can show them as columns.
fn record(t: &Tool, state: &State) -> serde_json::Value {
    let entry = state.get_entry(&t.id);
    // Only look upstream for installed tools, same as the table view. Use the
    // same lookup as `dot outdated` and `dot list --check`, so system_package
    // tools compare against the package manager's candidate, not a GitHub tag.
    let latest = entry.and_then(|_| crate::cmd::outdated::resolve_latest(t, state));
    let outdated = match (entry, &latest) {
        (Some(e), Some(l)) => Some(*l != e.version),
        _ => None,
    };
    let binary = entry.map(|_| {
        dirs::home_dir()
            .unwrap_or_default()
            .join(".local/bin")
            .join(&t.id)
            .display()
            .to_string()
    });
    serde_json::json!({
        "id": t.id,
        "name": t.name,
        "description": t.description,
        "homepage": t.homepage,
        "groups": t.groups.iter().map(|g| g.name()).collect::<Vec<_>>(),
        "aliases": t.aliases,
        "status": match entry {
            None => "not_installed",
            Some(_) if crate::tool::locate_binary(&t.id, Some(t)).is_none() => "broken",
            Some(_) => "installed",
        },
        "version": entry.map(|e| e.version.as_str()),
        "latest": latest,
        "outdated": outdated,
        "pinned": entry.is_some_and(|e| e.pinned),
        "method": entry.map(|e| e.method.as_str()),
        "variant": entry.and_then(|e| e.variant.as_deref()),
        "installed_at": entry.and_then(|e| crate::cmd::list::iso_timestamp(&e.installed_at)),
        "binary": binary,
        "quick_start": t.quick_start,
        "resources": t.resources,
    })
}

fn closest_tool<'a>(query: &str, tools: &'a [Tool]) -> Option<&'a str> {
    use crate::util::edit_distance;
    const THRESHOLD: usize = 3;
    let mut best_dist = usize::MAX;
    let mut best_id = None;
    for t in tools {
        let d = edit_distance(&t.id, query);
        if d < best_dist {
            best_dist = d;
            best_id = Some(t.id.as_str());
        }
    }
    if best_dist <= THRESHOLD {
        best_id
    } else {
        None
    }
}
