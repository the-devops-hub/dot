use std::collections::BTreeMap;

use crate::cmd::outdated::{check_updates, UpdateCheck};
use crate::state::{State, ToolEntry};
use crate::tool::{Group, Tool};
use crate::ui::format::{self, OutputFormat};
use crate::ui::output::{self, RenderMode};
use clap::Args;
use console::style;
use serde_json::{json, Value};

#[derive(Debug, Args)]
pub struct ListArgs {
    /// Filter by group name
    #[arg(short, long, value_name = "GROUP")]
    pub group: Option<String>,
    /// Show only installed tools
    #[arg(short, long)]
    pub installed: bool,
    /// Show only pinned tools
    #[arg(long)]
    pub pinned: bool,
    /// Show version/installed/method detail columns
    #[arg(short = 'l', long)]
    pub details: bool,
    /// Also check installed tools for newer versions (needs network)
    #[arg(short = 'u', long)]
    pub check: bool,
    /// Output format
    #[arg(short, long, value_enum, default_value_t = OutputFormat::Table)]
    pub output: OutputFormat,
}

/// Narrowest the description column gets before we stop shrinking it.
const DESC_MIN: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Installed and tracked by dot.
    Installed,
    /// Tracked in dot's state, but its binary is gone (e.g. a failed rebuild left
    /// a dangling link). `dot install <id> --force` repairs it.
    Broken,
    /// Found on PATH outside ~/.local/bin (package manager, brew, manual).
    System,
    /// In ~/.local/bin but not tracked in dot's state.
    Local,
    NotInstalled,
}

impl Status {
    fn key(self) -> &'static str {
        match self {
            Status::Installed => "installed",
            Status::Broken => "broken",
            Status::System => "system",
            Status::Local => "local",
            Status::NotInstalled => "not_installed",
        }
    }
}

struct Row<'a> {
    tool: &'a Tool,
    status: Status,
    entry: Option<&'a ToolEntry>,
    /// Only set with `--check`, for tools dot installed.
    check: Option<UpdateCheck>,
}

impl Row<'_> {
    fn pinned(&self) -> bool {
        self.entry.is_some_and(|e| e.pinned)
    }

    fn outdated(&self) -> bool {
        self.check.as_ref().is_some_and(UpdateCheck::is_outdated)
    }

    /// Installed and latest versions as the table shows them: trimmed by
    /// `display_version`, unless that would make an outdated tool's two versions
    /// read the same (a release-only bump such as `6.2.0-1.fc45` to
    /// `6.2.0-2.fc45` would otherwise show as `6.2.0 ➜ 6.2.0`).
    fn shown_versions(&self) -> (&str, Option<&str>) {
        let installed = self.version().unwrap_or_default();
        let latest = self.check.as_ref().and_then(|c| c.latest.as_deref());
        match latest {
            Some(l) if self.outdated() && display_version(l) == display_version(installed) => {
                (installed, Some(l))
            }
            _ => (display_version(installed), latest.map(display_version)),
        }
    }

    /// Version to show: what's on disk when we checked, else what state recorded.
    fn version(&self) -> Option<&str> {
        match &self.check {
            Some(c) => Some(c.installed.as_str()),
            None => self.entry.map(|e| e.version.as_str()),
        }
    }
}

pub fn run(args: &ListArgs, state: &State, tools: &[Tool]) -> anyhow::Result<()> {
    let group_filter: Option<Group> = match &args.group {
        Some(g) => {
            let parsed = parse_group(g);
            if parsed.is_none() {
                let msg = format!("Unknown group '{g}'. Valid groups: k8s, cloud, iac, containers, utils, terminal, cm, security, dev, ai");
                if args.output.is_table() {
                    eprintln!("{msg}");
                    return Ok(());
                }
                anyhow::bail!(msg);
            }
            parsed
        }
        None => None,
    };

    let installed_only = args.installed || args.pinned || args.details;
    let bin_dir = dirs::home_dir().unwrap_or_default().join(".local/bin");

    let mut rows: Vec<Row> = tools
        .iter()
        .filter(|t| group_filter.as_ref().is_none_or(|gf| t.groups.contains(gf)))
        .filter(|t| !installed_only || state.is_installed(&t.id))
        .filter(|t| !args.pinned || state.is_pinned(&t.id))
        .map(|t| {
            let entry = state.get_entry(&t.id);
            let status = if entry.is_some() {
                if crate::tool::locate_binary(&t.id, Some(t)).is_some() {
                    Status::Installed
                } else {
                    Status::Broken
                }
            } else if is_system_installed(&t.id) {
                Status::System
            } else if bin_dir.join(&t.id).exists() {
                Status::Local
            } else {
                Status::NotInstalled
            };
            Row {
                tool: t,
                status,
                entry,
                check: None,
            }
        })
        .collect();

    if args.check {
        let targets: Vec<(&Tool, &ToolEntry)> = rows
            .iter()
            .filter_map(|r| r.entry.map(|e| (r.tool, e)))
            .collect();
        if args.output.is_table() && !targets.is_empty() {
            output::print_detail(&format!(
                "Checking {} installed tool{} for updates...",
                targets.len(),
                plural(targets.len())
            ));
        }
        let mut checks = check_updates(&targets, state).into_iter();
        for r in rows.iter_mut().filter(|r| r.entry.is_some()) {
            r.check = checks.next();
        }
    }

    if !args.output.is_table() {
        rows.sort_by(|a, b| a.tool.id.cmp(&b.tool.id));
        let records: Vec<Value> = rows.iter().map(|r| record(r, args.check)).collect();
        return format::emit_list(
            args.output,
            &records,
            &[
                "id",
                "status",
                "version",
                "latest",
                "outdated",
                "pinned",
                "groups",
                "description",
            ],
        );
    }

    let colored = output::get_render_mode() == RenderMode::Rich;
    if args.details {
        print_details(&rows, args.check, colored);
    } else {
        print_sections(&rows, group_filter.as_ref(), colored);
    }
    print_summary(&rows, group_filter.as_ref(), args.check, colored);
    Ok(())
}

// ─── Machine-readable record ────────────────────────────────────────────────

fn record(r: &Row, checked: bool) -> Value {
    let t = r.tool;
    let latest = r.check.as_ref().and_then(|c| c.latest.clone());
    // `outdated` is only meaningful when we actually checked this tool.
    let outdated = (checked && r.check.is_some()).then(|| r.outdated());
    json!({
        "id": t.id,
        "name": t.name,
        "description": t.description,
        "groups": t.groups.iter().map(Group::name).collect::<Vec<_>>(),
        "aliases": t.aliases,
        "status": r.status.key(),
        "version": r.version(),
        "latest": latest,
        "outdated": outdated,
        "pinned": r.pinned(),
        "method": r.entry.map(|e| e.method.as_str()),
        "installed_at": r.entry.and_then(|e| iso_timestamp(&e.installed_at)),
    })
}

/// Convert dot's Unix-seconds timestamp to RFC 3339 for machine output.
pub fn iso_timestamp(ts: &str) -> Option<String> {
    use chrono::{TimeZone, Utc};
    let secs = ts.parse::<i64>().ok()?;
    Utc.timestamp_opt(secs, 0)
        .single()
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

// ─── Grouped view (default) ─────────────────────────────────────────────────

/// Status marker. Every rich-mode glyph here is one cell wide in all terminals
/// (no "ambiguous width" characters, which some terminals draw two cells wide
/// and which would push the names on those rows out of line).
fn marker(r: &Row, colored: bool) -> String {
    if colored {
        match r.status {
            Status::Installed if r.outdated() => style("⇡").yellow().bold().to_string(),
            Status::Installed => style("✓").green().to_string(),
            Status::Broken => style("!").red().bold().to_string(),
            Status::System => style("◦").cyan().to_string(),
            Status::Local => style("~").dim().to_string(),
            Status::NotInstalled => style("∙").dim().to_string(),
        }
    } else {
        match r.status {
            Status::Installed if r.outdated() => "up ",
            Status::Installed => "ok ",
            Status::Broken => "!! ",
            Status::System => "sys",
            Status::Local => "loc",
            Status::NotInstalled => "-- ",
        }
        .to_string()
    }
}

fn id_cell(t: &Tool, colored: bool) -> String {
    if t.aliases.is_empty() {
        return t.id.clone();
    }
    let alias = format!("({})", t.aliases.join(","));
    if colored {
        format!("{} {}", t.id, style(alias).dim())
    } else {
        format!("{} {alias}", t.id)
    }
}

/// Version for display in the table: distro package versions are trimmed to
/// the upstream part (`5:6.2.0-1.fc45` becomes `6.2.0`) so one system package
/// doesn't widen the column for every row. Machine output keeps the full string.
fn display_version(v: &str) -> &str {
    let v = match v.split_once(':') {
        Some((epoch, rest)) if !epoch.is_empty() && epoch.bytes().all(|b| b.is_ascii_digit()) => {
            rest
        }
        _ => v,
    };
    match v.split_once('-') {
        // Only trim a release suffix that looks like one (`-1.fc45`, `-2ubuntu1`),
        // not pre-release tags like `-rc1` or `-beta`.
        Some((base, rel)) if rel.starts_with(|c: char| c.is_ascii_digit()) => base,
        _ => v,
    }
}

fn paint(
    s: &str,
    colored: bool,
    f: fn(console::StyledObject<&str>) -> console::StyledObject<&str>,
) -> String {
    if colored {
        f(style(s)).to_string()
    } else {
        s.to_string()
    }
}

fn version_cell(r: &Row, colored: bool) -> String {
    let mut cell = match r.status {
        Status::Installed => r.shown_versions().0.to_string(),
        Status::Broken => format!(
            "{} {}",
            r.shown_versions().0,
            paint("missing", colored, |s| s.red().bold())
        ),
        Status::System => paint("system", colored, |s| s.cyan()),
        Status::Local => paint("untracked", colored, |s| s.dim()),
        Status::NotInstalled => String::new(),
    };
    if r.pinned() {
        cell.push(' ');
        cell.push_str(&paint("pinned", colored, |s| s.magenta()));
    }
    cell
}

/// `➜ 1.28.0` for outdated tools (only with `--check`), empty otherwise.
fn latest_cell(r: &Row, colored: bool) -> String {
    match r.shown_versions().1 {
        Some(v) if r.outdated() => {
            format!(
                "{} {}",
                paint(output::step_arrow(), colored, |s| s.dim()),
                paint(v, colored, |s| s.yellow().bold())
            )
        }
        _ => String::new(),
    }
}

fn print_sections(rows: &[Row], group_filter: Option<&Group>, colored: bool) {
    // Each tool appears once: under the filtered group, or its first group.
    // Any other groups it belongs to are shown as a dim tag after the description.
    let mut sections: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, r) in rows.iter().enumerate() {
        let g = group_filter
            .or_else(|| r.tool.groups.first())
            .map(Group::name)
            .unwrap_or("other");
        sections.entry(g).or_default().push(i);
    }
    for list in sections.values_mut() {
        list.sort_by_key(|&i| rows[i].tool.id.to_lowercase());
    }

    let cells: Vec<[String; 3]> = rows
        .iter()
        .map(|r| {
            [
                id_cell(r.tool, colored),
                version_cell(r, colored),
                latest_cell(r, colored),
            ]
        })
        .collect();
    // Every column is sized across the whole list, so names, versions and
    // descriptions each start at the same position in every section. Distro
    // versions are shortened (see `display_version`), which keeps the version
    // columns narrow.
    let col_w = |k: usize| cells.iter().map(|c| visual(&c[k])).max().unwrap_or(0);
    let (id_w, ver_w, lat_w) = (col_w(0), col_w(1), col_w(2));
    let marker_w = if colored { 1 } else { 3 };
    let width = output::terminal_width();
    // "  " + marker + " " + id + "  " + [version + "  "] + [latest + "  "]
    let overhead = 2
        + marker_w
        + 1
        + id_w
        + 2
        + if ver_w > 0 { ver_w + 2 } else { 0 }
        + if lat_w > 0 { lat_w + 2 } else { 0 };

    for (group, list) in &sections {
        let installed = list
            .iter()
            .filter(|&&i| rows[i].status == Status::Installed)
            .count();
        let count = format!("{installed}/{} installed", list.len());
        if colored {
            eprintln!(
                "\n{} {}  {}",
                style("==>").cyan().bold(),
                style(group).bold(),
                style(count).dim()
            );
        } else {
            eprintln!("\n==> {group}  {count}");
        }

        for &i in list {
            let r = &rows[i];
            let [id, ver, lat] = &cells[i];
            let others: Vec<&str> = r
                .tool
                .groups
                .iter()
                .map(Group::name)
                .filter(|g| g != group)
                .collect();
            let tag = if others.is_empty() {
                String::new()
            } else {
                format!(" [+{}]", others.join(","))
            };
            let room = width.saturating_sub(overhead + tag.len()).max(DESC_MIN);
            let desc = truncate_desc(&r.tool.description, room);
            let tag = if colored && !tag.is_empty() {
                style(tag).dim().to_string()
            } else {
                tag
            };
            let mut line = format!("  {} {}  ", marker(r, colored), output::pad_to(id, id_w));
            if ver_w > 0 {
                line.push_str(&output::pad_to(ver, ver_w));
                line.push_str("  ");
            }
            if lat_w > 0 {
                line.push_str(&output::pad_to(lat, lat_w));
                line.push_str("  ");
            }
            line.push_str(&desc);
            line.push_str(&tag);
            eprintln!("{}", line.trim_end());
        }
    }
}

// ─── Details view (-l) ──────────────────────────────────────────────────────

fn print_details(rows: &[Row], checked: bool, colored: bool) {
    let mut sorted: Vec<&Row> = rows.iter().collect();
    sorted.sort_by_key(|r| r.tool.id.to_lowercase());

    let mut header = vec!["Tool", "Version"];
    if checked {
        header.push("Latest");
    }
    header.extend(["Installed At", "Method", "Pinned"]);

    let table: Vec<Vec<String>> = sorted
        .iter()
        .filter_map(|r| {
            let e = r.entry?;
            let mut row = vec![r.tool.id.clone(), r.shown_versions().0.to_string()];
            if checked {
                row.push(match r.shown_versions().1 {
                    Some(_) if !r.outdated() => "up to date".to_string(),
                    Some(l) => l.to_string(),
                    None => "unknown".to_string(),
                });
            }
            row.push(output::fmt_timestamp(&e.installed_at));
            row.push(e.method.clone());
            row.push(if e.pinned { "yes" } else { "" }.to_string());
            Some(row)
        })
        .collect();

    let widths: Vec<usize> = (0..header.len())
        .map(|c| {
            table
                .iter()
                .map(|row| visual(&row[c]))
                .chain([header[c].len()])
                .max()
                .unwrap_or(0)
        })
        .collect();

    output::print_section_header("Installed Tools");
    eprintln!();
    let head: Vec<String> = header
        .iter()
        .zip(&widths)
        .map(|(h, w)| {
            let h = if colored {
                style(*h).bold().to_string()
            } else {
                h.to_string()
            };
            output::pad_to(&h, *w)
        })
        .collect();
    eprintln!("  {}", head.join("  ").trim_end());
    for row in &table {
        let line: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(c, w)| output::pad_to(c, *w))
            .collect();
        eprintln!("  {}", line.join("  ").trim_end());
    }
}

// ─── Summary footer ─────────────────────────────────────────────────────────

fn print_summary(rows: &[Row], group_filter: Option<&Group>, checked: bool, colored: bool) {
    let count = |s: Status| rows.iter().filter(|r| r.status == s).count();
    let installed = count(Status::Installed);
    let system = count(Status::System);
    let broken = count(Status::Broken);
    let pinned = rows.iter().filter(|r| r.pinned()).count();
    let outdated = rows.iter().filter(|r| r.outdated()).count();

    let paint =
        |n: usize,
         label: &str,
         f: fn(console::StyledObject<String>) -> console::StyledObject<String>| {
            let s = format!("{n} {label}");
            if colored && n > 0 {
                f(style(s)).to_string()
            } else {
                s
            }
        };

    let mut parts = vec![
        format!("{} tool{}", rows.len(), plural(rows.len())),
        paint(installed, "installed", |s| s.green()),
    ];
    if checked {
        parts.push(paint(outdated, "outdated", |s| s.yellow().bold()));
    }
    if pinned > 0 {
        parts.push(paint(pinned, "pinned", |s| s.magenta()));
    }
    if system > 0 {
        parts.push(paint(system, "from system", |s| s.cyan()));
    }
    if broken > 0 {
        parts.push(paint(broken, "missing (run dot doctor)", |s| {
            s.red().bold()
        }));
    }
    let mut line = parts.join(output::sep());
    if let Some(g) = group_filter {
        line.push_str(&format!("  (group '{}')", g.name()));
    }
    eprintln!("\n{line}");

    let hint = if checked && outdated > 0 {
        Some(format!(
            "Run 'dot upgrade' to update {outdated} tool{}.",
            plural(outdated)
        ))
    } else if !checked && installed > 0 {
        Some("Run 'dot list --check' to look for updates.".to_string())
    } else {
        None
    };
    if let Some(h) = hint {
        if colored {
            eprintln!("{}", style(h).dim());
        } else {
            eprintln!("{h}");
        }
    }
    eprintln!();
}

// ─── Helpers ────────────────────────────────────────────────────────────────

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// Visible width, ignoring ANSI escapes.
fn visual(s: &str) -> usize {
    console::measure_text_width(s)
}

fn is_system_installed(id: &str) -> bool {
    if let Some(found) = crate::util::find_in_path(id) {
        !found.contains(".local/bin")
    } else {
        false
    }
}

fn truncate_desc(desc: &str, max_visual: usize) -> String {
    if desc.len() <= max_visual {
        return desc.to_string();
    }
    // Walk back to find a word boundary
    let mut end = max_visual.saturating_sub(1);
    while end > 0 && !desc.is_char_boundary(end) {
        end -= 1;
    }
    let cut = if end > 0 {
        let mut space_pos = end;
        while space_pos > 0 && !desc.as_bytes()[space_pos].is_ascii_whitespace() {
            space_pos -= 1;
        }
        if space_pos == 0 {
            end
        } else {
            space_pos
        }
    } else {
        end
    };
    format!("{}…", &desc[..cut])
}

pub fn parse_group(name: &str) -> Option<Group> {
    match name {
        "k8s" => Some(Group::K8s),
        "cloud" => Some(Group::Cloud),
        "iac" => Some(Group::Iac),
        "containers" => Some(Group::Containers),
        "utils" => Some(Group::Utils),
        "terminal" => Some(Group::Terminal),
        "cm" => Some(Group::Cm),
        "security" => Some(Group::Security),
        "dev" => Some(Group::Dev),
        "ai" => Some(Group::Ai),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_version_trims_distro_epoch_and_release() {
        assert_eq!(display_version("5:6.2.0-1.fc45"), "6.2.0");
        assert_eq!(display_version("1:2.43.0-1ubuntu7"), "2.43.0");
        assert_eq!(display_version("6.2.0-1.fc45"), "6.2.0");
    }

    #[test]
    fn display_version_keeps_upstream_versions() {
        assert_eq!(display_version("1.27.4"), "1.27.4");
        assert_eq!(display_version("2.0.0-rc1"), "2.0.0-rc1");
        assert_eq!(display_version("1.0.0-beta.2"), "1.0.0-beta.2");
        assert_eq!(display_version(""), "");
    }

    #[test]
    fn shown_versions_keeps_release_only_bumps_visible() {
        let tools = crate::repository::loader::load_builtin_tools().unwrap();
        let check = |installed: &str, latest: &str| Row {
            tool: &tools[0],
            status: Status::Installed,
            entry: None,
            check: Some(UpdateCheck {
                installed: installed.to_string(),
                latest: Some(latest.to_string()),
            }),
        };
        let r = check("5:6.2.0-1.fc45", "5:6.2.0-2.fc45");
        assert_eq!(
            r.shown_versions(),
            ("5:6.2.0-1.fc45", Some("5:6.2.0-2.fc45"))
        );
        let r = check("5:6.2.0-1.fc45", "5:6.3.0-1.fc45");
        assert_eq!(r.shown_versions(), ("6.2.0", Some("6.3.0")));
    }

    #[test]
    fn truncate_desc_fits_within_max() {
        assert_eq!(truncate_desc("hello world", 20), "hello world");
    }

    #[test]
    fn truncate_desc_exact_length_not_truncated() {
        assert_eq!(truncate_desc("hello world", 11), "hello world");
    }

    #[test]
    fn truncate_desc_breaks_at_word_boundary() {
        // "hello world foo" - last space before index 10 is at 5
        assert_eq!(truncate_desc("hello world foo", 10), "hello…");
    }

    #[test]
    fn truncate_desc_hard_cuts_when_no_space() {
        // no spaces in "abcdefghij", cuts at char boundary
        assert_eq!(truncate_desc("abcdefghij", 6), "abcde…");
    }
}
