//! Offline text from the same feature articles as the website manual.
//! The fixed markup belongs to this repository. No HTML is rendered and
//! opening a topic never loads an image, follows a link or runs a command.
use std::sync::LazyLock;

const SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../website/manual.html"
));
const ARTICLE: &str = r#"<article class="manual-entry" id="feature-"#;

pub(super) struct Entry {
    id: &'static str,
    aliases: &'static str,
    pub(super) title: String,
    pub(super) location: String,
    pub(super) description: String,
    pub(super) steps: Vec<String>,
    pub(super) command: String,
    pub(super) note: String,
}

static ENTRIES: LazyLock<Vec<Entry>> =
    LazyLock::new(|| SOURCE.split(ARTICLE).skip(1).filter_map(parse).collect());

/// Prefer a registry ID. Several workbenches have different tools with the
/// same label, so never guess between multiple matches.
pub(super) fn lookup(key: &str) -> Option<&'static Entry> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    if let Some(entry) = ENTRIES.iter().find(|e| e.id.eq_ignore_ascii_case(key)) {
        return Some(entry);
    }
    let mut matches = ENTRIES.iter().filter(|e| {
        e.title.eq_ignore_ascii_case(key)
            || e.aliases
                .split(',')
                .any(|alias| alias.trim().eq_ignore_ascii_case(key))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn parse(article: &'static str) -> Option<Entry> {
    let (body, _) = article.split_once("</article>")?;
    let (id, rest) = body.split_once('"')?;
    let aliases = rest.split_once("data-aliases=\"")?.1.split_once('"')?.0;
    let title = plain(rest.split_once("<h3>")?.1.split_once("</h3>")?.0);
    let (location, content) = rest
        .split_once(r#"<p class="manual-location">"#)?
        .1
        .split_once("</p>")?;
    let (instructions, example) =
        content.split_once(r#"<h3 class="manual-subheading">Tool in use</h3>"#)?;
    // Only the instructional list contains steps. The command field list
    // further down the page contains values from one example project.
    let (description, list) = instructions
        .split_once("<ol>")
        .unwrap_or((instructions, ""));
    let steps = list
        .split("<li>")
        .skip(1)
        .filter_map(|line| line.split_once("</li>").map(|(text, _)| plain(text)))
        .collect();
    let command = example
        .split_once(r#"class="command-example""#)?
        .1
        .split_once("<code>")?
        .1
        .split_once("</code>")?
        .0;
    let note = example
        .split_once(r#"<p class="command-note">"#)?
        .1
        .split_once("</p>")?
        .0;
    Some(Entry {
        id,
        aliases,
        title,
        location: plain(location),
        description: plain(description),
        steps,
        command: plain(command),
        note: plain(note),
    })
}

/// Keep paragraph boundaries, keyboard shortcuts and preformatted examples
/// while discarding inline formatting from the authored manual.
fn plain(html: &str) -> String {
    let mut text = String::new();
    for piece in html.split('<') {
        if let Some((tag, tail)) = piece.split_once('>') {
            match tag {
                "/p" | "/pre" | "/h3" => text.push_str("\n\n"),
                "/tr" => text.push('\n'),
                "td" | "th scope=\"col\"" if !text.ends_with('\n') => text.push_str(" · "),
                _ => {}
            }
            text.push_str(tail.trim_matches(['\n', '\r']));
        } else {
            text.push_str(piece);
        }
    }
    text.trim()
        .replace("&#96;", "`")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_website_article_has_an_offline_topic() {
        assert_eq!(ENTRIES.len(), SOURCE.matches(ARTICLE).count());
        for entry in ENTRIES.iter() {
            assert!(
                std::ptr::eq(lookup(entry.id).unwrap(), entry),
                "{}",
                entry.id
            );
            for text in [
                &entry.title,
                &entry.location,
                &entry.description,
                &entry.command,
                &entry.note,
            ] {
                assert!(
                    !text.is_empty() && !text.contains("<code>"),
                    "{}: {text}",
                    entry.id
                );
            }
        }
    }

    #[test]
    fn ids_disambiguate_tools_and_instruction_lists_exclude_command_fields() {
        let primitive = lookup("box").unwrap();
        assert_eq!(primitive.steps.len(), 3);
        assert!(primitive.steps[0].contains("Width along U"));
        assert_ne!(primitive.location, lookup("wood-box").unwrap().location);
        assert_eq!(lookup("rect").unwrap().id, "rectangle");
        assert!(lookup("Linear pattern").is_none());
        assert!(lookup("no-such-tool").is_none());
        assert!(
            lookup("new-sketch")
                .unwrap()
                .description
                .contains("Move a whole sketch")
        );
        assert!(lookup("shortcuts").unwrap().description.contains("Ctrl+F"));
        assert!(lookup("command-line").unwrap().description.contains("(`)"));
    }
}
