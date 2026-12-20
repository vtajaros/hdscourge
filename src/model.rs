use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DriveKind {
    Nvme,
    SataSsd,
    SataHdd,
    Usb,
    Unknown,
}

impl DriveKind {
    pub fn label(self) -> &'static str {
        match self {
            DriveKind::Nvme => "NVMe SSD",
            DriveKind::SataSsd => "SATA SSD",
            DriveKind::SataHdd => "SATA HDD",
            DriveKind::Usb => "USB Drive",
            DriveKind::Unknown => "Storage",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrivilegeMode {
    Root,
    SudoNopasswd,
    UnprivilegedFallback,
}

impl PrivilegeMode {
    pub fn label(self) -> &'static str {
        match self {
            PrivilegeMode::Root => "root (full SMART)",
            PrivilegeMode::SudoNopasswd => "sudo-nopasswd (full SMART)",
            PrivilegeMode::UnprivilegedFallback => "unprivileged (sysfs only)",
        }
    }

    pub fn has_smart(self) -> bool {
        !matches!(self, PrivilegeMode::UnprivilegedFallback)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HealthGrade {
    Excellent,
    Good,
    Fair,
    Weak,
    Critical,
    Unknown,
}

impl HealthGrade {
    pub fn label(self) -> &'static str {
        match self {
            HealthGrade::Excellent => "EXCELLENT",
            HealthGrade::Good => "GOOD",
            HealthGrade::Fair => "FAIR",
            HealthGrade::Weak => "WEAK",
            HealthGrade::Critical => "CRITICAL",
            HealthGrade::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthAssessment {
    pub health_pct: Option<u8>,
    pub performance_pct: Option<u8>,
    pub grade: HealthGrade,
    pub smart_passed: Option<bool>,
    pub estimated_remaining_days: Option<u32>,
    pub summary_lines: Vec<String>,
    pub warnings: Vec<String>,
}

impl Default for HealthAssessment {
    fn default() -> Self {
        Self {
            health_pct: None,
            performance_pct: None,
            grade: HealthGrade::Unknown,
            smart_passed: None,
            estimated_remaining_days: None,
            summary_lines: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttributeStatus {
    Ok,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartAttribute {
    pub id: String,
    pub name: String,
    pub value: Option<u64>,
    pub worst: Option<u64>,
    pub thresh: Option<u64>,
    pub raw_value: u64,
    pub raw_display: String,
    pub status: AttributeStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartitionInfo {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub fstype: Option<String>,
    pub mountpoint: Option<String>,
    pub fs_size_bytes: Option<u64>,
    pub fs_used_bytes: Option<u64>,
    pub fs_avail_bytes: Option<u64>,
    pub fs_use_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfTestEntry {
    pub num: u32,
    pub test_type: String,
    pub status: String,
    pub lifetime_hours: Option<u64>,
    pub remaining_pct: Option<u8>,
    pub lba_of_first_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfTestKind {
    Short,
    Long,
}

impl SelfTestKind {
    pub fn as_smartctl_arg(self) -> &'static str {
        match self {
            SelfTestKind::Short => "short",
            SelfTestKind::Long => "long",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SelfTestKind::Short => "Short Self-Test (~2 min)",
            SelfTestKind::Long => "Extended Self-Test (long)",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TemperatureInfo {
    pub current_c: Option<f64>,
    pub warning_c: Option<f64>,
    pub critical_c: Option<f64>,
    pub min_c: Option<f64>,
    pub max_c: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NvmeMetrics {
    pub critical_warning: u64,
    pub available_spare_pct: Option<u8>,
    pub available_spare_threshold_pct: Option<u8>,
    pub percentage_used: Option<u8>,
    pub media_errors: u64,
    pub num_err_log_entries: u64,
    pub unsafe_shutdowns: u64,
    pub warning_temp_time_min: u64,
    pub critical_comp_time_min: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AtaMetrics {
    pub reallocated_sectors: u64,
    pub spin_retry_count: u64,
    pub reported_uncorrectable: u64,
    pub reallocated_events: u64,
    pub pending_sectors: u64,
    pub offline_uncorrectable: u64,
    pub crc_errors: u64,
    pub wear_level_remaining_pct: Option<u8>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct DiskStatsSample {
    pub sectors_read: u64,
    pub sectors_written: u64,
    pub io_in_progress: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct IoRates {
    pub read_mb_s: f64,
    pub write_mb_s: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveReport {
    pub kname: String,
    pub device_path: String,
    pub model: String,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub interface: String,
    pub kind: DriveKind,
    pub size_bytes: u64,
    pub rotation_rate: Option<u32>,
    pub smart_available: bool,
    pub smart_error: Option<String>,
    pub temperature: TemperatureInfo,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub total_written_bytes: Option<u64>,
    pub total_read_bytes: Option<u64>,
    pub nvme: Option<NvmeMetrics>,
    pub ata: Option<AtaMetrics>,
    pub health: HealthAssessment,
    pub attributes: Vec<SmartAttribute>,
    pub partitions: Vec<PartitionInfo>,
    pub self_tests: Vec<SelfTestEntry>,
    pub self_test_in_progress: Option<String>,
    #[serde(skip)]
    pub temp_history: VecDeque<u64>,
    #[serde(skip)]
    pub read_history_kb_s: VecDeque<u64>,
    #[serde(skip)]
    pub write_history_kb_s: VecDeque<u64>,
    #[serde(skip)]
    pub current_io: IoRates,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemSnapshot {
    pub collected_at: DateTime<Local>,
    pub privilege_mode: PrivilegeMode,
    pub smartctl_found: bool,
    pub drives: Vec<DriveReport>,
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else if val >= 100.0 {
        format!("{val:.1} {}", UNITS[idx])
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}

pub fn format_bytes_decimal(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1000.0 && idx < UNITS.len() - 1 {
        val /= 1000.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else if val >= 100.0 {
        format!("{val:.1} {}", UNITS[idx])
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}

pub fn format_power_on_hours(hours: u64) -> String {
    let days = hours / 24;
    let rem_hours = hours % 24;
    if days > 0 {
        format!("{days} days, {rem_hours} hours ({hours} h)")
    } else {
        format!("{hours} hours")
    }
}

pub fn format_remaining_days(days: u32) -> String {
    if days >= 1000 {
        "More than 1000 days".to_string()
    } else if days == 0 {
        "Critical — back up immediately".to_string()
    } else {
        format!("~{days} days")
    }
}
