//! Recovery assistant: safe steps, in the right order, for common
//! situations. Shared by the GUI and TUI; the steps adapt to the chosen
//! disk (SSD with TRIM, failing health, system disk).

use crate::drives::{Bus, Disk};
use crate::smart::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Situation {
    DeletedFiles,
    PartitionMissing,
    DriveFailing,
    NotDetected,
    CheckDrive,
}

impl Situation {
    pub const ALL: [Situation; 5] =
        [Situation::DeletedFiles, Situation::PartitionMissing, Situation::DriveFailing, Situation::NotDetected, Situation::CheckDrive];

    pub fn title(self) -> &'static str {
        match self {
            Situation::DeletedFiles => crate::t!("I deleted files by mistake"),
            Situation::PartitionMissing => crate::t!("A partition or drive letter disappeared"),
            Situation::DriveFailing => crate::t!("The drive is failing (errors, clicking, very slow)"),
            Situation::NotDetected => crate::t!("A drive does not show up"),
            Situation::CheckDrive => crate::t!("Check a drive before trusting it"),
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Situation::DeletedFiles => crate::t!("Emptied the trash, Shift+Delete, or a program removed them."),
            Situation::PartitionMissing => crate::t!("\"You need to format the disk\", RAW, unallocated, or a missing drive letter."),
            Situation::DriveFailing => crate::t!("Read errors, SMART warning, freezes when opening files, strange noises."),
            Situation::NotDetected => crate::t!("Plugged in but not listed, or listed with the wrong size."),
            Situation::CheckDrive => crate::t!("A used or new drive: health, details and a full read test."),
        }
    }
}

/// Where a step's button leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Health,
    DriveInfo,
    StorageMap,
    Surface,
    Image,
    LostPartitions,
    Recover,
    Report,
    Overview,
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Health => crate::t!("Check health"),
            Tool::DriveInfo => crate::t!("Drive info"),
            Tool::StorageMap => crate::t!("Storage map"),
            Tool::Surface => crate::t!("Surface scan"),
            Tool::Image => crate::t!("Image the disk"),
            Tool::LostPartitions => crate::t!("Find lost partitions"),
            Tool::Recover => crate::t!("Recover files"),
            Tool::Report => crate::t!("Save a report"),
            Tool::Overview => crate::t!("Show drives"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Step {
    pub title: String,
    pub detail: String,
    pub tool: Option<Tool>,
    /// Important caution, shown highlighted.
    pub caution: bool,
}

fn step(title: &str, detail: &str, tool: Option<Tool>) -> Step {
    Step { title: title.into(), detail: detail.into(), tool, caution: false }
}

fn caution(title: &str, detail: &str) -> Step {
    Step { title: title.into(), detail: detail.into(), tool: None, caution: true }
}

/// What is known about the chosen disk.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub disk: Option<Disk>,
    pub health: Option<Status>,
    /// TRIM support from the drive info, when read.
    pub trim: Option<bool>,
}

impl Context {
    fn ssd(&self) -> bool {
        self.disk.as_ref().is_some_and(|d| d.bus == Bus::Nvme || d.rotational == Some(false))
    }
    fn unhealthy(&self) -> bool {
        matches!(self.health, Some(Status::Warning | Status::Failing))
    }
    fn system(&self) -> bool {
        self.disk.as_ref().is_some_and(|d| d.is_system)
    }
}

pub fn steps(s: Situation, c: &Context) -> Vec<Step> {
    let mut v = Vec::new();
    match s {
        Situation::DeletedFiles => {
            v.push(caution(
                crate::t!("Stop writing to that drive"),
                if c.system() {
                    crate::t!("This is the system drive: everything the computer does writes to it and can overwrite the deleted files. Close programs, do not install anything, and recover as soon as possible.")
                } else {
                    crate::t!("Every file saved there can overwrite what was deleted. Do not install recovery tools on it or copy anything to it.")
                },
            ));
            v.push(step(
                crate::t!("Look in the Recycle Bin / Trash and in backups"),
                crate::t!("Also: cloud sync version history (OneDrive, Google Drive, Dropbox), File History / Previous Versions on Windows, Time Machine or snapshots (Btrfs, ZFS, Timeshift)."),
                None,
            ));
            if c.ssd() && c.trim != Some(false) {
                v.push(caution(
                    crate::t!("This is an SSD: chances are low"),
                    crate::t!("SSDs with TRIM erase deleted blocks within seconds to minutes. Files found below may contain only zeros. Backups and cloud history are the best hope."),
                ));
            }
            v.push(step(
                crate::t!("Have another drive ready"),
                crate::t!("A USB stick or external disk with enough free space. Recovered files are never saved to the drive they came from."),
                None,
            ));
            if c.unhealthy() {
                v.push(step(crate::t!("The drive reports health problems: image it first"), crate::t!("Copy the whole disk to an image, then recover from the image so the failing drive is read only once."), Some(Tool::Image)));
            }
            v.push(step(
                crate::t!("Find and recover the deleted files"),
                crate::t!("Lists files the filesystem still describes (NTFS, FAT, exFAT or ext4), rates each one (good, partly or fully overwritten) and copies the chosen ones to the other drive. Files it no longer describes can often still be found by searching the drive by content."),
                Some(Tool::Recover),
            ));
            v.push(step(crate::t!("Check the recovered files"), crate::t!("Open a few of them before relying on them. Partly overwritten files may open with errors."), None));
        }
        Situation::PartitionMissing => {
            v.push(caution(
                crate::t!("Do not format, initialise or create partitions"),
                crate::t!("If Windows says \"You need to format the disk\" or Disk Management offers to initialise it, click Cancel. Those write over the data you want back."),
            ));
            v.push(step(crate::t!("Check the drive's health"), crate::t!("If it reports problems, image it before anything else."), Some(Tool::Health)));
            if c.unhealthy() {
                v.push(step(crate::t!("Image the disk first"), crate::t!("Work on the image from now on: the scan below can be run on the image file."), Some(Tool::Image)));
            } else {
                v.push(step(crate::t!("Optional: image the disk"), crate::t!("The safest path for important data: experiment on the image, not the original."), Some(Tool::Image)));
            }
            v.push(step(crate::t!("Look at the storage map"), crate::t!("Shows the table, every partition, gaps of unallocated space, and filesystems larger than their partition."), Some(Tool::StorageMap)));
            v.push(step(
                crate::t!("Find the lost partitions"),
                crate::t!("Reads the backup GPT and looks for filesystem headers. Restoring goes through a dry run, and the current table is backed up first, so it can be undone."),
                Some(Tool::LostPartitions),
            ));
            v.push(step(
                crate::t!("Reconnect and check the files"),
                crate::t!("Unplug and replug the drive (or restart). If a filesystem itself is damaged, repair it only after imaging: chkdsk /f on Windows, fsck on Linux."),
                None,
            ));
            v.push(step(crate::t!("If the partition cannot be restored, copy the files out instead"), crate::t!("NTFS files can be read straight from the master file table."), Some(Tool::Recover)));
        }
        Situation::DriveFailing => {
            v.push(caution(
                crate::t!("Every hour of use can make it worse"),
                crate::t!("Do not run chkdsk, defragmenters, benchmarks or a full surface scan on it: they read and write the weakest areas the hardest."),
            ));
            v.push(step(crate::t!("Read the SMART health (harmless)"), crate::t!("Reallocated, pending and uncorrectable sectors show how bad it is."), Some(Tool::Health)));
            v.push(step(crate::t!("Get a destination drive"), crate::t!("At least as large as the failing drive, healthy, and not the same disk."), None));
            v.push(step(
                crate::t!("Image it"),
                crate::t!("Copies the readable data first, skips bad areas, then goes back for them sector by sector. It can be stopped and resumed at any time."),
                Some(Tool::Image),
            ));
            v.push(step(crate::t!("Recover from the image"), crate::t!("Find lost partitions or files using the image file, never the failing drive again."), Some(Tool::Recover)));
            v.push(step(crate::t!("Save a diagnostics report"), crate::t!("Useful for a warranty claim or a technician."), Some(Tool::Report)));
            v.push(caution(
                crate::t!("Clicking or grinding noises?"),
                crate::t!("That is mechanical damage. If the data is valuable, stop now and contact a professional recovery lab: every attempt reduces their chances."),
            ));
        }
        Situation::NotDetected => {
            v.push(step(
                crate::t!("See whether it is listed at all"),
                crate::t!("If it shows up with no partitions or an unknown filesystem, the hardware is fine and this is a partition problem: use \"A partition disappeared\"."),
                Some(Tool::Overview),
            ));
            v.push(step(
                crate::t!("Check the connection"),
                crate::t!("Try another cable and port, a powered USB hub or the enclosure's own power supply (3.5\" drives need it). Some USB enclosures hide drives over 2 TB."),
                None,
            ));
            v.push(caution(
                crate::t!("Do not initialise it"),
                crate::t!("Windows Disk Management may call it \"Not initialised\". Initialising writes a new, empty partition table."),
            ));
            v.push(step(crate::t!("Read its details"), crate::t!("A link running slower than supported points to a cable or port problem. A wrong size or a model like \"SATAFIRM S11\" points to a firmware fault."), Some(Tool::DriveInfo)));
            v.push(step(crate::t!("Save a diagnostics report"), crate::t!("Records what the system sees, for later or for a technician."), Some(Tool::Report)));
        }
        Situation::CheckDrive => {
            v.push(step(crate::t!("Health"), crate::t!("SMART status, error counters and wear."), Some(Tool::Health)));
            v.push(step(crate::t!("Drive info"), crate::t!("Firmware, TRIM, link speed, endurance used."), Some(Tool::DriveInfo)));
            v.push(step(
                crate::t!("Full read test"),
                crate::t!("Reads every block and times it; slow or failing areas show up on the map. Read-only, but takes hours on a large hard disk."),
                Some(Tool::Surface),
            ));
            v.push(step(crate::t!("Storage map"), crate::t!("Partition alignment and layout."), Some(Tool::StorageMap)));
            v.push(step(crate::t!("Save a report"), crate::t!("Keep a record of how the drive looked today."), Some(Tool::Report)));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_adapt_to_the_disk() {
        let ssd = Disk {
            name: "nvme0n1".into(),
            path: String::new(),
            model: String::new(),
            serial: None,
            bus: Bus::Nvme,
            size: 1,
            logical_sector: 512,
            physical_sector: 512,
            rotational: Some(false),
            removable: false,
            is_system: true,
            partitions: vec![],
        };
        let c = Context { disk: Some(ssd), health: Some(Status::Warning), trim: Some(true) };
        let s = steps(Situation::DeletedFiles, &c);
        assert!(s.iter().any(|x| x.title.contains("SSD")));
        assert!(s.iter().any(|x| x.tool == Some(Tool::Image)), "unhealthy → image first");
        assert!(s[0].detail.contains("system drive"));
        let plain = steps(Situation::DeletedFiles, &Context::default());
        assert!(!plain.iter().any(|x| x.title.contains("SSD")));
        for sit in Situation::ALL {
            assert!(!steps(sit, &Context::default()).is_empty());
        }
    }
}
