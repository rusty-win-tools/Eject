use crate::{
    activity::{Activity, Phase, Sample},
    native::{self, FileSystem, Mapping, Probe},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::HashMap;
use windows_sys::Win32::Storage::FileSystem::*;
use wmi::WMIConnection;

const STORAGE: &str = r"ROOT\Microsoft\Windows\Storage";

#[derive(Deserialize, Default)]
#[serde(rename = "MSFT_Disk", rename_all = "PascalCase")]
struct Disk {
    number: u32,
    path: String,
    friendly_name: String,
    size: u64,
    number_of_partitions: Option<u32>,
    bus_type: u16,
    is_system: Option<bool>,
    is_boot: Option<bool>,
    boot_from_disk: Option<bool>,
    is_offline: Option<bool>,
    is_clustered: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename = "MSFT_Partition", rename_all = "PascalCase")]
pub struct Partition {
    disk_number: u32,
    pub partition_number: u32,
    pub size: u64,
    access_paths: Option<Vec<String>>,
    is_system: Option<bool>,
    is_boot: Option<bool>,
}

impl Partition {
    fn paths(&self) -> &[String] {
        self.access_paths.as_deref().unwrap_or_default()
    }

    fn volume(&self) -> Option<&str> {
        self.paths()
            .iter()
            .map(String::as_str)
            .find(|s| s.starts_with(r"\\?\Volume{"))
    }

    pub fn mounts(&self) -> String {
        self.paths()
            .iter()
            .map(String::as_str)
            .filter(|s| !s.starts_with(r"\\?\"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub number: u32,
    pub interface: String,
    pub name: String,
    pub bus: i32,
    pub bytes: u64,
    pub mapping: Option<Mapping>,
    pub partitions: Vec<Partition>,
}

impl Identity {
    pub fn mounts(&self) -> String {
        let mounts = self
            .partitions
            .iter()
            .map(Partition::mounts)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        if mounts.is_empty() {
            "No mount points".into()
        } else {
            mounts
        }
    }

    pub fn name(&self) -> String {
        format!("Disk {} · {}", self.number, self.name)
    }

    #[allow(non_upper_case_globals)]
    pub fn connection(&self) -> &'static str {
        match self.bus {
            BusTypeUsb => "USB",
            BusTypeSd => "SD",
            BusType1394 => "IEEE 1394",
            BusTypeMmc => "MMC",
            BusTypeSata => "SATA",
            BusTypeNvme => "NVMe",
            BusTypeScsi => "SCSI",
            _ => "Other",
        }
    }
}

#[derive(Clone)]
pub struct Drive {
    pub id: Identity,
    pub filesystems: HashMap<u32, Result<FileSystem, String>>,
    pub blocked: Option<String>,
    pub activity: Activity,
}

impl Drive {
    pub fn ready(&self) -> Result<&Mapping> {
        if let Some(reason) = &self.blocked {
            bail!("{reason}");
        }
        let phase = self.activity.phase();
        ensure!(phase == Phase::Idle, "{}", phase.guidance());
        self.id
            .mapping
            .as_ref()
            .context("No verified removable device")
    }
}

fn protected(disk: &Disk, parts: &[Partition]) -> bool {
    disk.is_system == Some(true)
        || disk.is_boot == Some(true)
        || disk.boot_from_disk == Some(true)
        || parts
            .iter()
            .any(|p| p.is_system == Some(true) || p.is_boot == Some(true))
}

#[allow(non_upper_case_globals)]
fn external(bus: i32, probe: Option<&Probe>) -> bool {
    matches!(bus, BusTypeUsb | BusTypeSd | BusType1394)
        || probe.is_some_and(|p| p.removable_medium || p.hotplug)
}

#[allow(non_upper_case_globals)]
fn verify(disk: &Disk, parts: &[Partition], probe: Probe) -> Result<()> {
    ensure!(
        !protected(disk, parts)
            && disk.is_system == Some(false)
            && disk.is_boot == Some(false)
            && parts
                .iter()
                .all(|p| p.is_boot == Some(false) && p.is_system == Some(false)),
        "Cannot rule out a Windows boot or system disk"
    );
    ensure!(
        disk.is_clustered == Some(false) && disk.is_offline == Some(false) && disk.size > 0,
        "The disk is offline, shared or has no media"
    );
    ensure!(
        disk.number_of_partitions == Some(parts.len() as u32)
            && parts
                .windows(2)
                .all(|p| p[0].partition_number != p[1].partition_number),
        "The partition list changed or is incomplete. Refresh and review it"
    );
    ensure!(
        probe.bus == i32::from(disk.bus_type),
        "The disk transport changed or is ambiguous"
    );
    ensure!(
        matches!(probe.bus, BusTypeUsb | BusType1394)
            || (matches!(probe.bus, BusTypeSd | BusTypeMmc) && probe.removable_medium),
        "Cannot rule out internal storage. Monitoring only"
    );
    Ok(())
}

fn inspect(disk: Disk, mut partitions: Vec<Partition>) -> Option<Drive> {
    if protected(&disk, &partitions) {
        return None;
    }
    let bus = i32::from(disk.bus_type);
    let probe = native::probe(&disk.path, disk.number);
    if !external(bus, probe.as_ref().ok()) {
        return None;
    }
    partitions.sort_by_key(|p| p.partition_number);
    for part in &mut partitions {
        if let Some(paths) = &mut part.access_paths {
            paths.sort_unstable();
        }
    }
    let mapping = probe.and_then(|probe| {
        verify(&disk, &partitions, probe)?;
        native::mapping(&disk.path, probe)
    });
    let mut blocked = mapping.as_ref().err().map(|e| format!("{e:#}"));
    let mut filesystems = HashMap::new();
    for p in &partitions {
        let Some(volume) = p.volume() else {
            if !p.paths().is_empty() {
                blocked = Some("A mounted partition has no verifiable volume ID".into());
            }
            continue;
        };
        if let Err(e) = native::check_extent(volume, disk.number) {
            blocked = Some(format!(
                "Cannot verify partition {}: {e:#}",
                p.partition_number
            ));
            continue;
        }
        let info = native::filesystem(volume).map_err(|e| format!("{e:#}"));
        filesystems.insert(p.partition_number, info);
    }
    Some(Drive {
        id: Identity {
            number: disk.number,
            interface: disk.path,
            name: disk.friendly_name,
            bus,
            bytes: disk.size,
            mapping: mapping.ok(),
            partitions,
        },
        filesystems,
        blocked,
        activity: Activity::default(),
    })
}

pub fn discover() -> Result<Vec<Drive>> {
    let storage = WMIConnection::with_namespace_path(STORAGE)
        .context("Cannot connect to Windows Storage Management")?;
    let disks: Vec<Disk> = storage.query().context("Cannot enumerate physical disks")?;
    let partitions: Vec<Partition> = storage.query().context("Cannot enumerate partitions")?;
    let mut drives = Vec::new();
    for disk in disks {
        let parts = partitions
            .iter()
            .filter(|p| p.disk_number == disk.number)
            .cloned()
            .collect();
        if let Some(drive) = inspect(disk, parts) {
            drives.push(drive);
        }
    }
    drives.sort_by_key(|drive| drive.id.number);
    ensure!(
        drives.windows(2).all(|p| p[0].id.number != p[1].id.number),
        "Overlapping disk numbers. Refresh after Windows finishes detecting storage"
    );
    Ok(drives)
}

#[derive(Deserialize)]
#[serde(
    rename = "Win32_PerfRawData_PerfDisk_PhysicalDisk",
    rename_all = "PascalCase"
)]
struct Counter {
    name: String,
    disk_read_bytes_persec: u64,
    disk_write_bytes_persec: u64,
    disk_transfers_persec: u32,
    current_disk_queue_length: u32,
    #[serde(rename = "Timestamp_PerfTime")]
    ticks: u64,
    #[serde(rename = "Frequency_PerfTime")]
    frequency: u64,
}

pub fn samples() -> Result<HashMap<u32, Sample>> {
    let counters: Vec<Counter> = WMIConnection::new()?
        .query()
        .context("Cannot read Windows physical disk counters")?;
    let mut result = HashMap::new();
    for counter in counters {
        // Windows names an instance "2 E: F:" for all partitions of disk 2.
        let Some(number) = counter
            .name
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let sample = Sample {
            ticks: counter.ticks,
            frequency: counter.frequency,
            read: counter.disk_read_bytes_persec,
            written: counter.disk_write_bytes_persec,
            transfers: counter.disk_transfers_persec,
            queue: counter.current_disk_queue_length,
        };
        ensure!(
            result.insert(number, sample).is_none(),
            "Ambiguous counters for Disk {number}"
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_unknown_and_internal_devices_are_never_eligible() {
        let mut disk = Disk {
            number_of_partitions: Some(1),
            size: 4096,
            bus_type: BusTypeUsb as u16,
            is_system: Some(false),
            is_boot: Some(false),
            is_clustered: Some(false),
            is_offline: Some(false),
            boot_from_disk: Some(false),
            ..Disk::default()
        };
        let mut parts = [Partition {
            is_system: Some(false),
            is_boot: Some(false),
            ..Partition::default()
        }];
        let mut probe = Probe {
            bus: BusTypeUsb,
            removable_medium: false,
            hotplug: true,
        };
        assert!(
            verify(&disk, &parts, probe).is_ok(),
            "USB hard drives may report fixed media"
        );
        disk.is_boot = Some(true);
        assert!(verify(&disk, &parts, probe).is_err());
        disk.is_boot = Some(false);
        disk.is_system = None;
        assert!(verify(&disk, &parts, probe).is_err());
        disk.is_system = Some(false);
        parts[0].is_system = Some(true);
        assert!(verify(&disk, &parts, probe).is_err());
        parts[0].is_system = Some(false);
        assert!(verify(&disk, &[], probe).is_err());
        probe.bus = BusTypeSata;
        assert!(verify(&disk, &parts, probe).is_err());
        disk.bus_type = BusTypeSata as u16;
        assert!(
            verify(&disk, &parts, probe).is_err(),
            "Hotplug alone is insufficient"
        );
        probe.bus = BusTypeMmc;
        disk.bus_type = BusTypeMmc as u16;
        assert!(
            verify(&disk, &parts, probe).is_err(),
            "Do not offer eMMC removal"
        );
    }

    #[test]
    #[ignore = "Read-only integration check; needs local Windows storage and performance providers"]
    fn live_read_only_mapping_and_counters() -> Result<()> {
        let storage = WMIConnection::with_namespace_path(STORAGE)?;
        let disks: Vec<Disk> = storage.query()?;
        let system = disks
            .iter()
            .find(|disk| disk.is_boot == Some(true))
            .context("No boot disk")?;
        let drives = discover()?;
        assert!(drives.iter().all(|d| d.id.number != system.number));
        let probe = native::probe(&system.path, system.number)?;
        assert_eq!(probe.bus, i32::from(system.bus_type));
        native::disk_node(&system.path)?;
        let partitions: Vec<Partition> = storage.query()?;
        let volume = partitions
            .iter()
            .find(|p| p.is_boot == Some(true))
            .and_then(Partition::volume)
            .context("No boot volume")?;
        native::check_extent(volume, system.number)?;
        assert!(native::filesystem(volume)?.total > 0);
        let sample = samples()?;
        assert!(sample.get(&system.number).is_some_and(|s| s.frequency > 0));
        Ok(())
    }
}
