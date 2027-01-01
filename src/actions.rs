//! The maintenance actions offered by the app.

use std::collections::HashSet;
use std::fs::{self, FileType};
use std::path::{Path, PathBuf};

use crate::dns::{self, DnsChoice};
use crate::runner::{self, Logger};
use crate::system;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    DisableUpdate,
    EnableUpdate,
    DisableTelemetry,
    EnableTelemetry,
    SystemFileChecker,
    Chkdsk,
    DiskCleanup,
    ClearTemp,
    ResetNetwork,
    SetDns(DnsChoice),
    RemoveLicense,
    ActivateWindows,
}

/// The actions as they appear in the side panel, grouped by topic.
pub const GROUPS: &[(&str, &[Action])] = &[
    ("Windows Update", &[Action::DisableUpdate, Action::EnableUpdate]),
    (
        "Telemetry",
        &[Action::DisableTelemetry, Action::EnableTelemetry],
    ),
    (
        "Repair and cleanup",
        &[
            Action::SystemFileChecker,
            Action::Chkdsk,
            Action::DiskCleanup,
            Action::ClearTemp,
        ],
    ),
    ("Network", &[Action::ResetNetwork]),
    (
        "DNS servers",
        &[
            Action::SetDns(DnsChoice::Cloudflare),
            Action::SetDns(DnsChoice::Google),
            Action::SetDns(DnsChoice::Quad9),
            Action::SetDns(DnsChoice::Automatic),
        ],
    ),
    (
        "License",
        &[Action::RemoveLicense, Action::ActivateWindows],
    ),
];

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::DisableUpdate => "Disable Windows Update",
            Action::EnableUpdate => "Enable Windows Update",
            Action::DisableTelemetry => "Disable telemetry and diagnostics",
            Action::EnableTelemetry => "Enable telemetry and diagnostics",
            Action::SystemFileChecker => "Repair system files (SFC)",
            Action::Chkdsk => "Disk error checking (CHKDSK)",
            Action::DiskCleanup => "Disk Cleanup (CLEANMGR)",
            Action::ClearTemp => "Clear temporary files",
            Action::ResetNetwork => "Flush DNS and reset network",
            Action::SetDns(DnsChoice::Cloudflare) => "Use Cloudflare DNS",
            Action::SetDns(DnsChoice::Google) => "Use Google DNS",
            Action::SetDns(DnsChoice::Quad9) => "Use Quad9 DNS",
            Action::SetDns(DnsChoice::Automatic) => "Automatic DNS (default)",
            Action::RemoveLicense => "Remove Windows product key",
            Action::ActivateWindows => "Activate Windows (KMS)",
        }
    }

    /// The text on the button. The DNS services are short, to share one row.
    pub fn button_label(self) -> &'static str {
        match self {
            Action::SetDns(choice) if self.shares_row() => choice.name(),
            _ => self.label(),
        }
    }

    /// Whether the button goes side by side with others like it.
    pub fn shares_row(self) -> bool {
        matches!(self, Action::SetDns(choice) if choice != DnsChoice::Automatic)
    }

    pub fn description(self) -> &'static str {
        match self {
            Action::DisableUpdate => "Stops the wuauserv service and sets it to disabled.",
            Action::EnableUpdate => "Sets the wuauserv service to automatic and starts it.",
            Action::DisableTelemetry => "Sets the DiagTrack and dmwappushservice services to disabled.",
            Action::EnableTelemetry => "Sets the DiagTrack and dmwappushservice services to automatic.",
            Action::SystemFileChecker => {
                "Runs sfc /scannow to find and repair missing or corrupted system files. Takes a while."
            }
            Action::Chkdsk => {
                "Runs chkdsk /f /r on the system drive in a console window. \
                 It will offer to schedule the check for the next restart."
            }
            Action::DiskCleanup => "Opens the Windows Disk Cleanup tool.",
            Action::ClearTemp => {
                "Deletes the contents of the default user and Windows temporary folders. Files in use are skipped."
            }
            Action::ResetNetwork => {
                "Runs ipconfig /flushdns, netsh winsock reset and netsh int ip reset. Needs a restart."
            }
            Action::SetDns(DnsChoice::Cloudflare) => {
                "Uses 1.1.1.1 and 1.0.0.1 on the active Ethernet and Wi-Fi connections. Fast and private."
            }
            Action::SetDns(DnsChoice::Google) => {
                "Uses 8.8.8.8 and 8.8.4.4 on the active Ethernet and Wi-Fi connections."
            }
            Action::SetDns(DnsChoice::Quad9) => {
                "Uses 9.9.9.9 and 149.112.112.112 on the active Ethernet and Wi-Fi connections. \
                 Blocks known malicious sites."
            }
            Action::SetDns(DnsChoice::Automatic) => {
                "Goes back to the DNS servers your router provides, the Windows default."
            }
            Action::RemoveLicense => "Uninstalls the current product key (slmgr /upk). Windows becomes unactivated.",
            Action::ActivateWindows => {
                "Installs a generic KMS client key for your Windows edition, points it at a \
                 public KMS server and activates. Uses slmgr.vbs. Needs internet access."
            }
        }
    }

    /// Actions that are hard to undo ask for confirmation first.
    pub fn confirmation(self) -> Option<&'static str> {
        match self {
            Action::RemoveLicense => Some(
                "This uninstalls the Windows product key and leaves Windows unactivated. Continue?",
            ),
            Action::ResetNetwork => Some(
                "This resets Winsock and the TCP/IP settings. Custom network settings may be lost \
                 and a restart is needed. Continue?",
            ),
            Action::Chkdsk => Some(
                "CHKDSK /f /r can take hours and usually runs at the next restart. Continue?",
            ),
            Action::ActivateWindows => Some(
                "This installs a generic KMS client key and activates Windows against a public \
                 KMS server (kms8.msguides.com). Only use this on a machine you own. Continue?",
            ),
            _ => None,
        }
    }

    /// Runs the action. Called on a worker thread.
    pub fn run(self, log: &Logger) {
        match self {
            Action::DisableUpdate => {
                runner::run(log, "net", &["stop", "wuauserv"]);
                runner::run(log, "sc", &["config", "wuauserv", "start=", "disabled"]);
            }
            Action::EnableUpdate => {
                runner::run(log, "sc", &["config", "wuauserv", "start=", "auto"]);
                runner::run(log, "net", &["start", "wuauserv"]);
            }
            Action::DisableTelemetry => {
                runner::run(log, "sc", &["config", "dmwappushservice", "start=", "disabled"]);
                runner::run(log, "sc", &["config", "DiagTrack", "start=", "disabled"]);
            }
            Action::EnableTelemetry => {
                runner::run(log, "sc", &["config", "dmwappushservice", "start=", "auto"]);
                runner::run(log, "sc", &["config", "DiagTrack", "start=", "auto"]);
            }
            Action::SystemFileChecker => {
                runner::run(log, "sfc", &["/scannow"]);
            }
            Action::Chkdsk => {
                let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
                runner::run_in_console(log, "chkdsk", &format!("{drive} /f /r"));
            }
            Action::DiskCleanup => runner::launch(log, "cleanmgr"),
            Action::ClearTemp => clear_temp_folders(log),
            Action::ResetNetwork => {
                runner::run(log, "ipconfig", &["/flushdns"]);
                runner::run(log, "netsh", &["winsock", "reset"]);
                runner::run(log, "netsh", &["int", "ip", "reset"]);
                log.line("Restart your computer for the reset to take full effect.");
            }
            Action::SetDns(choice) => dns::apply(log, choice),
            Action::RemoveLicense => {
                let slmgr = windows_dir().join(r"System32\slmgr.vbs");
                let slmgr = slmgr.to_string_lossy();
                runner::run(log, "cscript", &["//nologo", &slmgr, "/upk"]);
                log.line("Restart your computer.");
            }
            Action::ActivateWindows => activate_windows(log),
        }
    }
}

fn windows_dir() -> PathBuf {
    system::windows_dir().unwrap_or_else(|_| PathBuf::from(r"C:\Windows"))
}

/// KMS client keys per edition (same table as the Python version).
/// Matched against the tail of the edition string, so both
/// "Windows 10 Pro" and "Windows 11 Professional N" resolve correctly.
const KMS_KEYS: &[(&str, &str)] = &[
    ("Home N",         "3KHY7-WNT83-DGQKR-F7HPR-844BM"),
    ("Home",           "TX9XD-98N7V-6WMQ6-BX7FG-H8Q99"),
    ("Professional N", "MH37W-N47XK-V7XM9-C7227-GCQG9"),
    ("Professional",   "W269N-WFGWX-YVC9B-4J6C9-T83GX"),
    ("Pro N",          "MH37W-N47XK-V7XM9-C7227-GCQG9"),
    ("Pro",            "W269N-WFGWX-YVC9B-4J6C9-T83GX"),
    ("Education N",    "2WH4N-8QGBV-H22JP-CT43Q-MDWWJ"),
    ("Education",      "NW6C2-QMPVW-D7KKK-3GKT6-VCFB2"),
    ("Enterprise N",   "DPH2V-TTNVB-4X9Q3-TJR4H-KHJW4"),
    ("Enterprise",     "NPPR9-FWDCX-D2C8J-H872K-2YT43"),
];

/// Returns the Windows caption, e.g. "Microsoft Windows 11 Pro".
fn windows_caption(log: &Logger) -> Option<String> {
    let output = std::process::Command::new(system::program("powershell").ok()?)
        .args([
            "-NoProfile",
            "-Command",
            "(Get-CimInstance Win32_OperatingSystem).Caption",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        log.line("Could not detect the Windows edition.");
        return None;
    }
    let caption = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if caption.is_empty() {
        log.line("Could not detect the Windows edition.");
        None
    } else {
        Some(caption)
    }
}

/// Strips "Microsoft Windows 10 " / "Microsoft Windows 11 " and looks up the KMS key.
fn kms_key_for(caption: &str) -> Option<(&'static str, &'static str)> {
    let edition = caption
        .replace("Microsoft Windows 10 ", "")
        .replace("Microsoft Windows 11 ", "");
    let edition = edition.trim();

    // Longest match first so "Pro N" wins over "Pro", "Home N" over "Home", etc.
    let mut best: Option<(&'static str, &'static str)> = None;
    for (name, key) in KMS_KEYS {
        let matches = edition.eq_ignore_ascii_case(name)
            || edition
                .to_ascii_lowercase()
                .ends_with(&format!(" {}", name.to_ascii_lowercase()));
        if matches && best.map_or(true, |(b, _)| name.len() > b.len()) {
            best = Some((name, key));
        }
    }
    best
}

fn activate_windows(log: &Logger) {
    let Some(caption) = windows_caption(log) else {
        return;
    };
    log.line(format!("Detected: {caption}"));

    let Some((edition, key)) = kms_key_for(&caption) else {
        log.line(format!("No KMS key known for edition '{caption}'."));
        return;
    };

    log.line(format!("Edition: {edition}"));
    log.line(format!("Serial key: {key}"));
    log.line("Activating Windows...");

    let slmgr = windows_dir().join(r"System32\slmgr.vbs");
    let slmgr = slmgr.to_string_lossy();

    // slmgr //b is a cscript-specific flag: run in batch mode (no UI).
    runner::run(log, "cscript", &["//nologo", &slmgr, "//b", "/ipk", key]);
    runner::run(
        log,
        "cscript",
        &["//nologo", &slmgr, "//b", "/skms", "kms8.msguides.com"],
    );
    runner::run(log, "cscript", &["//nologo", &slmgr, "/ato"]);

    log.line("Windows activation requested.");
    log.line("Restart your computer.");
}

/// Cleans the default temporary folders of the user and of Windows.
///
/// TEMP and TMP only decide what to report, never what to delete: they can
/// point anywhere, including a whole drive or a folder with documents.
fn clear_temp_folders(log: &Logger) {
    let mut folders = Vec::new();
    for parent in [system::local_app_data(), system::windows_dir()] {
        match parent {
            Ok(parent) => folders.push(parent.join("Temp")),
            Err(err) => log.line(format!("Could not find a temporary folder: {err}")),
        }
    }

    let (mut removed, mut skipped) = (0usize, 0usize);
    for dir in &folders {
        let (r, s) = clean_folder(log, dir);
        removed += r;
        skipped += s;
    }

    let configured = ["TEMP", "TMP"]
        .iter()
        .filter_map(|var| std::env::var_os(var).map(PathBuf::from));
    for dir in custom_temp_folders(configured, &folders) {
        log.line(format!(
            "Not cleaned: {} (custom temporary folder, check it yourself).",
            dir.display()
        ));
    }

    log.line(format!(
        "Done. Removed {removed} items, skipped {skipped} (in use or not allowed)."
    ));
}

/// Deletes the contents of a folder. Returns how many items were removed and
/// skipped. A folder that is itself a link is left alone.
fn clean_folder(log: &Logger, dir: &Path) -> (usize, usize) {
    let (mut removed, mut skipped) = (0, 0);
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_symlink() => {
            log.line(format!("Not cleaned: {} is a link.", dir.display()));
            return (removed, skipped);
        }
        Ok(meta) if meta.is_dir() => {}
        _ => return (removed, skipped),
    }

    log.line(format!("Cleaning {}", dir.display()));
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            log.line(format!("  could not read it: {err}"));
            return (removed, skipped);
        }
    };
    for entry in entries.flatten() {
        let removed_ok = entry
            .file_type()
            .map(|ft| remove_entry(&entry.path(), ft))
            .unwrap_or(false);
        if removed_ok {
            removed += 1;
        } else {
            skipped += 1;
        }
    }
    (removed, skipped)
}

/// The configured folders that exist and are not inside a default one.
fn custom_temp_folders(
    configured: impl Iterator<Item = PathBuf>,
    defaults: &[PathBuf],
) -> Vec<PathBuf> {
    let defaults: Vec<PathBuf> = defaults
        .iter()
        .filter_map(|dir| fs::canonicalize(dir).ok())
        .collect();
    let mut seen = HashSet::new();
    configured
        .filter(|dir| {
            // Canonical paths also resolve short names like C:\Users\LONGNA~1.
            fs::canonicalize(dir).is_ok_and(|path| {
                !defaults.iter().any(|default| path.starts_with(default)) && seen.insert(path)
            })
        })
        .collect()
}

/// Deletes a file or a folder tree, as much of it as possible.
/// Links and junctions are removed themselves; their targets are never touched.
fn remove_entry(path: &Path, file_type: FileType) -> bool {
    if file_type.is_symlink() {
        return fs::remove_file(path).or_else(|_| fs::remove_dir(path)).is_ok();
    }
    if file_type.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                if let Ok(ft) = entry.file_type() {
                    remove_entry(&entry.path(), ft);
                }
            }
        }
        return fs::remove_dir(path).is_ok();
    }
    remove_file(path)
}

fn remove_file(path: &Path) -> bool {
    if fs::remove_file(path).is_ok() {
        return true;
    }
    // Read-only files cannot be deleted until the attribute is cleared.
    match fs::metadata(path) {
        Ok(meta) if meta.permissions().readonly() => {
            let mut permissions = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions).is_ok() && fs::remove_file(path).is_ok()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_nested_tree_with_read_only_file() {
        let root = std::env::temp_dir().join(format!("wt_test_{}", std::process::id()));
        let nested = root.join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        let file = nested.join("ro.txt");
        fs::write(&file, "x").unwrap();
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();

        let ft = fs::symlink_metadata(&root).unwrap().file_type();
        assert!(remove_entry(&root, ft));
        assert!(!root.exists());
    }

    /// An empty folder for one test, deleted at the end.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("wt_{name}_{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn test_log() -> Logger {
        Logger::new(std::sync::mpsc::channel().0, eframe::egui::Context::default())
    }

    /// Creates a junction, which unlike a symlink needs no special rights.
    fn junction(link: &Path, target: &Path) {
        let status = std::process::Command::new(system::program("cmd").unwrap())
            .args(["/c", "mklink", "/J"])
            .args([link, target])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn cleans_the_contents_and_keeps_link_targets() {
        let root = TestDir::new("clean");
        let (temp, documents) = (root.0.join("Temp"), root.0.join("Documents"));
        fs::create_dir_all(temp.join("sub")).unwrap();
        fs::create_dir(&documents).unwrap();
        fs::write(temp.join("sub").join("a.txt"), "x").unwrap();
        fs::write(documents.join("keep.txt"), "x").unwrap();
        junction(&temp.join("link"), &documents);

        assert_eq!(clean_folder(&test_log(), &temp), (2, 0));
        assert!(temp.is_dir());
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
        assert!(documents.join("keep.txt").exists());
    }

    #[test]
    fn does_not_clean_a_temp_folder_that_is_a_link() {
        let root = TestDir::new("link");
        let (temp, documents) = (root.0.join("Temp"), root.0.join("Documents"));
        fs::create_dir(&documents).unwrap();
        fs::write(documents.join("keep.txt"), "x").unwrap();
        junction(&temp, &documents);

        assert_eq!(clean_folder(&test_log(), &temp), (0, 0));
        assert!(documents.join("keep.txt").exists());
    }

    #[test]
    fn reports_only_custom_temp_folders() {
        let root = TestDir::new("custom");
        let (default, custom) = (root.0.join("Temp"), root.0.join("Other"));
        let session = default.join("1");
        fs::create_dir_all(&session).unwrap();
        fs::create_dir(&custom).unwrap();

        let configured = [
            default.clone(),
            session,
            custom.clone(),
            custom.clone(),
            root.0.join("missing"),
        ];
        assert_eq!(
            custom_temp_folders(configured.into_iter(), &[default]),
            [custom]
        );
    }

    #[test]
    fn resolves_kms_key_for_windows_11_pro() {
        assert_eq!(
            kms_key_for("Microsoft Windows 11 Pro"),
            Some(("Pro", "W269N-WFGWX-YVC9B-4J6C9-T83GX"))
        );
    }

    #[test]
    fn resolves_kms_key_for_professional_n_prefers_longest_match() {
        assert_eq!(
            kms_key_for("Microsoft Windows 10 Professional N"),
            Some(("Professional N", "MH37W-N47XK-V7XM9-C7227-GCQG9"))
        );
    }

    #[test]
    fn resolves_kms_key_for_home_n_prefers_longest_match() {
        assert_eq!(
            kms_key_for("Microsoft Windows 10 Home N"),
            Some(("Home N", "3KHY7-WNT83-DGQKR-F7HPR-844BM"))
        );
    }

    #[test]
    fn returns_none_for_unknown_edition() {
        assert_eq!(kms_key_for("Microsoft Windows 10 IoT Core"), None);
    }
}