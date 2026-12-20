pub mod smartctl;
pub mod sysfs;

use crate::model::{
    DiskStatsSample, DriveReport, HealthAssessment, IoRates, PrivilegeMode, SelfTestKind,
    SystemSnapshot,
};
use crate::scoring::assess_drive;
use anyhow::Result;
use chrono::Local;
use std::collections::{HashMap, VecDeque};

const MAX_HISTORY_SAMPLES: usize = 60;

pub fn collect_snapshot(
    prev_drives: Option<&[DriveReport]>,
    device_filter: Option<&str>,
) -> Result<SystemSnapshot> {
    let smartctl_bin = smartctl::find_smartctl();
    let privilege_mode = smartctl::detect_privilege_mode(smartctl_bin.as_deref());
    let disks = sysfs::discover_physical_disks()?;

    let mut prev_map: HashMap<&str, &DriveReport> = HashMap::new();
    if let Some(prev) = prev_drives {
        for d in prev {
            prev_map.insert(d.kname.as_str(), d);
        }
    }

    let mut drives = Vec::new();
    for disk in disks {
        if let Some(filter) = device_filter {
            if disk.device_path != filter && disk.kname != filter {
                continue;
            }
        }

        let mut report = DriveReport {
            kname: disk.kname.clone(),
            device_path: disk.device_path.clone(),
            model: disk.model,
            serial: disk.serial,
            firmware: disk.firmware,
            interface: disk.interface,
            kind: disk.kind,
            size_bytes: disk.size_bytes,
            rotation_rate: None,
            smart_available: false,
            smart_error: None,
            temperature: disk.temperature,
            power_on_hours: None,
            power_cycles: None,
            total_written_bytes: None,
            total_read_bytes: None,
            nvme: None,
            ata: None,
            health: HealthAssessment::default(),
            attributes: Vec::new(),
            partitions: disk.partitions,
            self_tests: Vec::new(),
            self_test_in_progress: None,
            temp_history: prev_map
                .get(disk.kname.as_str())
                .map(|p| p.temp_history.clone())
                .unwrap_or_else(|| VecDeque::with_capacity(MAX_HISTORY_SAMPLES)),
            read_history_kb_s: prev_map
                .get(disk.kname.as_str())
                .map(|p| p.read_history_kb_s.clone())
                .unwrap_or_else(|| VecDeque::with_capacity(MAX_HISTORY_SAMPLES)),
            write_history_kb_s: prev_map
                .get(disk.kname.as_str())
                .map(|p| p.write_history_kb_s.clone())
                .unwrap_or_else(|| VecDeque::with_capacity(MAX_HISTORY_SAMPLES)),
            current_io: prev_map
                .get(disk.kname.as_str())
                .map(|p| p.current_io)
                .unwrap_or_default(),
        };

        if let Some(bin) = &smartctl_bin {
            if privilege_mode.has_smart() {
                match smartctl::query_drive(bin, privilege_mode, &report.device_path) {
                    Ok(smart) => {
                        report.smart_available = true;
                        if let Some(m) = smart.model {
                            report.model = m;
                        }
                        if smart.serial.is_some() {
                            report.serial = smart.serial;
                        }
                        if smart.firmware.is_some() {
                            report.firmware = smart.firmware;
                        }
                        report.rotation_rate = smart.rotation_rate;
                        if smart.temperature.current_c.is_some() {
                            report.temperature.current_c = smart.temperature.current_c;
                        }
                        if smart.temperature.warning_c.is_some() {
                            report.temperature.warning_c = smart.temperature.warning_c;
                        }
                        if smart.temperature.critical_c.is_some() {
                            report.temperature.critical_c = smart.temperature.critical_c;
                        }
                        if smart.temperature.min_c.is_some() {
                            report.temperature.min_c = smart.temperature.min_c;
                        }
                        if smart.temperature.max_c.is_some() {
                            report.temperature.max_c = smart.temperature.max_c;
                        }
                        report.power_on_hours = smart.power_on_hours;
                        report.power_cycles = smart.power_cycles;
                        report.total_written_bytes = smart.total_written_bytes;
                        report.total_read_bytes = smart.total_read_bytes;
                        report.nvme = smart.nvme;
                        report.ata = smart.ata;
                        report.health.smart_passed = smart.smart_passed;
                        report.attributes = smart.attributes;
                        report.self_tests = smart.self_tests;
                        report.self_test_in_progress = smart.self_test_in_progress;
                    }
                    Err(err) => {
                        report.smart_error = Some(err.to_string());
                    }
                }
            }
        } else {
            report.smart_error = Some("smartctl not found in PATH (install smartmontools)".to_string());
        }

        report.health = assess_drive(&report);

        if let Some(temp) = report.temperature.current_c {
            push_capped(&mut report.temp_history, temp.round().max(0.0) as u64);
        }

        drives.push(report);
    }

    Ok(SystemSnapshot {
        collected_at: Local::now(),
        privilege_mode,
        smartctl_found: smartctl_bin.is_some(),
        drives,
    })
}

/// Fast, unprivileged 1-second update for live temperature & disk I/O sparklines.
pub fn sample_live_metrics(
    drives: &mut [DriveReport],
    prev_stats: &mut HashMap<String, DiskStatsSample>,
    elapsed_secs: f64,
) {
    let now_stats = sysfs::read_diskstats();
    let dt = elapsed_secs.max(0.1);

    for drive in drives.iter_mut() {
        // Refresh temperature from hwmon if available (zero privilege, instant)
        let hwmon = sysfs::read_hwmon_temperature(&drive.kname);
        if let Some(t) = hwmon.current_c {
            drive.temperature.current_c = Some(t);
        }
        if let Some(t) = drive.temperature.current_c {
            push_capped(&mut drive.temp_history, t.round().max(0.0) as u64);
        }

        // Compute read/write throughput from /proc/diskstats (512-byte sectors)
        if let Some(curr) = now_stats.get(&drive.kname) {
            if let Some(prev) = prev_stats.get(&drive.kname) {
                let dr_sectors = curr.sectors_read.saturating_sub(prev.sectors_read);
                let dw_sectors = curr.sectors_written.saturating_sub(prev.sectors_written);
                let read_bytes_s = (dr_sectors as f64 * 512.0) / dt;
                let write_bytes_s = (dw_sectors as f64 * 512.0) / dt;

                drive.current_io = IoRates {
                    read_mb_s: read_bytes_s / (1024.0 * 1024.0),
                    write_mb_s: write_bytes_s / (1024.0 * 1024.0),
                };

                push_capped(&mut drive.read_history_kb_s, (read_bytes_s / 1024.0).round() as u64);
                push_capped(
                    &mut drive.write_history_kb_s,
                    (write_bytes_s / 1024.0).round() as u64,
                );
            }
        }
    }

    *prev_stats = now_stats;
}

pub fn trigger_self_test(
    privilege_mode: PrivilegeMode,
    device_path: &str,
    kind: SelfTestKind,
) -> Result<String> {
    let bin = smartctl::find_smartctl()
        .ok_or_else(|| anyhow::anyhow!("smartctl not found in PATH"))?;
    smartctl::run_self_test(&bin, privilege_mode, device_path, kind)
}

fn push_capped(buf: &mut VecDeque<u64>, val: u64) {
    if buf.len() >= MAX_HISTORY_SAMPLES {
        buf.pop_front();
    }
    buf.push_back(val);
}
