// Быстрый перебор и удаление файлов через Native API (ntdll).
//
// Почему быстрее, чем DeleteFileW / std::fs:
// * каталог открывается один раз, а файлы внутри открываются ОТНОСИТЕЛЬНО его дескриптора —
//   система не разбирает полный путь заново для каждого файла;
// * перечисление идёт большими блоками (NtQueryDirectoryFile, 256 КБ) и сразу даёт
//   размер, атрибуты и номер записи MFT, без отдельного запроса метаданных;
// * файлы удаляются в порядке записей MFT — особенно важно для HDD;
// * удаление — одним вызовом установки «disposition» с POSIX-семантикой
//   и игнорированием атрибута «только чтение».

use std::ffi::c_void;
use std::path::Path;

type HANDLE = *mut c_void;

#[repr(C)]
struct UnicodeString {
    len: u16,
    max: u16,
    buf: *const u16,
}

#[repr(C)]
struct ObjAttr {
    len: u32,
    root: HANDLE,
    name: *const UnicodeString,
    attrs: u32,
    sd: *const c_void,
    sqos: *const c_void,
}

#[repr(C)]
struct Iosb {
    status: isize,
    info: usize,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtOpenFile(h: *mut HANDLE, access: u32, oa: *const ObjAttr, io: *mut Iosb, share: u32, options: u32) -> i32;
    fn NtQueryDirectoryFile(
        h: HANDLE,
        event: HANDLE,
        apc: *const c_void,
        apc_ctx: *const c_void,
        io: *mut Iosb,
        buf: *mut c_void,
        len: u32,
        class: u32,
        single: u8,
        mask: *const UnicodeString,
        restart: u8,
    ) -> i32;
    fn NtSetInformationFile(h: HANDLE, io: *mut Iosb, info: *const c_void, len: u32, class: u32) -> i32;
    fn NtClose(h: HANDLE) -> i32;
}

const DELETE: u32 = 0x0001_0000;
const SYNCHRONIZE: u32 = 0x0010_0000;
const FILE_LIST_DIRECTORY: u32 = 0x0001;
const FILE_SHARE_ALL: u32 = 0x7;
const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
const FILE_OPEN_FOR_BACKUP_INTENT: u32 = 0x0000_4000;
const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const OBJ_CASE_INSENSITIVE: u32 = 0x40;
const FILE_ID_BOTH_DIRECTORY_INFORMATION: u32 = 37;
const FILE_DISPOSITION_INFORMATION: u32 = 13;
const FILE_DISPOSITION_INFORMATION_EX: u32 = 64;

pub const ATTR_DIRECTORY: u32 = 0x10;
pub const ATTR_REPARSE: u32 = 0x400;

pub struct Handle(HANDLE);
// Дескрипторы ядра можно использовать из любого потока.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            NtClose(self.0);
        }
    }
}

pub struct Entry {
    pub name: Vec<u16>,
    pub attrs: u32,
    pub size: u64,
    /// Номер записи в MFT — удаление в этом порядке читает MFT почти последовательно.
    pub id: u64,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.attrs & ATTR_DIRECTORY != 0
    }
    pub fn is_link(&self) -> bool {
        self.attrs & ATTR_REPARSE != 0
    }
}

fn open(root: Option<&Handle>, name: &[u16], access: u32, options: u32) -> Option<Handle> {
    let us = UnicodeString {
        len: (name.len() * 2) as u16,
        max: (name.len() * 2) as u16,
        buf: name.as_ptr(),
    };
    let oa = ObjAttr {
        len: std::mem::size_of::<ObjAttr>() as u32,
        root: root.map_or(std::ptr::null_mut(), |h| h.0),
        name: &us,
        attrs: OBJ_CASE_INSENSITIVE,
        sd: std::ptr::null(),
        sqos: std::ptr::null(),
    };
    let mut h: HANDLE = std::ptr::null_mut();
    let mut io = Iosb { status: 0, info: 0 };
    let st = unsafe {
        NtOpenFile(
            &mut h,
            access | SYNCHRONIZE,
            &oa,
            &mut io,
            FILE_SHARE_ALL,
            options | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_FOR_BACKUP_INTENT | FILE_OPEN_REPARSE_POINT,
        )
    };
    if st >= 0 {
        Some(Handle(h))
    } else {
        None
    }
}

/// Открыть каталог по обычному пути Win32 (C:\...).
pub fn open_dir_path(path: &Path, with_delete: bool) -> Option<Handle> {
    let s = path.to_string_lossy();
    let s = s.trim_end_matches('\\');
    if s.len() < 3 || s.as_bytes()[1] != b':' {
        return None;
    }
    let nt: Vec<u16> = format!("\\??\\{s}").encode_utf16().collect();
    let acc = FILE_LIST_DIRECTORY | if with_delete { DELETE } else { 0 };
    open(None, &nt, acc, FILE_DIRECTORY_FILE)
}

/// Открыть подкаталог относительно родителя.
pub fn open_subdir(parent: &Handle, name: &[u16], with_delete: bool) -> Option<Handle> {
    if with_delete {
        if let Some(h) = open(Some(parent), name, FILE_LIST_DIRECTORY | DELETE, FILE_DIRECTORY_FILE) {
            return Some(h);
        }
    }
    open(Some(parent), name, FILE_LIST_DIRECTORY, FILE_DIRECTORY_FILE)
}

/// Все элементы каталога (без «.» и «..»).
pub fn list(dir: &Handle) -> Vec<Entry> {
    const BUF: usize = 256 * 1024;
    let mut buf = vec![0u64; BUF / 8];
    let mut out = Vec::new();
    let mut restart = 1u8;
    loop {
        let mut io = Iosb { status: 0, info: 0 };
        let st = unsafe {
            NtQueryDirectoryFile(
                dir.0,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                &mut io,
                buf.as_mut_ptr() as *mut c_void,
                BUF as u32,
                FILE_ID_BOTH_DIRECTORY_INFORMATION,
                0,
                std::ptr::null(),
                restart,
            )
        };
        restart = 0;
        if st < 0 || io.info == 0 {
            break; // STATUS_NO_MORE_FILES или ошибка
        }
        let base = buf.as_ptr() as *const u8;
        let mut off = 0usize;
        loop {
            unsafe {
                let p = base.add(off);
                let next = std::ptr::read_unaligned(p as *const u32) as usize;
                let size = std::ptr::read_unaligned(p.add(40) as *const i64).max(0) as u64;
                let attrs = std::ptr::read_unaligned(p.add(56) as *const u32);
                let nlen = std::ptr::read_unaligned(p.add(60) as *const u32) as usize / 2;
                let id = std::ptr::read_unaligned(p.add(96) as *const u64) & 0x0000_FFFF_FFFF_FFFF;
                let mut name = vec![0u16; nlen];
                std::ptr::copy_nonoverlapping(p.add(104), name.as_mut_ptr() as *mut u8, nlen * 2);
                let dot = name.as_slice() == [b'.' as u16] || name.as_slice() == [b'.' as u16, b'.' as u16];
                if !dot {
                    out.push(Entry { name, attrs, size, id });
                }
                if next == 0 || off + next >= BUF {
                    break;
                }
                off += next;
            }
        }
    }
    out
}

fn set_delete(h: &Handle) -> bool {
    let mut io = Iosb { status: 0, info: 0 };
    // DELETE | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE
    let flags: u32 = 0x1 | 0x2 | 0x10;
    let st = unsafe { NtSetInformationFile(h.0, &mut io, &flags as *const u32 as *const c_void, 4, FILE_DISPOSITION_INFORMATION_EX) };
    if st >= 0 {
        return true;
    }
    // Старые версии Windows 10 без DispositionEx
    let del: u8 = 1;
    let st = unsafe { NtSetInformationFile(h.0, &mut io, &del as *const u8 as *const c_void, 1, FILE_DISPOSITION_INFORMATION) };
    st >= 0
}

/// Удалить файл или ссылку (без захода внутрь) относительно каталога.
pub fn delete_entry(dir: &Handle, name: &[u16]) -> bool {
    match open(Some(dir), name, DELETE, 0) {
        Some(h) => set_delete(&h),
        None => false, // занят другой программой или нет доступа
    }
}

/// Удалить уже открытый (и опустошённый) каталог.
pub fn delete_handle(h: &Handle) -> bool {
    set_delete(h)
}
