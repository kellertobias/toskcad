//! Generate the registry and manual inventory with cargo run --example command_coverage.
use multicad_ui::registry::Registry;
use std::collections::{BTreeMap, BTreeSet};

fn manual_samples() -> BTreeMap<&'static str, (&'static str, usize)> {
    include_str!("../../../website/manual.html")
        .split("<article class=\"manual-entry\" id=\"feature-")
        .skip(1)
        .map(|section| {
            let id = section.split('"').next().unwrap();
            let body = section.split("</article>").next().unwrap();
            let sample = body
                .split_once("class=\"command-example\"")
                .unwrap()
                .1
                .split_once("<code>")
                .unwrap()
                .1
                .split_once("</code>")
                .unwrap()
                .0;
            let fields = body
                .split_once("<details class=\"command-fields\">")
                .map_or(0, |(_, fields)| fields.matches("<li>").count());
            (id, (sample, fields))
        })
        .collect()
}

fn main() {
    let registry = Registry::default();
    let manual: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../../../tools/manual-recipes.json")).unwrap();
    let ids: BTreeSet<_> = registry
        .tools
        .iter()
        .map(|t| t.id)
        .chain(manual.iter().map(|r| r["id"].as_str().unwrap()))
        .collect();
    let samples = manual_samples();
    println!("# Command coverage\n");
    println!(
        "Generated with `cargo run --locked -p multicad-ui --example command_coverage`. Manual links include prerequisites, examples and the captured field values for that project. The field count covers named editable inputs and choices visible in the example. For conditional fields, current values, toggle state and unlabelled inputs, run `controls` after changing the tool or selection. Use the printed #ID if labels repeat.\n"
    );
    println!(
        "A direct argument is a value supplied on the command itself. Forms also accept subsequent `set FIELD = VALUE`, `choose MENU = OPTION` and `press LABEL` commands. Check `preview` before `apply` or `discard`. Commands that commit immediately are identified in the manual. A registered command or a captured field alone does not establish a successful transaction.\n"
    );
    println!(
        "To refresh the inventory, run `cargo run --locked -p multicad-ui --example project_shell_review -- tools/manual-recipes.json AUDIT_DIR --command-audit` from the repository root, then `node tools/command-guide.mjs AUDIT_DIR` before regenerating this table. The replay runs registry invocations on the command channel. It also uses setup fixtures, view selections and UI actions.\n"
    );
    println!(
        "| ID | Workspace | Direct arguments | Syntax | Selection | Manual example | Fields |\n|---|---|---|---|---|---|---|"
    );
    for id in ids {
        let topic = manual.iter().find(|r| r["id"] == id);
        let (example, count) = samples.get(id).copied().unwrap_or(("", 0));
        let link = if topic.is_some() {
            format!("[{id}](../website/manual.html#feature-{id})")
        } else {
            id.into()
        };
        let tool = registry
            .tool(id)
            .or_else(|| registry.resolve(example.split_whitespace().next()?))
            .unwrap_or_else(|| panic!("Missing command {id}"));
        let workspace = topic.map_or_else(
            || {
                registry
                    .location(tool.action)
                    .map_or("Shared", |(mode, _)| mode.title())
            },
            |row| row["mode"].as_str().unwrap(),
        );
        let values = if tool.accepts_values() { "Yes" } else { "No" };
        let syntax = tool.syntax().replace('|', "\\|");
        let selection = tool.selection_help().replace('|', "\\|");
        let example = if example.is_empty() {
            String::new()
        } else {
            format!("`{example}`")
        };
        println!(
            "| {link} | {workspace} | {values} | `{syntax}` | {selection} | {example} | {count} |"
        );
    }
}
