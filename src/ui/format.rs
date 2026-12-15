//! Machine-readable output for `--output json|yaml|tsv`.
//!
//! Human output goes to stderr; these formats go to stdout so they can be piped
//! into `jq`, `yq`, `cut` or `awk` without the decorations getting in the way.

use clap::ValueEnum;
use serde_json::Value;
use std::io::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum OutputFormat {
    /// Human-readable output (default)
    #[default]
    Table,
    /// JSON, pretty-printed
    Json,
    /// YAML
    Yaml,
    /// Tab-separated values with a header row
    Tsv,
}

impl OutputFormat {
    pub fn is_table(self) -> bool {
        self == OutputFormat::Table
    }
}

/// Print a list of records. `tsv_columns` names the record fields (in order)
/// that make up the TSV columns; JSON and YAML print every field.
pub fn emit_list(
    format: OutputFormat,
    records: &[Value],
    tsv_columns: &[&str],
) -> anyhow::Result<()> {
    let text = match format {
        OutputFormat::Table => return Ok(()),
        OutputFormat::Json => {
            let mut s = serde_json::to_string_pretty(records)?;
            s.push('\n');
            s
        }
        OutputFormat::Yaml => {
            if records.is_empty() {
                "[]\n".to_string()
            } else {
                to_yaml(&Value::Array(records.to_vec()))
            }
        }
        OutputFormat::Tsv => to_tsv(records, tsv_columns),
    };
    write_stdout(&text)
}

/// Print a single record (JSON/YAML as an object, TSV as one row).
pub fn emit_one(format: OutputFormat, record: &Value, tsv_columns: &[&str]) -> anyhow::Result<()> {
    let text = match format {
        OutputFormat::Table => return Ok(()),
        OutputFormat::Json => {
            let mut s = serde_json::to_string_pretty(record)?;
            s.push('\n');
            s
        }
        OutputFormat::Yaml => to_yaml(record),
        OutputFormat::Tsv => to_tsv(std::slice::from_ref(record), tsv_columns),
    };
    write_stdout(&text)
}

/// Write to stdout, treating a closed pipe (`dot list -o tsv | head`) as success.
fn write_stdout(text: &str) -> anyhow::Result<()> {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|_| out.flush()) {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        other => Ok(other?),
    }
}

// ─── TSV ─────────────────────────────────────────────────────────────────────

fn to_tsv(records: &[Value], columns: &[&str]) -> String {
    let mut out = columns.join("\t");
    out.push('\n');
    for r in records {
        let row: Vec<String> = columns
            .iter()
            .map(|c| tsv_cell(r.get(*c).unwrap_or(&Value::Null)))
            .collect();
        out.push_str(&row.join("\t"));
        out.push('\n');
    }
    out
}

fn tsv_cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.replace(['\t', '\n', '\r'], " "),
        Value::Array(items) => items.iter().map(tsv_cell).collect::<Vec<_>>().join(","),
        Value::Object(_) => tsv_cell(&Value::String(v.to_string())),
        other => other.to_string(),
    }
}

// ─── YAML ────────────────────────────────────────────────────────────────────
//
// A small emitter for the JSON data model, so we don't pull in a YAML crate just
// to print. Strings are always double-quoted using JSON escaping, which is valid
// YAML and sidesteps every implicit-typing trap (`no`, `1.10`, `null`, ...).

pub fn to_yaml(v: &Value) -> String {
    let mut out = String::new();
    match v {
        Value::Object(m) if !m.is_empty() => write_yaml_map(&mut out, m, 0),
        Value::Array(a) if !a.is_empty() => write_yaml_seq(&mut out, a, 0),
        scalar => {
            out.push_str(&yaml_inline(scalar));
            out.push('\n');
        }
    }
    out
}

fn yaml_inline(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()),
        Value::Array(_) => "[]".to_string(),
        Value::Object(_) => "{}".to_string(),
    }
}

fn is_nested(v: &Value) -> bool {
    match v {
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
        _ => false,
    }
}

fn yaml_key(k: &str) -> String {
    let plain = !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if plain {
        k.to_string()
    } else {
        serde_json::to_string(k).unwrap_or_default()
    }
}

fn write_yaml_map(out: &mut String, m: &serde_json::Map<String, Value>, indent: usize) {
    let pad = " ".repeat(indent);
    for (k, v) in m {
        out.push_str(&pad);
        out.push_str(&yaml_key(k));
        out.push(':');
        match v {
            Value::Object(inner) if !inner.is_empty() => {
                out.push('\n');
                write_yaml_map(out, inner, indent + 2);
            }
            Value::Array(items) if !items.is_empty() => {
                out.push('\n');
                write_yaml_seq(out, items, indent + 2);
            }
            scalar => {
                out.push(' ');
                out.push_str(&yaml_inline(scalar));
                out.push('\n');
            }
        }
    }
}

fn write_yaml_seq(out: &mut String, items: &[Value], indent: usize) {
    let pad = " ".repeat(indent);
    for item in items {
        if is_nested(item) {
            // Render the item one level deeper, then put the "- " marker in place
            // of the first line's indentation: `  key: v` becomes `- key: v`.
            let mut nested = String::new();
            match item {
                Value::Object(m) => write_yaml_map(&mut nested, m, indent + 2),
                Value::Array(a) => write_yaml_seq(&mut nested, a, indent + 2),
                _ => unreachable!(),
            }
            out.push_str(&pad);
            out.push_str("- ");
            out.push_str(&nested[indent + 2..]);
        } else {
            out.push_str(&pad);
            out.push_str("- ");
            out.push_str(&yaml_inline(item));
            out.push('\n');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn yaml_flat_map_keeps_key_order_and_quotes_strings() {
        let v = json!({"id": "helm", "version": "3.14.0", "pinned": false, "latest": null});
        assert_eq!(
            to_yaml(&v),
            "id: \"helm\"\nversion: \"3.14.0\"\npinned: false\nlatest: null\n"
        );
    }

    #[test]
    fn yaml_list_of_maps_with_nested_values() {
        let v = json!([
            {"id": "a", "groups": ["k8s", "security"], "aliases": []},
            {"id": "b", "installed": {"version": "1.0"}}
        ]);
        assert_eq!(
            to_yaml(&v),
            "- id: \"a\"\n  groups:\n    - \"k8s\"\n    - \"security\"\n  aliases: []\n\
             - id: \"b\"\n  installed:\n    version: \"1.0\"\n"
        );
    }

    #[test]
    fn yaml_escapes_special_characters() {
        let v = json!({"d": "say \"hi\"\nbye"});
        assert_eq!(to_yaml(&v), "d: \"say \\\"hi\\\"\\nbye\"\n");
    }

    #[test]
    fn yaml_odd_keys_are_quoted() {
        let v = json!({"a b": 1});
        assert_eq!(to_yaml(&v), "\"a b\": 1\n");
    }

    #[test]
    fn tsv_has_header_and_flattens_values() {
        let rows = vec![
            json!({"id": "helm", "groups": ["k8s", "utils"], "version": null, "pinned": true}),
            json!({"id": "x", "groups": [], "version": "1\t2", "pinned": false}),
        ];
        assert_eq!(
            to_tsv(&rows, &["id", "version", "pinned", "groups"]),
            "id\tversion\tpinned\tgroups\nhelm\t\ttrue\tk8s,utils\nx\t1 2\tfalse\t\n"
        );
    }
}
