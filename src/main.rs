mod collector;
mod model;
mod report;
mod scoring;
mod tui;

use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "hdscourge",
    version,
    about = "Native Linux TUI hard drive & SSD health monitor inspired by Hard Disk Sentinel"
)]
struct Cli {
    /// Print a compact drive health summary table and exit
    #[arg(long)]
    summary: bool,

    /// Print full machine-readable JSON snapshot and exit
    #[arg(long)]
    json: bool,

    /// Export a full health report to a .txt or .json file and exit
    #[arg(long, value_name = "PATH")]
    export: Option<PathBuf>,

    /// Print a minimal scoped sudoers rule for passwordless smartctl access
    #[arg(long)]
    print_sudoers: bool,

    /// Filter to a single device (e.g. /dev/nvme0n1 or nvme0n1)
    #[arg(short, long, value_name = "DEVICE")]
    device: Option<String>,

    /// Full S.M.A.R.T. refresh interval in seconds while TUI is open
    #[arg(long, default_value_t = 30)]
    refresh: u64,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.print_sudoers {
        print!("{}", report::render_sudoers_snippet());
        return Ok(());
    }

    let snapshot = collector::collect_snapshot(None, cli.device.as_deref())?;

    if cli.json {
        println!("{}", serde_json::to_string_pretty(&snapshot)?);
        return Ok(());
    }

    if let Some(export_path) = cli.export {
        report::export_report(&snapshot, &export_path)?;
        println!("Exported report to {}", export_path.display());
        return Ok(());
    }

    if cli.summary {
        print!("{}", report::render_summary_table(&snapshot));
        return Ok(());
    }

    tui::run_tui(snapshot, cli.device, cli.refresh)
}
