use assert_cmd::Command;
use predicates::prelude::*;

fn dot() -> Command {
    Command::cargo_bin("dot").unwrap()
}

// ─── help / version ──────────────────────────────────────────────────────────

#[test]
fn help_exits_zero() {
    dot().arg("--help").assert().success();
}

#[test]
fn version_exits_zero() {
    dot().arg("--version").assert().success();
}

#[test]
fn version_contains_semver() {
    dot()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::is_match(r"\d+\.\d+\.\d+").unwrap());
}

// ─── list ────────────────────────────────────────────────────────────────────

#[test]
fn list_exits_zero() {
    dot().arg("list").assert().success();
}

#[test]
fn list_shows_known_tools() {
    dot()
        .arg("list")
        .assert()
        .success()
        .stderr(predicate::str::contains("kubectl"))
        .stderr(predicate::str::contains("helm"))
        .stderr(predicate::str::contains("terraform"));
}

#[test]
fn list_group_filter_k8s_excludes_terraform() {
    dot()
        .args(["list", "-g", "k8s"])
        .assert()
        .success()
        .stderr(predicate::str::contains("kubectl"))
        .stderr(predicate::str::contains("terraform").not());
}

#[test]
fn list_group_filter_cloud_includes_az() {
    dot()
        .args(["list", "-g", "cloud"])
        .assert()
        .success()
        .stderr(predicate::str::contains("aws"))
        .stderr(predicate::str::contains("gcloud"))
        .stderr(predicate::str::contains("oci"))
        .stderr(predicate::str::is_match(r"(?m)^  \S+\s+az\s").unwrap());
}

#[test]
fn list_unknown_group_prints_error() {
    dot()
        .args(["list", "-g", "doesnotexist"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Unknown group"));
}

#[test]
fn list_shows_group_sections_and_summary() {
    dot()
        .args(["list", "-g", "k8s"])
        .assert()
        .success()
        .stderr(predicate::str::is_match(r"(?m)^==> k8s  \d+/\d+ installed$").unwrap())
        .stderr(predicate::str::is_match(r"(?m)^\d+ tools \| \d+ installed").unwrap());
}

#[test]
fn list_tags_extra_groups() {
    // hadolint is in containers and security; filtered to security it shows
    // under that section with its other group tagged.
    dot()
        .args(["list", "-g", "security"])
        .assert()
        .success()
        .stderr(predicate::str::contains("hadolint"))
        .stderr(predicate::str::contains("[+containers]"));
}

#[test]
fn list_json_is_valid_and_on_stdout() {
    let out = dot()
        .args(["list", "-g", "k8s", "-o", "json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let arr = v.as_array().unwrap();
    assert!(arr.iter().any(|t| t["id"] == "kubectl"));
    assert!(arr
        .iter()
        .all(|t| t["groups"].as_array().unwrap().iter().any(|g| g == "k8s")));
    let first = &arr[0];
    for key in ["id", "status", "version", "pinned", "groups", "description"] {
        assert!(first.get(key).is_some(), "missing key {key}");
    }
}

#[test]
fn list_tsv_has_header_and_rows() {
    dot()
        .args(["list", "-g", "iac", "-o", "tsv"])
        .assert()
        .success()
        .stdout(predicate::str::starts_with(
            "id\tstatus\tversion\tlatest\toutdated\tpinned\tgroups\tdescription\n",
        ))
        .stdout(predicate::str::is_match(r"(?m)^terraform\t").unwrap());
}

#[test]
fn list_yaml_is_a_sequence() {
    dot()
        .args(["list", "-g", "iac", "-o", "yaml"])
        .assert()
        .success()
        .stdout(predicate::str::is_match(r#"(?m)^- id: "terraform"$"#).unwrap());
}

#[test]
fn list_unknown_group_with_json_fails() {
    dot()
        .args(["list", "-g", "doesnotexist", "-o", "json"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Unknown group"));
}

// ─── groups ──────────────────────────────────────────────────────────────────

#[test]
fn groups_exits_zero() {
    dot().arg("groups").assert().success();
}

#[test]
fn groups_lists_all_categories() {
    dot()
        .arg("groups")
        .assert()
        .success()
        .stderr(predicate::str::contains("k8s"))
        .stderr(predicate::str::contains("security"))
        .stderr(predicate::str::contains("iac"));
}

// ─── search ──────────────────────────────────────────────────────────────────

#[test]
fn search_exits_zero_with_results() {
    dot().args(["search", "helm"]).assert().success();
}

#[test]
fn search_helm_returns_helm() {
    dot()
        .args(["search", "helm"])
        .assert()
        .success()
        .stderr(predicate::str::contains("helm"));
}

#[test]
fn search_azure_returns_az() {
    dot()
        .args(["search", "azure"])
        .assert()
        .success()
        .stderr(predicate::str::is_match(r"(?m)^az\s").unwrap());
}

#[test]
fn search_k8s_returns_kubectl_and_k9s() {
    dot()
        .args(["search", "k8s"])
        .assert()
        .success()
        .stderr(predicate::str::contains("kubectl"))
        .stderr(predicate::str::contains("k9s"));
}

#[test]
fn search_no_query_prints_error() {
    dot()
        .arg("search")
        .assert()
        .success()
        .stderr(predicate::str::contains("no query"));
}

#[test]
fn search_unknown_term_prints_no_match() {
    dot()
        .args(["search", "xyzzy-no-such-tool-ever"])
        .assert()
        .success()
        .stderr(
            predicate::str::contains("No tools match")
                .or(predicate::str::contains("No exact match")),
        );
}

// ─── info ────────────────────────────────────────────────────────────────────

#[test]
fn info_known_tool_exits_zero() {
    dot().args(["info", "helm"]).assert().success();
}

#[test]
fn info_known_tool_shows_homepage() {
    dot()
        .args(["info", "helm"])
        .assert()
        .success()
        .stderr(predicate::str::contains("helm.sh").or(predicate::str::contains("Homepage")));
}

#[test]
fn info_unknown_tool_shows_error() {
    dot()
        .args(["info", "no-such-tool-xyzzy"])
        .assert()
        .success()
        .stderr(predicate::str::contains("unknown tool"));
}

#[test]
fn info_json_has_tool_fields() {
    let out = dot().args(["info", "helm", "-o", "json"]).output().unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["id"], "helm");
    assert_eq!(v["homepage"], "https://helm.sh");
    assert!(v["aliases"].as_array().unwrap().iter().any(|a| a == "h"));
}

#[test]
fn info_unknown_tool_with_json_fails() {
    dot()
        .args(["info", "no-such-tool-xyzzy", "-o", "json"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty());
}

#[test]
fn output_rejects_unknown_format() {
    dot()
        .args(["list", "-o", "xml"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid value"));
}
