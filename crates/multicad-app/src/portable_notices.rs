use std::io::{self, Write};

pub fn write(mut output: impl Write) -> Result<(), String> {
    write_notices(&mut output).map_err(|error| error.to_string())
}

fn write_notices(output: &mut impl Write) -> io::Result<()> {
    if !crate::portable_resources::embedded() {
        output.write_all(include_bytes!("../../../LICENSE"))?;
        return writeln!(
            output,
            "\nThird-party notices are in the packaged Resources folder."
        );
    }
    let files = crate::portable_resources::files();
    for (name, bytes) in files.iter().filter(|(name, _)| notice(name)) {
        writeln!(output, "\n[{name}]")?;
        writeln!(output, "{}", String::from_utf8_lossy(bytes))?;
    }
    Ok(())
}

fn notice(name: &str) -> bool {
    matches!(name, "LICENSE" | "third-party.json" | "library/README.md")
        || name.starts_with("third-party/")
        || (name.starts_with("library/sources/")
            && name.rsplit('/').next().is_some_and(|file| {
                let file = file.to_ascii_lowercase();
                ["notice", "copying", "license", "licence", "copyright"]
                    .iter()
                    .any(|marker| file.contains(marker))
            }))
}
