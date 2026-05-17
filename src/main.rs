use anyhow::Result;
use clap::Parser;

use tu::cli::Cli;
use tu::{Config, execute, render, render_skips};

fn main() -> Result<()> {
    let cli = Cli::parse();
    let config = Config::from_cli(cli)?;
    let report = execute(&config)?;
    let stdout = render(&config, &report)?;
    print!("{stdout}");

    if let Some(stderr) = render_skips(&config, &report) {
        eprint!("{stderr}");
    }

    Ok(())
}
