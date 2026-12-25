// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep existing MCP commands working from the old in-bundle executable path.
use std::{env, io, os::unix::process::CommandExt, process::Command};

fn main() -> io::Result<()> {
    let binary = env::current_exe()?.with_file_name("toskcad");
    Err(Command::new(binary).args(env::args_os().skip(1)).exec())
}
