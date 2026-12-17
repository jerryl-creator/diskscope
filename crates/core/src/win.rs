//! Thin Win32 helpers. Structures returned by IOCTLs are parsed from raw
//! byte buffers at documented offsets, which keeps this independent of
//! `windows-sys` struct layout changes between versions.

use std::io;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    GetVolumeInformationW, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

pub const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct Handle(pub HANDLE);

impl Handle {
    fn open(path: &str, access: u32) -> io::Result<Self> {
        let w = wide(path);
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null_mut(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Handle(h))
        }
    }
    /// Metadata-only access; works without Administrator.
    pub fn open_query(path: &str) -> io::Result<Self> {
        Self::open(path, 0)
    }
    /// Read/write access, needed for SMART pass-through. Requires Administrator.
    pub fn open_rw(path: &str) -> io::Result<Self> {
        Self::open(path, GENERIC_READ | GENERIC_WRITE)
    }

    pub fn ioctl(&self, code: u32, input: &[u8], out_len: usize) -> io::Result<Vec<u8>> {
        ioctl_raw(self.0, code, input, out_len)
    }
}

/// DeviceIoControl on a handle owned elsewhere (e.g. a `std::fs::File`).
pub fn ioctl_raw(handle: HANDLE, code: u32, input: &[u8], out_len: usize) -> io::Result<Vec<u8>> {
    {
        let mut out = vec![0u8; out_len];
        let mut returned = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                handle,
                code,
                if input.is_empty() { null_mut() } else { input.as_ptr() as *mut _ },
                input.len() as u32,
                out.as_mut_ptr() as *mut _,
                out.len() as u32,
                &mut returned,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        out.truncate(returned as usize);
        Ok(out)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// IOCTL_STORAGE_QUERY_PROPERTY with `PropertyStandardQuery`.
pub fn storage_property(h: &Handle, property_id: u32) -> io::Result<Vec<u8>> {
    let mut q = [0u8; 12];
    q[0..4].copy_from_slice(&property_id.to_le_bytes());
    h.ioctl(IOCTL_STORAGE_QUERY_PROPERTY, &q, 1024)
}

pub fn u32_at(b: &[u8], off: usize) -> u32 {
    b.get(off..off + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .unwrap_or(0)
}
pub fn u64_at(b: &[u8], off: usize) -> u64 {
    b.get(off..off + 8)
        .map(|s| u64::from_le_bytes(s.try_into().unwrap()))
        .unwrap_or(0)
}
/// NUL-terminated ASCII string at `off` (0 = absent).
pub fn cstr_at(b: &[u8], off: usize) -> Option<String> {
    if off == 0 || off >= b.len() {
        return None;
    }
    let end = b[off..].iter().position(|&c| c == 0).map_or(b.len(), |p| off + p);
    let s = String::from_utf8_lossy(&b[off..end]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

pub fn logical_drives() -> u32 {
    unsafe { GetLogicalDrives() }
}

pub fn disk_free(root: &str) -> io::Result<(u64, u64)> {
    let w = wide(root);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    if unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((total, avail))
}

pub fn fs_name(root: &str) -> Option<String> {
    let w = wide(root);
    let mut name = [0u16; 64];
    let ok = unsafe {
        GetVolumeInformationW(
            w.as_ptr(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Some(String::from_utf16_lossy(&name[..end]))
}

/// True for fixed and removable drives. Network, optical and RAM drives
/// are skipped: opening them can block for a long time.
pub fn is_local_drive(root: &str) -> bool {
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    let w = wide(root);
    matches!(unsafe { GetDriveTypeW(w.as_ptr()) }, DRIVE_REMOVABLE | DRIVE_FIXED)
}

/// True when the process runs elevated (as Administrator).
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token: HANDLE = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let token = Handle(token);
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    ok != 0 && elevation.TokenIsElevated != 0
}

/// A topmost warning message box (the background health check's
/// notification; the GUI program has no console to print to).
pub fn message_box(title: &str, body: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (t, b) = (wide(title), wide(body));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(null_mut(), b.as_ptr(), t.as_ptr(), MB_OK | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND);
    }
}

/// Locks and dismounts the volumes `mounts` ("D:\\" or "D:") so their
/// disk can be written raw. The locks hold until the handles are dropped.
pub fn lock_volumes(mounts: &[String]) -> io::Result<Vec<Handle>> {
    const FSCTL_LOCK_VOLUME: u32 = 0x0009_0018;
    const FSCTL_DISMOUNT_VOLUME: u32 = 0x0009_0020;
    let mut out = Vec::new();
    for m in mounts {
        let v = m.trim_end_matches('\\');
        if v.len() != 2 || !v.ends_with(':') {
            continue; // folder mount points: the disk-level wipe drops them
        }
        let h = Handle::open_rw(&format!(r"\\.\{v}"))?;
        h.ioctl(FSCTL_LOCK_VOLUME, &[], 0).map_err(|e| io::Error::other(crate::tf!("{v} is in use and could not be locked ({e})")))?;
        h.ioctl(FSCTL_DISMOUNT_VOLUME, &[], 0).map_err(|e| io::Error::other(crate::tf!("{v} could not be dismounted ({e})")))?;
        out.push(h);
    }
    Ok(out)
}

/// Flushes, locks and dismounts every volume on disk `disk` (the N of
/// PhysicalDriveN), with or without a drive letter, before its partition
/// table is written. A volume can still hold writes in memory after its
/// letter was removed; when Windows re-reads the table those would be
/// lost. Fails, so nothing is written, if a program has files open on one.
/// The locks hold until the handles are dropped.
pub fn lock_disk_volumes(disk: u32) -> io::Result<Vec<Handle>> {
    use windows_sys::Win32::Storage::FileSystem::{FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, FlushFileBuffers};
    const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
    const FSCTL_LOCK_VOLUME: u32 = 0x0009_0018;
    const FSCTL_DISMOUNT_VOLUME: u32 = 0x0009_0020;
    let mut names = Vec::new();
    let mut buf = [0u16; 260];
    let find = unsafe { FindFirstVolumeW(buf.as_mut_ptr(), buf.len() as u32) };
    if find == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    loop {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        names.push(String::from_utf16_lossy(&buf[..n]));
        if unsafe { FindNextVolumeW(find, buf.as_mut_ptr(), buf.len() as u32) } == 0 {
            break;
        }
    }
    unsafe { FindVolumeClose(find) };
    let mut out = Vec::new();
    for name in names {
        // "\\?\Volume{…}\": the volume itself is the name without the slash.
        let v = name.trim_end_matches('\\');
        let Ok(q) = Handle::open_query(v) else { continue };
        let Ok(ext) = q.ioctl(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], 8 + 24 * 8) else { continue };
        let count = u32_at(&ext, 0) as usize;
        if !(0..count).any(|e| 8 + e * 24 + 24 <= ext.len() && u32_at(&ext, 8 + e * 24) == disk) {
            continue;
        }
        let h = Handle::open_rw(v)?;
        unsafe { FlushFileBuffers(h.0) };
        h.ioctl(FSCTL_LOCK_VOLUME, &[], 0).map_err(|e| io::Error::other(crate::tf!("a volume on this disk is in use by a program and could not be locked ({e}); close it and try again")))?;
        h.ioctl(FSCTL_DISMOUNT_VOLUME, &[], 0).map_err(|e| io::Error::other(crate::tf!("a volume on this disk could not be dismounted ({e})")))?;
        out.push(h);
    }
    Ok(out)
}
