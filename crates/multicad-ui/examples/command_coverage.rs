//! Generate the registry and manual inventory with cargo run --example command_coverage.
use multicad_ui::registry::Registry;
use std::collections::BTreeSet;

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
    println!("# Command coverage\n");
    println!(
        "Generated with `cargo run --locked -p multicad-ui --example command_coverage`. The table lists every registry token and manual topic. The values column records whether the command accepts arguments. A launcher alone does not establish a complete keyboard workflow.\n"
    );
    println!("| ID | Workspace | Values | Syntax | Selection |\n|---|---|---|---|---|");
    for id in ids {
        let topic = manual.iter().find(|r| r["id"] == id);
        let link = if topic.is_some() {
            format!("[{id}](../website/manual.html#feature-{id})")
        } else {
            id.into()
        };
        let Some(tool) = registry.tool(id) else {
            println!(
                "| {link} | {} | — | Manual topic | |",
                topic.unwrap()["mode"].as_str().unwrap()
            );
            continue;
        };
        let workspace = registry
            .location(tool.action)
            .map_or("Shared", |(mode, _)| mode.title());
        let values = if tool.accepts_values() { "Yes" } else { "No" };
        let syntax = tool.syntax().replace('|', "\\|");
        let selection = tool.selection_help().replace('|', "\\|");
        println!("| {link} | {workspace} | {values} | `{syntax}` | {selection} |");
    }
}
