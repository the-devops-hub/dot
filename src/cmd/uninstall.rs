use crate::platform::Shell;
use crate::shell as shell_mod;
use crate::state::State;
use crate::tool::Tool;
use crate::ui::output;
use clap::Args;

#[derive(Debug, Args)]
pub struct UninstallArgs {
    /// Tool ID(s) to uninstall
    #[arg(required = true)]
    pub tools: Vec<String>,
}

pub fn run(args: &UninstallArgs, state: &mut State, tools: &[Tool]) -> anyhow::Result<()> {
    let total = args.tools.len();
    for (i, id) in args.tools.iter().enumerate() {
        if total > 1 {
            output::print_item_header(i + 1, total, id);
        }
        uninstall_one(id, state, tools);
    }
    Ok(())
}

fn uninstall_one(id: &str, state: &mut State, tools: &[Tool]) {
    if let Err(e) = uninstall_one_inner(id, state, tools) {
        eprintln!("  Error uninstalling {id}: {e:#}");
    }
}

fn uninstall_one_inner(id: &str, state: &mut State, tools: &[Tool]) -> anyhow::Result<()> {
    if !state.is_installed(id) {
        // Check if it's a known tool
        let known = tools.iter().any(|t| t.id == id);
        if !known {
            output::print_unknown_tool(id);
        } else {
            output::print_error(&format!("'{id}' is not installed"));
        }
        return Ok(());
    }

    let method = state
        .get_entry(id)
        .map(|e| e.method.clone())
        .unwrap_or_default();

    // Remove binary (skip for system_package)
    if method != "system_package" {
        let home = dirs::home_dir().unwrap_or_default();
        let local_bin = home.join(".local/bin");
        let bin_path = local_bin.join(id);
        if bin_path.exists() {
            output::print_step_start("Removing binary", bin_path.to_str().unwrap_or(""));
            let _ = std::fs::remove_file(&bin_path);
        }
        // Remove any extra symlinks (kubectl plugin names, etc.). A broken
        // symlink reports `exists() == false`, so check symlink metadata.
        if let Some(tool) = tools.iter().find(|t| t.id == id) {
            for link_name in tool.strategy.extra_bin_links() {
                let link_path = local_bin.join(link_name);
                if link_path.symlink_metadata().is_ok() {
                    let _ = std::fs::remove_file(&link_path);
                }
            }
        }
    }

    // Remove shell section
    let shell = Shell::detect();
    let had_shell_hook = tools
        .iter()
        .any(|t| t.id == id && (t.shell_completions.is_some() || t.shell_hooks.is_some()));
    if shell != Shell::Unknown {
        let _ = shell_mod::remove_section(shell, id);
    }

    // Remove from state
    state.remove_tool(id)?;
    state.save()?;

    eprintln!("  Uninstalled {id}");
    if had_shell_hook {
        eprintln!("  Note: restart your shell to fully apply this in your current terminal");
    }
    Ok(())
}
