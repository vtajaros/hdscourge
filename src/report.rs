use crate::collector::smartctl::find_smartctl;
use crate::model::{
    SystemSnapshot, format_bytes, format_bytes_decimal, format_power_on_hours,
    format_remaining_days,
};
use anyhow::{Context, Result};
use std::fs;
use std::path::Path;

pub fn render_summary_table(snap: &SystemSnapshot) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "hdscourge — {} | mode: {}\n",
        snap.collected_at.format("%Y-%m-%d %H:%M:%S"),
        snap.privilege_mode.label()
    ));
    out.push_str(&"-".repeat(94));
    out.push('\n');
    out.push_str(&format!(
        "{:<14} {:<10} {:<8} {:<8} {:<10} {:<10} {}\n",
        "DEVICE", "TYPE", "HEALTH", "TEMP", "SIZE", "POH", "MODEL"
    ));
    out.push_str(&"-".repeat(94));
    out.push('\n');

    if snap.drives.is_empty() {
        out.push_str("No physical disks detected.\n");
        return out;
    }

    for d in &snap.drives {
        let health = d
            .health
            .health_pct
            .map(|p| format!("{p}%"))
            .unwrap_or_else(|| "N/A".to_string());
        let temp = d
            .temperature
            .current_c
            .map(|t| format!("{t:.0}°C"))
            .unwrap_or_else(|| "N/A".to_string());
        let size = format_bytes(d.size_bytes);
        let poh = d
            .power_on_hours
            .map(|h| format!("{h}h"))
            .unwrap_or_else(|| "N/A".to_string());

        out.push_str(&format!(
            "{:<14} {:<10} {:<8} {:<8} {:<10} {:<10} {}\n",
            d.device_path,
            d.kind.label(),
            health,
            temp,
            size,
            poh,
            d.model
        ));
    }

    if !snap.privilege_mode.has_smart() {
        out.push_str(
            "\nTip: Running without SMART privileges. Use `sudo hdscourge` or run `hdscourge --print-sudoers`.\n",
        );
    }

    out
}

pub fn render_text_report(snap: &SystemSnapshot) -> String {
    let mut out = String::new();
    out.push_str("========================================================================\n");
    out.push_str("  hdscourge — Native Linux Disk Health Report\n");
    out.push_str(&format!(
        "  Generated : {}\n",
        snap.collected_at.format("%Y-%m-%d %H:%M:%S %z")
    ));
    out.push_str(&format!("  Mode      : {}\n", snap.privilege_mode.label()));
    out.push_str("========================================================================\n\n");

    for (idx, d) in snap.drives.iter().enumerate() {
        out.push_str(&format!(
            "--- Drive #{}: {} ({}) ---\n",
            idx + 1,
            d.device_path,
            d.model
        ));
        out.push_str(&format!("  Kind             : {}\n", d.kind.label()));
        out.push_str(&format!("  Interface        : {}\n", d.interface));
        out.push_str(&format!(
            "  Capacity         : {} ({})\n",
            format_bytes(d.size_bytes),
            format_bytes_decimal(d.size_bytes)
        ));
        if let Some(s) = &d.serial {
            out.push_str(&format!("  Serial Number    : {s}\n"));
        }
        if let Some(fw) = &d.firmware {
            out.push_str(&format!("  Firmware         : {fw}\n"));
        }
        if let Some(rpm) = d.rotation_rate {
            out.push_str(&format!("  Rotation Rate    : {rpm} RPM\n"));
        }

        let health_str = d
            .health
            .health_pct
            .map(|p| format!("{p}% ({})", d.health.grade.label()))
            .unwrap_or_else(|| "Unavailable (needs root/sudo smartctl)".to_string());
        let perf_str = d
            .health
            .performance_pct
            .map(|p| format!("{p}%"))
            .unwrap_or_else(|| "N/A".to_string());
        let temp_str = d
            .temperature
            .current_c
            .map(|t| format!("{t:.1} °C"))
            .unwrap_or_else(|| "N/A".to_string());

        out.push_str(&format!("  Health           : {health_str}\n"));
        out.push_str(&format!("  Performance      : {perf_str}\n"));
        out.push_str(&format!("  Temperature      : {temp_str}\n"));
        if let Some(poh) = d.power_on_hours {
            out.push_str(&format!(
                "  Power-On Time    : {}\n",
                format_power_on_hours(poh)
            ));
        }
        if let Some(days) = d.health.estimated_remaining_days {
            out.push_str(&format!(
                "  Est. Remaining   : {}\n",
                format_remaining_days(days)
            ));
        }
        if let Some(w) = d.total_written_bytes {
            out.push_str(&format!(
                "  Total Written    : {}\n",
                format_bytes_decimal(w)
            ));
        }
        if let Some(r) = d.total_read_bytes {
            out.push_str(&format!(
                "  Total Read       : {}\n",
                format_bytes_decimal(r)
            ));
        }

        out.push_str("\n  Summary:\n");
        for line in &d.health.summary_lines {
            out.push_str(&format!("    {line}\n"));
        }

        if !d.partitions.is_empty() {
            out.push_str("\n  Partitions:\n");
            for p in &d.partitions {
                let fs = p.fstype.as_deref().unwrap_or("-");
                let mp = p.mountpoint.as_deref().unwrap_or("(unmounted)");
                let usage = p
                    .fs_use_pct
                    .map(|u| format!("{u:.0}% used"))
                    .unwrap_or_else(|| "-".to_string());
                out.push_str(&format!(
                    "    {:<14} {:<10} {:<8} {:<18} {}\n",
                    p.path,
                    format_bytes(p.size_bytes),
                    fs,
                    mp,
                    usage
                ));
            }
        }

        if !d.attributes.is_empty() {
            out.push_str("\n  S.M.A.R.T. Attributes:\n");
            out.push_str(&format!(
                "    {:<4} {:<34} {:<6} {:<6} {:<6} {}\n",
                "ID", "ATTRIBUTE", "VAL", "WORST", "THR", "RAW"
            ));
            for a in &d.attributes {
                out.push_str(&format!(
                    "    {:<4} {:<34} {:<6} {:<6} {:<6} {}\n",
                    a.id,
                    a.name,
                    a.value.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                    a.worst.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                    a.thresh.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                    a.raw_display
                ));
            }
        }

        if !d.self_tests.is_empty() {
            out.push_str("\n  Self-Test Log:\n");
            for t in &d.self_tests {
                out.push_str(&format!(
                    "    #{:<2} {:<22} {:<28} {}h\n",
                    t.num,
                    t.test_type,
                    t.status,
                    t.lifetime_hours
                        .map(|h| h.to_string())
                        .unwrap_or_else(|| "-".into())
                ));
            }
        }

        out.push('\n');
    }

    out
}

pub fn export_report(snap: &SystemSnapshot, path: &Path) -> Result<()> {
    let is_json = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false);

    let content = if is_json {
        serde_json::to_string_pretty(snap).context("failed to serialize JSON report")?
    } else {
        render_text_report(snap)
    };

    // Atomic write via temp file in same directory + rename
    let tmp_path = path.with_extension("tmp");
    fs::write(&tmp_path, content)
        .with_context(|| format!("failed to write temporary report {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("failed to move report to {}", path.display()))?;
    Ok(())
}

pub fn render_sudoers_snippet() -> String {
    let user = std::env::var("USER").unwrap_or_else(|_| "<your-username>".to_string());
    let smartctl = find_smartctl().unwrap_or_else(|| "/usr/bin/smartctl".to_string());

    format!(
        r#"# Allow {user} to run smartctl for hdscourge without a password prompt.
# Install safely with:
#   hdscourge --print-sudoers | sudo tee /etc/sudoers.d/hdscourge >/dev/null
#   sudo chmod 440 /etc/sudoers.d/hdscourge
#   sudo visudo -c

{user} ALL=(root) NOPASSWD: {smartctl} --version, {smartctl} --json=c -a /dev/*, {smartctl} -t short /dev/*, {smartctl} -t long /dev/*
"#
    )
}
