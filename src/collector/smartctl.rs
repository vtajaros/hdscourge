use crate::model::{
    AtaMetrics, AttributeStatus, NvmeMetrics, PrivilegeMode, SelfTestEntry, SelfTestKind,
    SmartAttribute, TemperatureInfo,
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Default)]
pub struct SmartctlData {
    pub smart_passed: Option<bool>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub rotation_rate: Option<u32>,
    pub temperature: TemperatureInfo,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub total_written_bytes: Option<u64>,
    pub total_read_bytes: Option<u64>,
    pub nvme: Option<NvmeMetrics>,
    pub ata: Option<AtaMetrics>,
    pub attributes: Vec<SmartAttribute>,
    pub self_tests: Vec<SelfTestEntry>,
    pub self_test_in_progress: Option<String>,
}

pub fn find_smartctl() -> Option<String> {
    for candidate in ["/usr/bin/smartctl", "/usr/sbin/smartctl", "/sbin/smartctl"] {
        if Path::new(candidate).exists() {
            return Some(candidate.to_string());
        }
    }
    Command::new("which")
        .arg("smartctl")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn is_effective_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(2))
                .and_then(|euid| euid.parse::<u32>().ok())
        })
        .map(|euid| euid == 0)
        .unwrap_or(false)
}

pub fn detect_privilege_mode(smartctl_path: Option<&str>) -> PrivilegeMode {
    if is_effective_root() {
        return PrivilegeMode::Root;
    }
    if let Some(bin) = smartctl_path {
        // Test whether passwordless sudo works for smartctl --version
        let ok = Command::new("sudo")
            .args(["-n", bin, "--version"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok {
            return PrivilegeMode::SudoNopasswd;
        }
    }
    PrivilegeMode::UnprivilegedFallback
}

pub fn query_drive(
    smartctl_bin: &str,
    mode: PrivilegeMode,
    device_path: &str,
) -> Result<SmartctlData> {
    let output = match mode {
        PrivilegeMode::Root => Command::new(smartctl_bin)
            .args(["--json=c", "-a", device_path])
            .output()
            .context("failed to execute smartctl")?,
        PrivilegeMode::SudoNopasswd => Command::new("sudo")
            .args(["-n", smartctl_bin, "--json=c", "-a", device_path])
            .output()
            .context("failed to execute sudo -n smartctl")?,
        PrivilegeMode::UnprivilegedFallback => {
            anyhow::bail!("smartctl requires root or passwordless sudo");
        }
    };

    // Note: smartctl returns a bitmask exit code (e.g. bit 3/4/5 for SMART warnings/errors),
    // so non-zero exit codes still contain valid JSON! Only fail if JSON is missing or open failed.
    let json: Value = serde_json::from_slice(&output.stdout).with_context(|| {
        format!(
            "failed to parse smartctl JSON (exit {:?}): {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        )
    })?;

    if let Some(messages) = json
        .pointer("/smartctl/messages")
        .and_then(|v| v.as_array())
    {
        for msg in messages {
            if msg.get("severity").and_then(|s| s.as_str()) == Some("error") {
                if let Some(text) = msg.get("string").and_then(|s| s.as_str()) {
                    if text.to_lowercase().contains("permission denied")
                        || text.to_lowercase().contains("open device")
                    {
                        anyhow::bail!("{text}");
                    }
                }
            }
        }
    }

    parse_smartctl_json(&json)
}

pub fn run_self_test(
    smartctl_bin: &str,
    mode: PrivilegeMode,
    device_path: &str,
    kind: SelfTestKind,
) -> Result<String> {
    let args = ["-t", kind.as_smartctl_arg(), device_path];
    let output = match mode {
        PrivilegeMode::Root => Command::new(smartctl_bin)
            .args(args)
            .output()
            .context("failed to execute smartctl -t")?,
        PrivilegeMode::SudoNopasswd => Command::new("sudo")
            .arg("-n")
            .arg(smartctl_bin)
            .args(args)
            .output()
            .context("failed to execute sudo -n smartctl -t")?,
        PrivilegeMode::UnprivilegedFallback => {
            anyhow::bail!(
                "Cannot start self-test without root or passwordless sudo (run `hdscourge --print-sudoers`)."
            );
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        anyhow::bail!(
            "smartctl -t {} failed: {} {}",
            kind.as_smartctl_arg(),
            stderr.trim(),
            stdout.trim()
        );
    }

    let summary = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("Self-test started.")
        .trim()
        .to_string();
    Ok(summary)
}

pub fn parse_smartctl_json(json: &Value) -> Result<SmartctlData> {
    let mut data = SmartctlData::default();

    data.smart_passed = json.pointer("/smart_status/passed").and_then(|v| v.as_bool());
    data.model = json
        .get("model_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string());
    data.serial = json
        .get("serial_number")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string());
    data.firmware = json
        .get("firmware_version")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string());
    data.rotation_rate = json
        .get("rotation_rate")
        .and_then(|v| v.as_u64())
        .and_then(|r| u32::try_from(r).ok())
        .filter(|&r| r > 0);

    data.power_on_hours = json
        .pointer("/power_on_time/hours")
        .and_then(|v| v.as_u64());
    data.power_cycles = json.get("power_cycle_count").and_then(|v| v.as_u64());

    // Top-level temperature
    if let Some(t) = json.pointer("/temperature/current").and_then(|v| v.as_f64()) {
        data.temperature.current_c = Some(t);
    }
    if let Some(t) = json
        .pointer("/temperature/op_limit_max")
        .and_then(|v| v.as_f64())
    {
        data.temperature.warning_c = Some(t);
    }
    if let Some(t) = json
        .pointer("/temperature/limit_max")
        .and_then(|v| v.as_f64())
    {
        data.temperature.critical_c = Some(t);
    }
    if let Some(t) = json
        .pointer("/temperature/lifetime_min")
        .and_then(|v| v.as_f64())
    {
        data.temperature.min_c = Some(t);
    }
    if let Some(t) = json
        .pointer("/temperature/lifetime_max")
        .and_then(|v| v.as_f64())
    {
        data.temperature.max_c = Some(t);
    }

    // NVMe SMART health log
    if let Some(log) = json.get("nvme_smart_health_information_log") {
        let crit_warn = log
            .get("critical_warning")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let avail_spare = log
            .get("available_spare")
            .and_then(|v| v.as_u64())
            .map(|v| v.min(100) as u8);
        let avail_spare_thresh = log
            .get("available_spare_threshold")
            .and_then(|v| v.as_u64())
            .map(|v| v.min(100) as u8);
        let pct_used = log
            .get("percentage_used")
            .and_then(|v| v.as_u64())
            .map(|v| v.min(100) as u8);
        let data_units_read = log.get("data_units_read").and_then(|v| v.as_u64());
        let data_units_written = log.get("data_units_written").and_then(|v| v.as_u64());
        let media_errors = log
            .get("media_errors")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let err_log_entries = log
            .get("num_err_log_entries")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let unsafe_shutdowns = log
            .get("unsafe_shutdowns")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let warn_temp_time = log
            .get("warning_temp_time")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let crit_comp_time = log
            .get("critical_comp_time")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        if data.temperature.current_c.is_none() {
            data.temperature.current_c = log.get("temperature").and_then(|v| v.as_f64());
        }
        if data.power_on_hours.is_none() {
            data.power_on_hours = log.get("power_on_hours").and_then(|v| v.as_u64());
        }
        if data.power_cycles.is_none() {
            data.power_cycles = log.get("power_cycles").and_then(|v| v.as_u64());
        }

        // NVMe data units are reported in 1000 * 512-byte units = 512,000 bytes each
        if let Some(u) = data_units_written {
            data.total_written_bytes = Some(u.saturating_mul(512_000));
        }
        if let Some(u) = data_units_read {
            data.total_read_bytes = Some(u.saturating_mul(512_000));
        }

        data.nvme = Some(NvmeMetrics {
            critical_warning: crit_warn,
            available_spare_pct: avail_spare,
            available_spare_threshold_pct: avail_spare_thresh,
            percentage_used: pct_used,
            media_errors,
            num_err_log_entries: err_log_entries,
            unsafe_shutdowns,
            warning_temp_time_min: warn_temp_time,
            critical_comp_time_min: crit_comp_time,
        });

        // Build clean NVMe attribute rows for the S.M.A.R.T. tab
        let mut attrs = Vec::new();
        attrs.push(SmartAttribute {
            id: "01".to_string(),
            name: "Critical Warning".to_string(),
            value: None,
            worst: None,
            thresh: Some(0),
            raw_value: crit_warn,
            raw_display: format!("0x{crit_warn:02x}"),
            status: if crit_warn == 0 {
                AttributeStatus::Ok
            } else {
                AttributeStatus::Critical
            },
        });
        if let Some(temp) = data.temperature.current_c {
            attrs.push(SmartAttribute {
                id: "02".to_string(),
                name: "Composite Temperature".to_string(),
                value: None,
                worst: None,
                thresh: data.temperature.warning_c.map(|t| t as u64),
                raw_value: temp.round() as u64,
                raw_display: format!("{temp:.0} °C"),
                status: if data
                    .temperature
                    .critical_c
                    .map(|c| temp >= c)
                    .unwrap_or(false)
                {
                    AttributeStatus::Critical
                } else if data
                    .temperature
                    .warning_c
                    .map(|w| temp >= w)
                    .unwrap_or(false)
                {
                    AttributeStatus::Warning
                } else {
                    AttributeStatus::Ok
                },
            });
        }
        if let Some(spare) = avail_spare {
            let status = match avail_spare_thresh {
                Some(th) if spare < th => AttributeStatus::Critical,
                Some(th) if spare <= th.saturating_add(10) => AttributeStatus::Warning,
                _ => AttributeStatus::Ok,
            };
            attrs.push(SmartAttribute {
                id: "03".to_string(),
                name: "Available Spare".to_string(),
                value: Some(spare as u64),
                worst: None,
                thresh: avail_spare_thresh.map(|v| v as u64),
                raw_value: spare as u64,
                raw_display: format!("{spare}%"),
                status,
            });
        }
        if let Some(used) = pct_used {
            let status = if used >= 90 {
                AttributeStatus::Critical
            } else if used >= 75 {
                AttributeStatus::Warning
            } else {
                AttributeStatus::Ok
            };
            attrs.push(SmartAttribute {
                id: "05".to_string(),
                name: "Percentage Used".to_string(),
                value: Some(100u64.saturating_sub(used as u64)),
                worst: None,
                thresh: Some(0),
                raw_value: used as u64,
                raw_display: format!("{used}%"),
                status,
            });
        }
        if let Some(u) = data_units_read {
            attrs.push(SmartAttribute {
                id: "06".to_string(),
                name: "Data Units Read".to_string(),
                value: None,
                worst: None,
                thresh: None,
                raw_value: u,
                raw_display: format!("{u} ({})", crate::model::format_bytes_decimal(u.saturating_mul(512_000))),
                status: AttributeStatus::Ok,
            });
        }
        if let Some(u) = data_units_written {
            attrs.push(SmartAttribute {
                id: "07".to_string(),
                name: "Data Units Written".to_string(),
                value: None,
                worst: None,
                thresh: None,
                raw_value: u,
                raw_display: format!("{u} ({})", crate::model::format_bytes_decimal(u.saturating_mul(512_000))),
                status: AttributeStatus::Ok,
            });
        }
        if let Some(c) = log.get("host_reads").and_then(|v| v.as_u64()) {
            attrs.push(SmartAttribute {
                id: "08".to_string(),
                name: "Host Read Commands".to_string(),
                value: None,
                worst: None,
                thresh: None,
                raw_value: c,
                raw_display: c.to_string(),
                status: AttributeStatus::Ok,
            });
        }
        if let Some(c) = log.get("host_writes").and_then(|v| v.as_u64()) {
            attrs.push(SmartAttribute {
                id: "09".to_string(),
                name: "Host Write Commands".to_string(),
                value: None,
                worst: None,
                thresh: None,
                raw_value: c,
                raw_display: c.to_string(),
                status: AttributeStatus::Ok,
            });
        }
        if let Some(c) = data.power_cycles {
            attrs.push(SmartAttribute {
                id: "0C".to_string(),
                name: "Power Cycles".to_string(),
                value: None,
                worst: None,
                thresh: None,
                raw_value: c,
                raw_display: c.to_string(),
                status: AttributeStatus::Ok,
            });
        }
        if let Some(h) = data.power_on_hours {
            attrs.push(SmartAttribute {
                id: "0D".to_string(),
                name: "Power On Hours".to_string(),
                value: None,
                worst: None,
                thresh: None,
                raw_value: h,
                raw_display: format!("{h} h"),
                status: AttributeStatus::Ok,
            });
        }
        attrs.push(SmartAttribute {
            id: "0E".to_string(),
            name: "Unsafe Shutdowns".to_string(),
            value: None,
            worst: None,
            thresh: None,
            raw_value: unsafe_shutdowns,
            raw_display: unsafe_shutdowns.to_string(),
            status: AttributeStatus::Ok,
        });
        attrs.push(SmartAttribute {
            id: "0F".to_string(),
            name: "Media and Data Integrity Errors".to_string(),
            value: None,
            worst: None,
            thresh: Some(0),
            raw_value: media_errors,
            raw_display: media_errors.to_string(),
            status: if media_errors == 0 {
                AttributeStatus::Ok
            } else {
                AttributeStatus::Critical
            },
        });
        attrs.push(SmartAttribute {
            id: "10".to_string(),
            name: "Error Information Log Entries".to_string(),
            value: None,
            worst: None,
            thresh: None,
            raw_value: err_log_entries,
            raw_display: err_log_entries.to_string(),
            status: if err_log_entries == 0 {
                AttributeStatus::Ok
            } else {
                AttributeStatus::Warning
            },
        });
        attrs.push(SmartAttribute {
            id: "11".to_string(),
            name: "Warning Comp. Temp. Time".to_string(),
            value: None,
            worst: None,
            thresh: Some(0),
            raw_value: warn_temp_time,
            raw_display: format!("{warn_temp_time} min"),
            status: if warn_temp_time == 0 {
                AttributeStatus::Ok
            } else {
                AttributeStatus::Warning
            },
        });
        attrs.push(SmartAttribute {
            id: "12".to_string(),
            name: "Critical Comp. Temp. Time".to_string(),
            value: None,
            worst: None,
            thresh: Some(0),
            raw_value: crit_comp_time,
            raw_display: format!("{crit_comp_time} min"),
            status: if crit_comp_time == 0 {
                AttributeStatus::Ok
            } else {
                AttributeStatus::Critical
            },
        });
        data.attributes = attrs;
    }

    // ATA / SATA SMART attributes table
    if let Some(table) = json
        .pointer("/ata_smart_attributes/table")
        .and_then(|v| v.as_array())
    {
        let mut ata = AtaMetrics::default();
        let mut attrs = Vec::new();

        for row in table {
            let id = row.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            let name = row
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown")
                .to_string();
            let value = row.get("value").and_then(|v| v.as_u64());
            let worst = row.get("worst").and_then(|v| v.as_u64());
            let thresh = row.get("thresh").and_then(|v| v.as_u64());
            let raw_value = row
                .pointer("/raw/value")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let raw_display = row
                .pointer("/raw/string")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| raw_value.to_string());
            let when_failed = row
                .get("when_failed")
                .and_then(|v| v.as_str())
                .unwrap_or("");

            match id {
                5 => ata.reallocated_sectors = raw_value,
                10 => ata.spin_retry_count = raw_value,
                187 => ata.reported_uncorrectable = raw_value,
                196 => ata.reallocated_events = raw_value,
                197 => ata.pending_sectors = raw_value,
                198 => ata.offline_uncorrectable = raw_value,
                199 => ata.crc_errors = raw_value,
                177 | 202 | 231 | 233 => {
                    if let Some(v) = value {
                        let rem = v.min(100) as u8;
                        ata.wear_level_remaining_pct = Some(
                            ata.wear_level_remaining_pct
                                .map(|prev| prev.min(rem))
                                .unwrap_or(rem),
                        );
                    }
                }
                241 => {
                    // Total LBAs Written (typically 512B sectors)
                    if data.total_written_bytes.is_none() && raw_value > 0 {
                        data.total_written_bytes = Some(raw_value.saturating_mul(512));
                    }
                }
                242 => {
                    if data.total_read_bytes.is_none() && raw_value > 0 {
                        data.total_read_bytes = Some(raw_value.saturating_mul(512));
                    }
                }
                _ => {}
            }

            let status = if !when_failed.is_empty() {
                AttributeStatus::Critical
            } else if matches!(id, 5 | 10 | 187 | 196 | 197 | 198) && raw_value > 0 {
                AttributeStatus::Warning
            } else if id == 199 && raw_value > 0 {
                AttributeStatus::Warning
            } else if let (Some(v), Some(th)) = (value, thresh) {
                if th > 0 && v <= th {
                    AttributeStatus::Critical
                } else {
                    AttributeStatus::Ok
                }
            } else {
                AttributeStatus::Ok
            };

            attrs.push(SmartAttribute {
                id: format!("{id:3}"),
                name,
                value,
                worst,
                thresh,
                raw_value,
                raw_display,
                status,
            });
        }

        data.ata = Some(ata);
        if data.attributes.is_empty() {
            data.attributes = attrs;
        }
    }

    // Parse ATA SMART self-test log
    if let Some(table) = json
        .pointer("/ata_smart_self_test_log/standard/table")
        .and_then(|v| v.as_array())
    {
        for (i, entry) in table.iter().enumerate() {
            data.self_tests.push(SelfTestEntry {
                num: (i + 1) as u32,
                test_type: entry
                    .pointer("/type/string")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown")
                    .to_string(),
                status: entry
                    .pointer("/status/string")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown")
                    .to_string(),
                lifetime_hours: entry.get("lifetime_hours").and_then(|v| v.as_u64()),
                remaining_pct: entry
                    .pointer("/status/remaining_percent")
                    .and_then(|v| v.as_u64())
                    .map(|p| p.min(100) as u8),
                lba_of_first_error: entry
                    .get("lba_of_first_error")
                    .and_then(|v| v.as_u64())
                    .map(|l| l.to_string()),
            });
        }
    }

    // Parse NVMe self-test log
    if let Some(nvme_log) = json.get("nvme_self_test_log") {
        if let Some(cur) = nvme_log
            .pointer("/current_self_test_operation/string")
            .and_then(|v| v.as_str())
        {
            if !cur.to_lowercase().contains("no self-test") {
                let pct = nvme_log
                    .get("current_self_test_completion_percent")
                    .and_then(|v| v.as_u64())
                    .map(|p| format!(" ({p}%)"))
                    .unwrap_or_default();
                data.self_test_in_progress = Some(format!("{cur}{pct}"));
            }
        }
        if let Some(table) = nvme_log.get("table").and_then(|v| v.as_array()) {
            for (i, entry) in table.iter().enumerate() {
                data.self_tests.push(SelfTestEntry {
                    num: (i + 1) as u32,
                    test_type: entry
                        .pointer("/self_test_code/string")
                        .and_then(|v| v.as_str())
                        .unwrap_or("NVMe Self-Test")
                        .to_string(),
                    status: entry
                        .pointer("/self_test_result/string")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unknown")
                        .to_string(),
                    lifetime_hours: entry.get("power_on_hours").and_then(|v| v.as_u64()),
                    remaining_pct: None,
                    lba_of_first_error: entry
                        .get("failing_lba")
                        .and_then(|v| v.as_u64())
                        .map(|l| l.to_string()),
                });
            }
        }
    }

    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_nvme_smartctl_json() {
        let sample = json!({
            "model_name": "KINGSTON OM8PGP4512Q-AA",
            "serial_number": "50026B738309D087",
            "firmware_version": "ELFK0S.6",
            "smart_status": { "passed": true },
            "temperature": { "current": 34 },
            "power_on_time": { "hours": 1420 },
            "power_cycle_count": 312,
            "nvme_smart_health_information_log": {
                "critical_warning": 0,
                "temperature": 34,
                "available_spare": 100,
                "available_spare_threshold": 10,
                "percentage_used": 3,
                "data_units_read": 2000000,
                "data_units_written": 1500000,
                "host_reads": 45000000,
                "host_writes": 30000000,
                "power_cycles": 312,
                "power_on_hours": 1420,
                "unsafe_shutdowns": 12,
                "media_errors": 0,
                "num_err_log_entries": 0,
                "warning_temp_time": 0,
                "critical_comp_time": 0
            }
        });

        let parsed = parse_smartctl_json(&sample).unwrap();
        assert_eq!(parsed.smart_passed, Some(true));
        assert_eq!(parsed.power_on_hours, Some(1420));
        assert_eq!(parsed.temperature.current_c, Some(34.0));
        let nvme = parsed.nvme.expect("nvme metrics");
        assert_eq!(nvme.percentage_used, Some(3));
        assert_eq!(nvme.available_spare_pct, Some(100));
        assert_eq!(parsed.total_written_bytes, Some(1_500_000 * 512_000));
        assert!(!parsed.attributes.is_empty());
    }

    #[test]
    fn parses_ata_smartctl_json() {
        let sample = json!({
            "model_name": "WDC WD20EZBX-00AYRA0",
            "serial_number": "WD-12345",
            "firmware_version": "01.01A01",
            "rotation_rate": 7200,
            "smart_status": { "passed": true },
            "temperature": { "current": 38, "op_limit_max": 60 },
            "power_on_time": { "hours": 8500 },
            "ata_smart_attributes": {
                "table": [
                    { "id": 5, "name": "Reallocated_Sector_Ct", "value": 100, "worst": 100, "thresh": 5, "when_failed": "", "raw": { "value": 2, "string": "2" } },
                    { "id": 197, "name": "Current_Pending_Sector", "value": 100, "worst": 100, "thresh": 0, "when_failed": "", "raw": { "value": 0, "string": "0" } },
                    { "id": 199, "name": "UDMA_CRC_Error_Count", "value": 200, "worst": 200, "thresh": 0, "when_failed": "", "raw": { "value": 1, "string": "1" } }
                ]
            },
            "ata_smart_self_test_log": {
                "standard": {
                    "table": [
                        { "type": { "string": "Short offline" }, "status": { "string": "Completed without error", "remaining_percent": 0 }, "lifetime_hours": 8400 }
                    ]
                }
            }
        });

        let parsed = parse_smartctl_json(&sample).unwrap();
        assert_eq!(parsed.rotation_rate, Some(7200));
        let ata = parsed.ata.expect("ata metrics");
        assert_eq!(ata.reallocated_sectors, 2);
        assert_eq!(ata.crc_errors, 1);
        assert_eq!(parsed.attributes.len(), 3);
        assert_eq!(parsed.self_tests.len(), 1);
        assert_eq!(parsed.self_tests[0].test_type, "Short offline");
    }
}
