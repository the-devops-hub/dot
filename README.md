# dot - The DevOps Toolbox

A single-binary CLI that installs and manages your DevOps tools - helm, kubectl,
terraform, trivy and more - with shell completions and aliases wired up automatically.

## Why does this exist?

Great question. You probably shouldn't use this. You have options:

- **[Homebrew](https://brew.sh)** - works great, as long as you enjoy waiting for Ruby to update
  `libiconv` before you can install `kubectl`
- **[Nix / NixOS](https://nixos.org)** - the correct answer, assuming you have a week to write the
  derivation and a therapist on retainer
- **[webi](https://webinstall.dev)** - genuinely good, but then you'd have nothing to complain about at
  standup
- **[mise](https://mise.jdx.dev) / [asdf](https://asdf-vm.com)** - excellent if your team already agrees on a version manager,
  which they don't
- **manual `curl | tar | mv`** - this is just `dot install` with extra steps

`dot` exists because sometimes you just want to run one command on a fresh VM,
get `kubectl`, `helm`, `terraform` and their completions, and go back to
actually doing your job.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/the-devops-hub/dot/main/install.sh | sh
```

Restart your shell (or `source ~/.zshrc` / `source ~/.config/fish/config.fish`), then:

```sh
dot install helm
dot install --group k8s
dot install --group all     # everything, no regrets
```

## Commands

```sh
dot list                    # all tools, grouped, with status and a summary line
dot list -g k8s             # filter by group
dot list --check            # also look up newer versions (marks them with ↑)
dot list -l                 # installed tools with version, date and method
dot search prom             # search by name, group, or description
dot info terraform          # version, homepage, install details
dot outdated                # which installed tools have newer versions

dot install <tool>          # install a tool
dot install -g <group>      # install a whole group
dot install helm --version 3.14.0   # pin to a specific version

dot upgrade                 # upgrade everything
dot upgrade <tool>          # upgrade one tool
dot uninstall <tool>        # remove a tool

dot pin <tool>              # hold a tool at its current version
dot unpin <tool>            # resume automatic upgrades

dot update                  # update dot itself
dot doctor                  # health check - shell integration, PATH, completions
```

### Scripting

`list`, `outdated` and `info` accept `-o json|yaml|tsv`. Machine output goes to
stdout and the usual human output is skipped, so it pipes cleanly:

```sh
dot list -o json | jq -r '.[] | select(.status == "installed") | .id'
dot list --check -o json | jq '.[] | select(.outdated)'
dot outdated -o tsv | cut -f1,3
dot info helm -o yaml
```

In `dot list`, `status` is one of `installed`, `system` (on PATH but not managed by
dot), `local` (in `~/.local/bin` but untracked) or `not_installed`. `latest` and
`outdated` are `null` unless you pass `--check`.

## Groups

| Group        | Examples                                                         |
| ------------ | ---------------------------------------------------------------- |
| `k8s`        | kubectl, helm, k9s, argocd, kubelogin, kubens, kubeseal, krr, kube-linter |
| `iac`        | terraform, opentofu, terragrunt, tflint, hcledit, terraform-docs |
| `cloud`      | aws, gcloud, oci, az                                             |
| `containers` | podman, podman-compose                                           |
| `cm`         | ansible, gh, lazygit                                             |
| `security`   | trivy, vault, checkov, kube-linter                               |
| `utils`      | jq, yq, tldr, btop                                               |
| `terminal`   | starship                                                         |
| `dev`        | rust, go, zig                                                    |
| `ai`         | claude, opencode, llmfit                                         |
| `all`        | everything above                                                 |

## Shell integration

After installing a tool, dot writes completions and aliases to a shell integration
file sourced from your RC. Aliases like `k` (kubectl) and `tf` (terraform) get
completion delegation, so tab-complete works on the alias too.

Supported shells: bash, zsh, fish.

## Build from source

Requires [Rust](https://rustup.rs/) (stable).

```sh
git clone https://github.com/the-devops-hub/dot
cd dot
cargo build --release
cp target/release/dot ~/.local/bin/dot
```

## License

[MIT](LICENSE)
