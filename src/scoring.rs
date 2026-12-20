use crate::model::{DriveKind, DriveReport, HealthAssessment, HealthGrade};

/// Compute HDSentinel-inspired Health %, Performance %, estimated remaining lifetime,
/// and plain-English diagnostic summary from collected NVMe / ATA SMART metrics.
pub fn assess_drive(drive: &DriveReport) -> HealthAssessment {
    if !drive.smart_available {
        let mut summary_lines = vec![
            "S.M.A.R.T. health data is currently unavailable (running without root/smartctl privileges)."
                .to_string(),
            "Showing live hardware info, partitions, temperature, and I/O from Linux sysfs."
                .to_string(),
            "Run with `sudo hdscourge` or configure passwordless smartctl (`hdscourge --print-sudoers`)."
                .to_string(),
        ];
        if let Some(err) = &drive.smart_error {
            summary_lines.push(format!("Detail: {err}"));
        }
        return HealthAssessment {
            health_pct: None,
            performance_pct: None,
            grade: HealthGrade::Unknown,
            smart_passed: None,
            estimated_remaining_days: None,
            summary_lines,
            warnings: vec!["Elevated privileges required for S.M.A.R.T. health scoring.".to_string()],
        };
    }

    let mut health: i32 = 100;
    let mut perf: i32 = 100;
    let mut warnings: Vec<String> = Vec::new();
    let mut summary_lines: Vec<String> = Vec::new();

    if let Some(nvme) = &drive.nvme {
        if let Some(used) = nvme.percentage_used {
            health = (100 - used as i32).clamp(0, 100);
            if used >= 80 {
                warnings.push(format!("NVMe endurance wear is high ({used}% used)."));
            }
        }

        if nvme.critical_warning != 0 {
            let mut flags = Vec::new();
            if nvme.critical_warning & 0x01 != 0 {
                flags.push("available spare below threshold");
                health -= 35;
            }
            if nvme.critical_warning & 0x02 != 0 {
                flags.push("temperature above threshold");
                perf -= 15;
            }
            if nvme.critical_warning & 0x04 != 0 {
                flags.push("NVM subsystem reliability degraded");
                health -= 50;
            }
            if nvme.critical_warning & 0x08 != 0 {
                flags.push("media placed in read-only mode");
                health = health.min(5);
                perf = perf.min(10);
            }
            if nvme.critical_warning & 0x10 != 0 {
                flags.push("volatile memory backup failed");
                health -= 15;
            }
            warnings.push(format!(
                "NVMe critical warning active (0x{:02x}): {}.",
                nvme.critical_warning,
                flags.join(", ")
            ));
        }

        if let (Some(spare), Some(thresh)) = (
            nvme.available_spare_pct,
            nvme.available_spare_threshold_pct,
        ) {
            if spare < thresh {
                let deficit = (thresh - spare) as i32;
                health -= (deficit * 2).min(40);
                warnings.push(format!(
                    "Available spare ({spare}%) is below threshold ({thresh}%)."
                ));
            }
        }

        if nvme.media_errors > 0 {
            let penalty = (nvme.media_errors.min(100) as i32) * 3;
            health -= penalty.min(60);
            perf -= (nvme.media_errors.min(20) as i32) * 2;
            warnings.push(format!(
                "{} media and data integrity error(s) detected.",
                nvme.media_errors
            ));
        }

        if nvme.critical_comp_time_min > 0 {
            perf -= 10;
            warnings.push(format!(
                "Drive spent {} min at critical temperature.",
                nvme.critical_comp_time_min
            ));
        }
    }

    if let Some(ata) = &drive.ata {
        if matches!(drive.kind, DriveKind::SataSsd) {
            if let Some(wear_remaining) = ata.wear_level_remaining_pct {
                health = health.min(wear_remaining as i32);
                if wear_remaining <= 20 {
                    warnings.push(format!(
                        "SSD flash wear indicator is low ({wear_remaining}% remaining)."
                    ));
                }
            }
        }

        if ata.reallocated_sectors > 0 {
            let penalty = reallocated_penalty(ata.reallocated_sectors);
            health -= penalty;
            warnings.push(format!(
                "There are {} bad/reallocated sector(s) on the disk surface.",
                ata.reallocated_sectors
            ));
        }

        if ata.pending_sectors > 0 {
            let penalty = (ata.pending_sectors.min(50) as i32) * 4;
            health -= penalty.min(55);
            perf -= (ata.pending_sectors.min(25) as i32) * 2;
            warnings.push(format!(
                "There are {} weak/pending sector(s) awaiting reallocation.",
                ata.pending_sectors
            ));
        }

        if ata.offline_uncorrectable > 0 {
            let penalty = (ata.offline_uncorrectable.min(40) as i32) * 5;
            health -= penalty.min(60);
            warnings.push(format!(
                "{} offline uncorrectable sector(s) reported.",
                ata.offline_uncorrectable
            ));
        }

        if ata.reported_uncorrectable > 0 {
            let penalty = (ata.reported_uncorrectable.min(30) as i32) * 2;
            health -= penalty.min(30);
            warnings.push(format!(
                "{} reported uncorrectable read/write error(s).",
                ata.reported_uncorrectable
            ));
        }

        if ata.spin_retry_count > 0 {
            health -= (ata.spin_retry_count.min(10) as i32) * 5;
            warnings.push(format!(
                "Disk spin-up retries occurred ({} times). Check power supply/cables.",
                ata.spin_retry_count
            ));
        }

        if ata.crc_errors > 0 {
            let penalty = (ata.crc_errors.min(25) as i32).min(20);
            perf -= penalty;
            warnings.push(format!(
                "{} UltraDMA CRC data transfer error(s). Check SATA cable/port.",
                ata.crc_errors
            ));
        }
    }

    // Temperature check
    if let Some(temp) = drive.temperature.current_c {
        let crit = drive.temperature.critical_c.unwrap_or(75.0);
        let warn = drive.temperature.warning_c.unwrap_or(60.0);
        if temp >= crit {
            perf -= 20;
            warnings.push(format!(
                "Current temperature ({temp:.0} °C) has reached critical limit ({crit:.0} °C)!"
            ));
        } else if temp >= warn {
            perf -= 5;
            warnings.push(format!(
                "Current temperature ({temp:.0} °C) is elevated (warning threshold {warn:.0} °C)."
            ));
        }
    }

    if drive.health.smart_passed == Some(false) {
        health = health.min(15);
        warnings.push("S.M.A.R.T. overall-health self-assessment FAILED!".to_string());
    }

    let health_pct = health.clamp(0, 100) as u8;
    let performance_pct = perf.clamp(0, 100) as u8;
    let grade = grade_from_health(health_pct);

    let estimated_remaining_days = estimate_remaining_days(health_pct, drive.power_on_hours);

    // Build HDSentinel-style plain-English summary
    match grade {
        HealthGrade::Excellent => {
            summary_lines.push(
                "The disk status is PERFECT. Problematic or weak sectors were not found and there are no spin-up or data transfer errors."
                    .to_string(),
            );
            summary_lines.push("No actions needed.".to_string());
        }
        HealthGrade::Good => {
            summary_lines.push(
                "The disk health is GOOD. Minor wear or logged events were detected, but the drive is operating normally."
                    .to_string(),
            );
            summary_lines.push("Keep regular backups and monitor trends periodically.".to_string());
        }
        HealthGrade::Fair => {
            summary_lines.push(
                "The disk health is FAIR. Noticeable wear or sector issues have been recorded."
                    .to_string(),
            );
            summary_lines.push(
                "Verify your backups are up to date and run an Extended S.M.A.R.T. self-test."
                    .to_string(),
            );
        }
        HealthGrade::Weak => {
            summary_lines.push(
                "The disk health is WEAK. Significant degradation or bad sectors threaten data integrity."
                    .to_string(),
            );
            summary_lines.push("Plan a drive replacement soon and back up critical data.".to_string());
        }
        HealthGrade::Critical | HealthGrade::Unknown => {
            summary_lines.push(
                "CRITICAL: The disk is failing or severely degraded. Immediate data loss is possible."
                    .to_string(),
            );
            summary_lines.push("Back up all important data immediately and replace the drive.".to_string());
        }
    }

    for w in &warnings {
        summary_lines.push(format!("• {w}"));
    }

    HealthAssessment {
        health_pct: Some(health_pct),
        performance_pct: Some(performance_pct),
        grade,
        smart_passed: drive.health.smart_passed,
        estimated_remaining_days,
        summary_lines,
        warnings,
    }
}

fn reallocated_penalty(count: u64) -> i32 {
    match count {
        0 => 0,
        1..=4 => (count as i32) * 3,
        5..=19 => 12 + ((count - 4) as i32) * 2,
        20..=99 => 42 + ((count - 19) as i32 / 2),
        _ => 85,
    }
    .min(85)
}

fn grade_from_health(health_pct: u8) -> HealthGrade {
    match health_pct {
        95..=100 => HealthGrade::Excellent,
        80..=94 => HealthGrade::Good,
        50..=79 => HealthGrade::Fair,
        25..=49 => HealthGrade::Weak,
        _ => HealthGrade::Critical,
    }
}

fn estimate_remaining_days(health_pct: u8, power_on_hours: Option<u64>) -> Option<u32> {
    if health_pct == 0 {
        return Some(0);
    }
    if health_pct >= 98 {
        return Some(1000);
    }
    let used_pct = (100 - health_pct) as f64;
    if let Some(poh) = power_on_hours {
        if poh >= 24 {
            let days_used = (poh as f64) / 24.0;
            let est = (days_used * (health_pct as f64) / used_pct).round() as u32;
            return Some(est.min(1000));
        }
    }
    // Fallback heuristic if power-on hours aren't available yet
    Some(((health_pct as u32) * 10).min(1000))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AtaMetrics, NvmeMetrics, TemperatureInfo};
    use std::collections::VecDeque;

    fn base_drive(kind: DriveKind) -> DriveReport {
        DriveReport {
            kname: "nvme0n1".to_string(),
            device_path: "/dev/nvme0n1".to_string(),
            model: "Test Drive".to_string(),
            serial: Some("ABC123".to_string()),
            firmware: Some("1.0".to_string()),
            interface: "NVMe".to_string(),
            kind,
            size_bytes: 512_000_000_000,
            rotation_rate: None,
            smart_available: true,
            smart_error: None,
            temperature: TemperatureInfo {
                current_c: Some(35.0),
                warning_c: Some(75.0),
                critical_c: Some(80.0),
                ..Default::default()
            },
            power_on_hours: Some(2400),
            power_cycles: Some(100),
            total_written_bytes: None,
            total_read_bytes: None,
            nvme: None,
            ata: None,
            health: HealthAssessment {
                smart_passed: Some(true),
                ..Default::default()
            },
            attributes: Vec::new(),
            partitions: Vec::new(),
            self_tests: Vec::new(),
            self_test_in_progress: None,
            temp_history: VecDeque::new(),
            read_history_kb_s: VecDeque::new(),
            write_history_kb_s: VecDeque::new(),
            current_io: Default::default(),
        }
    }

    #[test]
    fn perfect_nvme_scores_100() {
        let mut d = base_drive(DriveKind::Nvme);
        d.nvme = Some(NvmeMetrics {
            percentage_used: Some(0),
            available_spare_pct: Some(100),
            available_spare_threshold_pct: Some(10),
            ..Default::default()
        });
        let a = assess_drive(&d);
        assert_eq!(a.health_pct, Some(100));
        assert_eq!(a.performance_pct, Some(100));
        assert_eq!(a.grade, HealthGrade::Excellent);
        assert_eq!(a.estimated_remaining_days, Some(1000));
    }

    #[test]
    fn worn_nvme_with_media_errors_degrades() {
        let mut d = base_drive(DriveKind::Nvme);
        d.nvme = Some(NvmeMetrics {
            percentage_used: Some(25),
            media_errors: 5,
            available_spare_pct: Some(90),
            available_spare_threshold_pct: Some(10),
            ..Default::default()
        });
        let a = assess_drive(&d);
        assert_eq!(a.health_pct, Some(60));
        assert_eq!(a.performance_pct, Some(90));
        assert_eq!(a.grade, HealthGrade::Fair);
        assert!(!a.warnings.is_empty());
    }

    #[test]
    fn sata_hdd_with_reallocated_and_crc_errors() {
        let mut d = base_drive(DriveKind::SataHdd);
        d.ata = Some(AtaMetrics {
            reallocated_sectors: 10,
            pending_sectors: 2,
            crc_errors: 5,
            ..Default::default()
        });
        let a = assess_drive(&d);
        // 100 - 24 (realloc) - 8 (pending) = 68
        assert_eq!(a.health_pct, Some(68));
        // 100 - 4 (pending) - 5 (crc) = 91
        assert_eq!(a.performance_pct, Some(91));
        assert_eq!(a.grade, HealthGrade::Fair);
    }

    #[test]
    fn unprivileged_fallback_returns_unknown() {
        let mut d = base_drive(DriveKind::Nvme);
        d.smart_available = false;
        let a = assess_drive(&d);
        assert_eq!(a.health_pct, None);
        assert_eq!(a.grade, HealthGrade::Unknown);
    }
}
