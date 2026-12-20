# hdscourge

A native Linux terminal UI (TUI) hard drive & SSD health monitor inspired by Windows **Hard Disk Sentinel**, built in Rust with `ratatui`.

Reads drive health directly from Linux using `smartctl --json`, `sysfs` (`/sys/block`, `hwmon`), `lsblk`, and `/proc/diskstats` — no proprietary binaries or background daemons required.

## Features

- **Classic HDSentinel-style layout**: Physical drive sidebar with live Health % & temperature badges + tabbed detail pane.
- **Overview Tab**: Health % and Performance % gauges, current temperature & thresholds, power-on time, estimated remaining lifetime, total host writes/reads (TBW), and a plain-English diagnostic summary.
- **S.M.A.R.T. Tab**: Scrollable NVMe health log and ATA/SATA S.M.A.R.T. attributes table with normalized/worst/threshold/raw values and OK/WARN/CRIT flags.
- **Info & Partitions Tab**: Hardware details (model, serial, firmware, interface, rotation rate) plus mounted partitions with per-partition usage bars (green / orange ≥75% / red ≥90%).
- **Disk-fullness bars**: Every drive in the sidebar shows how full it is at a glance, summed across its partitions.
- **High-contrast theme**: Labels, titles and borders use a fixed truecolor palette so they stay readable over transparent terminals and wallpaper-synced themes.
- **Live Temp & I/O Tab**: Real-time temperature sparkline (`hwmon`) and live read/write throughput sparklines (`/proc/diskstats`).
- **Self-Test Runner**: Start Short or Extended S.M.A.R.T. self-tests and inspect the drive's self-test log.
- **Export Reports**: Export full disk health reports to `.txt` or `.json` from inside the TUI (`e`) or via CLI (`--export`).
- **Graceful unprivileged fallback**: Works without root by showing hardware info, partitions, `hwmon` temperatures, and live I/O; automatically uses `sudo -n smartctl` when configured for full S.M.A.R.T. health scoring.

## Screenshot

<!-- TODO: add a screenshot, e.g. docs/screenshot.png -->

## Requirements

- Linux with `lsblk` (util-linux)
- `smartmontools` (`smartctl`) for full S.M.A.R.T. & NVMe health scoring
- Rust toolchain (`cargo`) to build from source

## Installation

```bash
cargo install --path .
```

## Passwordless S.M.A.R.T. Access (Optional, Recommended)

Reading S.M.A.R.T. logs on Linux requires root privileges. Instead of running the entire TUI as root, you can grant your user passwordless access to only the specific `smartctl` read/self-test commands:

```bash
hdscourge --print-sudoers | sudo tee /etc/sudoers.d/hdscourge >/dev/null
sudo chmod 440 /etc/sudoers.d/hdscourge
sudo visudo -c
```

Alternatively, run `sudo hdscourge` directly.

## Usage

```bash
# Launch the interactive TUI
hdscourge

# Print a compact summary table and exit
hdscourge --summary

# Print full JSON snapshot
hdscourge --json

# Export a text or JSON report
hdscourge --export report.txt
hdscourge --export report.json

# Filter to a single drive
hdscourge --device /dev/nvme0n1
```

## Keybindings

| Key | Action |
| --- | --- |
| `↑` / `↓` | Select physical drive |
| `1`–`5` / `Tab` / `←` `→` | Switch tabs |
| `j` / `k` / `PgUp` / `PgDn` | Scroll S.M.A.R.T. attributes |
| `r` | Force full S.M.A.R.T. refresh |
| `t` | Start Short / Extended self-test |
| `e` | Export report (`.txt` or `.json`) |
| `q` / `Esc` | Quit |

## License

MIT
