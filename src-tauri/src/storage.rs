use std::collections::HashSet;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;

const PROBE_TIMEOUT: Duration = Duration::from_secs(4);

fn pending() -> &'static Mutex<HashSet<String>> {
    static PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Reads the folder on a helper thread so a dead network share cannot freeze the caller.
/// A probe that is still hanging counts as offline and is not stacked with a second one.
pub fn probe_online(path: &str) -> bool {
    let first = pending().lock().map(|mut p| p.insert(path.to_string())).unwrap_or(false);
    if !first {
        return false;
    }
    let (tx, rx) = mpsc::channel();
    let owned = path.to_string();
    std::thread::spawn(move || {
        let ok = std::fs::read_dir(&owned).is_ok();
        if let Ok(mut p) = pending().lock() {
            p.remove(&owned);
        }
        let _ = tx.send(ok);
    });
    rx.recv_timeout(PROBE_TIMEOUT).unwrap_or(false)
}

#[derive(Debug, PartialEq, Eq)]
enum WindowsPath {
    Unc,
    Drive(char),
    Other,
}

fn classify_windows_path(path: &str) -> WindowsPath {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with(r"\\?\unc\") {
        return WindowsPath::Unc;
    }
    let trimmed = path.strip_prefix(r"\\?\").unwrap_or(path);
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return WindowsPath::Unc;
    }
    let mut chars = trimmed.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => WindowsPath::Drive(letter),
        _ => WindowsPath::Other,
    }
}

#[cfg(windows)]
mod win {
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetDriveTypeW(root: *const u16) -> u32;
    }
}

#[cfg(windows)]
fn drive_is_remote_or_removable(letter: char) -> bool {
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_REMOTE: u32 = 4;
    let wide: Vec<u16> = format!("{letter}:\\").encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
    let kind = unsafe { win::GetDriveTypeW(wide.as_ptr()) };
    kind == DRIVE_REMOTE || kind == DRIVE_REMOVABLE
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const NETWORK_FSTYPES: &[&str] = &[
    "nfs", "nfs4", "cifs", "smb3", "smbfs", "9p", "afs", "ceph", "glusterfs", "fuse.sshfs", "fuse.rclone",
];

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn unescape_mount_point(raw: &str) -> String {
    raw.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\")
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn fstype_for_path(mountinfo: &str, path: &str) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for line in mountinfo.lines() {
        let Some((head, tail)) = line.split_once(" - ") else { continue };
        let mount_point = unescape_mount_point(head.split_whitespace().nth(4)?);
        let fstype = tail.split_whitespace().next()?.to_string();
        let covers = path == mount_point
            || path.starts_with(&format!("{}/", mount_point.trim_end_matches('/')));
        if covers && best.as_ref().map_or(true, |(len, _)| mount_point.len() >= *len) {
            best = Some((mount_point.len(), fstype));
        }
    }
    best.map(|(_, fstype)| fstype)
}

/// OS-level hint whether a folder lives on a network share or removable media.
// shortcut: macOS is not detected (always local), add statfs when the app is built there.
pub fn detect_remote(path: &str) -> bool {
    #[cfg(windows)]
    {
        match classify_windows_path(path) {
            WindowsPath::Unc => true,
            WindowsPath::Drive(letter) => drive_is_remote_or_removable(letter),
            WindowsPath::Other => false,
        }
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/self/mountinfo")
            .ok()
            .and_then(|info| fstype_for_path(&info, path))
            .is_some_and(|t| NETWORK_FSTYPES.contains(&t.as_str()))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_windows_path_recognizes_unc_and_drive_forms() {
        assert_eq!(classify_windows_path(r"\\nas\photos\2026"), WindowsPath::Unc);
        assert_eq!(classify_windows_path("//nas/photos"), WindowsPath::Unc);
        assert_eq!(classify_windows_path(r"\\?\UNC\nas\photos"), WindowsPath::Unc);
        assert_eq!(classify_windows_path(r"\\?\D:\Fotos"), WindowsPath::Drive('D'));
        assert_eq!(classify_windows_path(r"M:\photo"), WindowsPath::Drive('M'));
        assert_eq!(classify_windows_path("/mnt/photo"), WindowsPath::Other);
    }

    #[test]
    fn fstype_for_path_picks_the_longest_matching_mount_point() {
        let info = "\
24 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
40 24 0:35 / /mnt/photo rw,relatime shared:2 - nfs4 nas:/photo rw
41 40 0:36 / /mnt/photo/local rw,relatime shared:3 - ext4 /dev/sdb1 rw
42 24 0:37 / /mnt/my\\040share rw,relatime shared:4 - cifs //nas/x rw";
        assert_eq!(fstype_for_path(info, "/mnt/photo/2026/a").as_deref(), Some("nfs4"));
        assert_eq!(fstype_for_path(info, "/mnt/photo/local/x").as_deref(), Some("ext4"));
        assert_eq!(fstype_for_path(info, "/mnt/my share/pics").as_deref(), Some("cifs"));
        assert_eq!(fstype_for_path(info, "/home/kurt").as_deref(), Some("ext4"));
        assert!(NETWORK_FSTYPES.contains(&"nfs4") && !NETWORK_FSTYPES.contains(&"ext4"));
    }

    #[cfg(windows)]
    #[test]
    fn detect_remote_flags_unc_but_not_the_system_drive() {
        assert!(detect_remote(r"\\nas\photos"));
        assert!(!detect_remote(r"C:\Windows"));
    }

    #[test]
    fn probe_online_reports_existing_and_missing_folders() {
        let dir = std::env::temp_dir();
        assert!(probe_online(&dir.to_string_lossy()));
        assert!(!probe_online(&dir.join("picauri_no_such_folder_xyz").to_string_lossy()));
    }
}
