use crate::model::{DiskStatsSample, DriveKind, PartitionInfo, TemperatureInfo};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct SysfsDisk {
    pub kname: String,
    pub device_path: String,
    pub model: String,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub interface: String,
    pub kind: DriveKind,
    pub size_bytes: u64,
    pub temperature: TemperatureInfo,
    pub partitions: Vec<PartitionInfo>,
}

#[derive(Debug, Deserialize)]
struct LsblkOutput {
    blockdevices: Vec<LsblkDevice>,
}

#[derive(Debug, Deserialize)]
struct LsblkDevice {
    name: String,
    kname: String,
    path: String,
    #[serde(rename = "type")]
    dev_type: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    serial: Option<String>,
    #[serde(default)]
    tran: Option<String>,
    #[serde(default)]
    rota: Option<bool>,
    #[serde(default)]
    mountpoint: Option<String>,
    #[serde(default)]
    fstype: Option<String>,
    #[serde(default)]
    fssize: Option<u64>,
    #[serde(default)]
    fsused: Option<u64>,
    #[serde(default)]
    fsavail: Option<u64>,
    #[serde(rename = "fsuse%", default)]
    fsuse_pct: Option<String>,
    #[serde(default)]
    children: Vec<LsblkDevice>,
}

/// Discover physical block devices using `lsblk -J -b` filtered against `/sys/block`
/// so virtual devices (zram, loop, ram, dm) are excluded.
pub fn discover_physical_disks() -> Result<Vec<SysfsDisk>> {
    let output = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,KNAME,PATH,TYPE,SIZE,MODEL,SERIAL,TRAN,ROTA,MOUNTPOINT,FSTYPE,FSSIZE,FSUSED,FSAVAIL,FSUSE%",
        ])
        .output()
        .context("failed to execute lsblk")?;

    if !output.status.success() {
        anyhow::bail!(
            "lsblk exited with status {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let parsed: LsblkOutput =
        serde_json::from_slice(&output.stdout).context("failed to parse lsblk JSON")?;

    let mut disks = Vec::new();
    for dev in parsed.blockdevices {
        if dev.dev_type != "disk" {
            continue;
        }
        if !is_physical_block_device(&dev.kname) {
            continue;
        }

        let sys_dir = PathBuf::from("/sys/block").join(&dev.kname);
        let firmware = read_trimmed(sys_dir.join("device/firmware_rev"))
            .or_else(|| read_trimmed(sys_dir.join("device/rev")));

        let model = dev
            .model
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| read_trimmed(sys_dir.join("device/model")))
            .unwrap_or_else(|| dev.name.clone())
            .trim()
            .to_string();

        let tran = dev
            .tran
            .clone()
            .unwrap_or_else(|| infer_transport(&dev.kname))
            .to_lowercase();

        let rota = dev.rota.unwrap_or(false);
        let kind = match tran.as_str() {
            "nvme" => DriveKind::Nvme,
            "usb" => DriveKind::Usb,
            "sata" | "sas" | "ata" | "scsi" => {
                if rota {
                    DriveKind::SataHdd
                } else {
                    DriveKind::SataSsd
                }
            }
            _ => {
                if dev.kname.starts_with("nvme") {
                    DriveKind::Nvme
                } else if rota {
                    DriveKind::SataHdd
                } else {
                    DriveKind::Unknown
                }
            }
        };

        let interface = match tran.as_str() {
            "" => kind.label().to_string(),
            other => other.to_uppercase(),
        };

        let temperature = read_hwmon_temperature(&dev.kname);

        let mut partitions = Vec::new();
        collect_partitions(&dev.children, &mut partitions);

        disks.push(SysfsDisk {
            kname: dev.kname,
            device_path: dev.path,
            model,
            serial: dev
                .serial
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            firmware,
            interface,
            kind,
            size_bytes: dev.size.unwrap_or(0),
            temperature,
            partitions,
        });
    }

    Ok(disks)
}

fn collect_partitions(children: &[LsblkDevice], out: &mut Vec<PartitionInfo>) {
    for child in children {
        let fs_use_pct = child
            .fsuse_pct
            .as_deref()
            .and_then(|s| s.trim().trim_end_matches('%').parse::<f64>().ok())
            .or_else(|| match (child.fsused, child.fssize) {
                (Some(u), Some(t)) if t > 0 => Some((u as f64 / t as f64) * 100.0),
                _ => None,
            });

        out.push(PartitionInfo {
            name: child.name.clone(),
            path: child.path.clone(),
            size_bytes: child.size.unwrap_or(0),
            fstype: child.fstype.clone(),
            mountpoint: child.mountpoint.clone(),
            fs_size_bytes: child.fssize,
            fs_used_bytes: child.fsused,
            fs_avail_bytes: child.fsavail,
            fs_use_pct,
        });

        if !child.children.is_empty() {
            collect_partitions(&child.children, out);
        }
    }
}

fn is_physical_block_device(kname: &str) -> bool {
    if kname.starts_with("loop")
        || kname.starts_with("ram")
        || kname.starts_with("zram")
        || kname.starts_with("dm-")
        || kname.starts_with("sr")
        || kname.starts_with("fd")
    {
        return false;
    }
    let sys_path = PathBuf::from("/sys/block").join(kname);
    if let Ok(target) = fs::read_link(&sys_path) {
        let s = target.to_string_lossy();
        if s.contains("/virtual/") {
            return false;
        }
    }
    true
}

fn infer_transport(kname: &str) -> String {
    if kname.starts_with("nvme") {
        "nvme".to_string()
    } else if kname.starts_with("sd") {
        "sata".to_string()
    } else if kname.starts_with("mmcblk") {
        "mmc".to_string()
    } else {
        String::new()
    }
}

/// Read temperature (in °C) from Linux hwmon sysfs for a given block device `kname`.
/// Handles both NVMe (`device/hwmon*`) and SATA drivetemp (`device/hwmon/hwmon*`).
pub fn read_hwmon_temperature(kname: &str) -> TemperatureInfo {
    let base = PathBuf::from("/sys/block").join(kname).join("device");
    let mut candidate_dirs: Vec<PathBuf> = Vec::new();

    if let Ok(entries) = fs::read_dir(&base) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with("hwmon") && entry.path().is_dir() {
                if name_str == "hwmon" {
                    if let Ok(sub) = fs::read_dir(entry.path()) {
                        for s in sub.flatten() {
                            if s.path().is_dir() {
                                candidate_dirs.push(s.path());
                            }
                        }
                    }
                } else {
                    candidate_dirs.push(entry.path());
                }
            }
        }
    }

    for dir in candidate_dirs {
        if let Some(current_c) = read_millideg(dir.join("temp1_input")) {
            let warning_c = read_millideg(dir.join("temp1_max"));
            let critical_c = read_millideg(dir.join("temp1_crit"));
            let min_c = read_millideg(dir.join("temp1_min"));
            return TemperatureInfo {
                current_c: Some(current_c),
                warning_c,
                critical_c,
                min_c,
                max_c: None,
            };
        }
    }

    TemperatureInfo::default()
}

fn read_millideg(path: PathBuf) -> Option<f64> {
    let raw = fs::read_to_string(path).ok()?;
    let val: f64 = raw.trim().parse().ok()?;
    // Guard against bogus negative/uninitialized values
    let c = val / 1000.0;
    if (-40.0..=150.0).contains(&c) {
        Some(c)
    } else {
        None
    }
}

fn read_trimmed(path: impl AsRef<Path>) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// Read `/proc/diskstats` and return a map of `kname -> DiskStatsSample`.
pub fn read_diskstats() -> HashMap<String, DiskStatsSample> {
    let mut map = HashMap::new();
    let Ok(content) = fs::read_to_string("/proc/diskstats") else {
        return map;
    };

    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 14 {
            continue;
        }
        let kname = parts[2].to_string();
        let sectors_read = parts[5].parse::<u64>().unwrap_or(0);
        let sectors_written = parts[9].parse::<u64>().unwrap_or(0);
        let io_in_progress = parts[11].parse::<u64>().unwrap_or(0);
        map.insert(
            kname,
            DiskStatsSample {
                sectors_read,
                sectors_written,
                io_in_progress,
            },
        );
    }

    map
}
