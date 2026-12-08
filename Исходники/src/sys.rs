// Системные функции Windows: место на диске, корзина, принудительное удаление, процессы, время.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LUID};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FileDispositionInfoEx, GetDiskFreeSpaceExW, SetFileAttributesW,
    SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_NORMAL, FILE_DISPOSITION_INFO_EX,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    SHEmptyRecycleBinW, SHQueryRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI,
    SHERB_NOSOUND, SHQUERYRBINFO,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// (всего, свободно) байт на диске.
pub fn disk_space(root: &str) -> (u64, u64) {
    let w = wide(root);
    let mut free_avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    unsafe {
        if GetDiskFreeSpaceExW(w.as_ptr(), &mut free_avail, &mut total, &mut free) == 0 {
            return (0, 0);
        }
    }
    (total, free)
}

pub fn recycle_bin_size() -> u64 {
    let w = wide("C:\\");
    let mut info: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
    unsafe {
        if SHQueryRecycleBinW(w.as_ptr(), &mut info) == 0 {
            return info.i64Size.max(0) as u64;
        }
    }
    0
}

pub fn empty_recycle_bin() -> bool {
    let w = wide("C:\\");
    unsafe {
        SHEmptyRecycleBinW(
            std::ptr::null_mut(),
            w.as_ptr(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        ) == 0
    }
}

/// Обновить значок корзины (на уже пустой корзине вызов мгновенный).
pub fn refresh_recycle_bin_icon() {
    empty_recycle_bin();
}

/// Включает привилегии резервного копирования/восстановления — позволяет удалять файлы
/// с жёсткими правами (например, в Windows.old). Работает только под администратором.
pub fn enable_privileges() {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            return;
        }
        for name in ["SeBackupPrivilege", "SeRestorePrivilege", "SeTakeOwnershipPrivilege"] {
            let w = wide(name);
            let mut luid = LUID { LowPart: 0, HighPart: 0 };
            if LookupPrivilegeValueW(std::ptr::null(), w.as_ptr(), &mut luid) == 0 {
                continue;
            }
            let tp = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
            };
            AdjustTokenPrivileges(token, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
        }
        CloseHandle(token);
    }
}

/// Удаление «по-жёсткому»: POSIX-семантика, игнорирование атрибута «только чтение»,
/// открытие с правами резервного копирования. Занятые файлы (без общего доступа на удаление)
/// по-прежнему не удаляются — это нормально, их пропускаем.
pub fn force_delete(path: &Path) -> bool {
    let w = wide(path.as_os_str());
    unsafe {
        SetFileAttributesW(w.as_ptr(), FILE_ATTRIBUTE_NORMAL);
        let h = CreateFileW(
            w.as_ptr(),
            DELETE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return false;
        }
        // DELETE | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE
        let info = FILE_DISPOSITION_INFO_EX { Flags: 0x1 | 0x2 | 0x10 };
        let ok = SetFileInformationByHandle(
            h,
            FileDispositionInfoEx,
            &info as *const _ as *const _,
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        ) != 0;
        CloseHandle(h);
        ok
    }
}

/// Запуск консольной программы без окна. Возвращает код выхода.
pub fn run_hidden(exe: &str, args: &[&str]) -> Option<i32> {
    Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .ok()
        .and_then(|s| s.code())
}

pub fn system32(exe: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    format!("{root}\\System32\\{exe}")
}

pub const TASK_NAME: &str = "C+ Cleaner - автоочистка";

/// Создаёт задачу планировщика. sc: ONLOGON | HOURLY | DAILY | WEEKLY.
pub fn create_task(sc: &str, time: &str, day: &str) -> bool {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let mut cmd = Command::new(system32("schtasks.exe"));
    cmd.raw_arg("/Create /F /RL HIGHEST")
        .raw_arg(format!("/TN \"{}\"", TASK_NAME))
        .raw_arg(format!("/TR \"\\\"{}\\\" --auto\"", exe.display()))
        .raw_arg(format!("/SC {sc}"));
    match sc {
        "DAILY" => {
            cmd.raw_arg(format!("/ST {time}"));
        }
        "WEEKLY" => {
            cmd.raw_arg(format!("/ST {time} /D {day}"));
        }
        "ONLOGON" => {
            cmd.raw_arg("/DELAY 0002:00");
        }
        _ => {}
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn delete_task() -> bool {
    let mut cmd = Command::new(system32("schtasks.exe"));
    cmd.raw_arg(format!("/Delete /F /TN \"{}\"", TASK_NAME));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn task_exists() -> bool {
    let mut cmd = Command::new(system32("schtasks.exe"));
    cmd.raw_arg(format!("/Query /TN \"{}\"", TASK_NAME));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn now_string() -> String {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:02}.{:02}.{} {:02}:{:02}",
        t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute
    )
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| "C:\\".into());
    let p = PathBuf::from(base).join("C+ Cleaner");
    let _ = std::fs::create_dir_all(&p);
    p
}

// ---------- процессор и диск ----------

pub struct SystemInfo {
    pub cpu: String,
    pub logical: usize,
    /// Some(true) — SSD/NVMe, Some(false) — HDD, None — не удалось определить.
    pub ssd: Option<bool>,
}

impl SystemInfo {
    /// Сколько потоков ввода-вывода использовать для удаления.
    /// Удаление упирается в диск, а не в вычисления: на SSD/NVMe помогает много
    /// параллельных запросов, на HDD — немного (очередь NCQ из 4 запросов даёт диску
    /// переупорядочить чтения), иначе головка мечется и скорость падает в десятки раз.
    pub fn io_threads(&self) -> usize {
        match self.ssd {
            Some(false) => 4,
            _ => self.logical.clamp(8, 24),
        }
    }

    pub fn vendor(&self) -> &'static str {
        let c = self.cpu.to_lowercase();
        if c.contains("amd") || c.contains("ryzen") {
            "AMD"
        } else if c.contains("intel") {
            "Intel"
        } else {
            ""
        }
    }

    pub fn disk_kind(&self) -> &'static str {
        match self.ssd {
            Some(true) => "SSD",
            Some(false) => "HDD",
            None => "диск",
        }
    }
}

pub fn system_info() -> &'static SystemInfo {
    static INFO: std::sync::OnceLock<SystemInfo> = std::sync::OnceLock::new();
    INFO.get_or_init(|| SystemInfo {
        cpu: cpu_name(),
        logical: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4),
        ssd: drive_is_ssd('C'),
    })
}

fn cpu_name() -> String {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let key = wide("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
    let val = wide("ProcessorNameString");
    let mut buf = [0u16; 256];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut _,
            &mut len,
        )
    };
    if r != 0 {
        return String::new();
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n]).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Определение SSD через «штраф за позиционирование» (seek penalty) тома.
fn drive_is_ssd(letter: char) -> Option<bool> {
    use windows_sys::Win32::System::IO::DeviceIoControl;
    #[repr(C)]
    struct Query {
        property_id: u32,
        query_type: u32,
        extra: [u8; 4],
    }
    #[repr(C)]
    struct SeekPenalty {
        version: u32,
        size: u32,
        incurs_seek_penalty: u8,
        pad: [u8; 3],
    }
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    let path = wide(format!("\\\\.\\{letter}:"));
    unsafe {
        let h = CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return None;
        }
        let q = Query { property_id: 7, query_type: 0, extra: [0; 4] }; // StorageDeviceSeekPenaltyProperty
        let mut out = SeekPenalty { version: 0, size: 0, incurs_seek_penalty: 0, pad: [0; 3] };
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &q as *const _ as *const _,
            std::mem::size_of::<Query>() as u32,
            &mut out as *mut _ as *mut _,
            std::mem::size_of::<SeekPenalty>() as u32,
            &mut ret,
            std::ptr::null_mut(),
        ) != 0;
        CloseHandle(h);
        if ok && ret >= 9 {
            Some(out.incurs_seek_penalty == 0)
        } else {
            None
        }
    }
}

pub fn fmt_size(b: u64) -> String {
    let b = b as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} ГБ", b / 1024.0 / 1024.0 / 1024.0)
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} МБ", b / 1024.0 / 1024.0)
    } else if b >= 1024.0 {
        format!("{:.0} КБ", b / 1024.0)
    } else {
        format!("{} Б", b as u64)
    }
}
