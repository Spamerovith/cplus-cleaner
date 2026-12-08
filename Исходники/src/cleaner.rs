// Ядро очистки: категории, анализ и удаление (параллельно, через rayon).

use std::fs;
use std::os::windows::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::Mutex;

use rayon::prelude::*;

use crate::{ntfs, sys};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    System,
    Browsers,
    Apps,
    Dev,
    Deep,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::System => "Система",
            Group::Browsers => "Браузеры",
            Group::Apps => "Приложения",
            Group::Dev => "Разработка",
            Group::Deep => "Глубокая очистка",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Special {
    None,
    RecycleBin,
    Hibernation,
    Dism,
}

pub struct Category {
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub group: Group,
    pub default_on: bool,
    pub recommended: bool,
    pub special: Special,
}

pub const CATEGORIES: &[Category] = &[
    Category { id: "user_temp", name: "Временные файлы пользователей", desc: "Папки Temp всех профилей (%TEMP%)", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "win_temp", name: "Временные файлы Windows", desc: "C:\\Windows\\Temp и Temp системных служб", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "win_update", name: "Кэш обновлений Windows", desc: "Загруженные обновления и кэш оптимизации доставки", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "dumps", name: "Дампы памяти и отчёты об ошибках", desc: "Minidump, MEMORY.DMP, LiveKernelReports, WER, CrashDumps", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "logs", name: "Журналы и логи Windows", desc: "Файлы журналов в C:\\Windows\\Logs и setupapi-логи", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "thumbs", name: "Кэш эскизов и значков", desc: "thumbcache и iconcache проводника", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "shader", name: "Кэш шейдеров", desc: "DirectX, NVIDIA, AMD, Intel: пересоздаётся автоматически", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "store_apps", name: "Временные файлы приложений Store", desc: "TempState и INetCache UWP-приложений", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "installers", name: "Остатки установщиков драйверов", desc: "Загрузки NVIDIA, папка C:\\AMD", group: Group::System, default_on: true, recommended: true, special: Special::None },
    Category { id: "recycle", name: "Корзина", desc: "Очистка корзины диска C:", group: Group::System, default_on: true, recommended: true, special: Special::RecycleBin },
    Category { id: "browsers", name: "Кэш браузеров", desc: "Chrome, Edge, Яндекс, Opera, Brave, Vivaldi, Firefox. Пароли, история и cookie не трогаются", group: Group::Browsers, default_on: true, recommended: true, special: Special::None },
    Category { id: "inet", name: "Кэш WinINet", desc: "Кэш Internet Explorer и встроенных веб-компонентов", group: Group::Browsers, default_on: true, recommended: true, special: Special::None },
    Category { id: "apps_cache", name: "Кэш приложений", desc: "Discord, Telegram, Spotify, Steam, Teams, VS Code, Epic и другие Electron-приложения", group: Group::Apps, default_on: true, recommended: true, special: Special::None },
    Category { id: "dev_cache", name: "Кэши разработчика", desc: "npm, pip, uv, NuGet, Yarn, Gradle, Go: скачаются заново при необходимости", group: Group::Dev, default_on: false, recommended: false, special: Special::None },
    Category { id: "prefetch", name: "Prefetch", desc: "Windows пересоздаст; первые запуски программ будут чуть медленнее", group: Group::Deep, default_on: false, recommended: false, special: Special::None },
    Category { id: "win_old", name: "Предыдущие установки Windows", desc: "Windows.old, $WINDOWS.~BT, $WINDOWS.~WS. Откат на прошлую версию станет невозможен", group: Group::Deep, default_on: false, recommended: false, special: Special::None },
    Category { id: "hiber", name: "Файл гибернации", desc: "Отключает гибернацию и быстрый запуск, удаляет hiberfil.sys", group: Group::Deep, default_on: false, recommended: false, special: Special::Hibernation },
    Category { id: "dism", name: "Хранилище компонентов WinSxS", desc: "DISM StartComponentCleanup. Может идти 10–30 минут", group: Group::Deep, default_on: false, recommended: false, special: Special::Dism },
];

pub fn is_deep(i: usize) -> bool {
    CATEGORIES[i].group == Group::Deep
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CatState {
    Idle = 0,
    Scanning = 1,
    Scanned = 2,
    Cleaning = 3,
    Done = 4,
}

#[derive(Default)]
pub struct Stats {
    pub found_bytes: AtomicU64,
    pub found_files: AtomicU64,
    pub freed_bytes: AtomicU64,
    pub deleted_files: AtomicU64,
    pub skipped_files: AtomicU64,
    pub elapsed_ms: AtomicU64,
    pub state: AtomicU8,
}

impl Stats {
    pub fn state(&self) -> CatState {
        match self.state.load(Relaxed) {
            1 => CatState::Scanning,
            2 => CatState::Scanned,
            3 => CatState::Cleaning,
            4 => CatState::Done,
            _ => CatState::Idle,
        }
    }
    fn set(&self, s: CatState) {
        self.state.store(s as u8, Relaxed);
    }
}

pub struct Engine {
    pub stats: Vec<Stats>,
    pub busy: AtomicBool,
    pub cancel: AtomicBool,
    pub phase: Mutex<String>,
    pool: rayon::ThreadPool,
    pub threads: usize,
    /// Время начала очистки (для расчёта скорости).
    pub clean_started: Mutex<Option<std::time::Instant>>,
}

pub struct Summary {
    pub freed: u64,
    pub deleted: u64,
    pub skipped: u64,
}

enum Target {
    /// Всё содержимое папки (сама папка остаётся).
    Contents(PathBuf),
    /// Только файлы внутри (рекурсивно), структура папок сохраняется.
    FilesOnly(PathBuf),
    /// Файлы в папке (без рекурсии) по префиксу/суффиксу имени.
    Match(PathBuf, &'static str, &'static str),
    /// Папка целиком, включая её саму.
    Tree(PathBuf),
}

impl Engine {
    pub fn new() -> Self {
        Self::with_threads(sys::system_info().io_threads())
    }

    pub fn with_threads(threads: usize) -> Self {
        Engine {
            stats: CATEGORIES.iter().map(|_| Stats::default()).collect(),
            busy: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            phase: Mutex::new(String::new()),
            pool: rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap(),
            threads,
            clean_started: Mutex::new(None),
        }
    }

    fn set_phase(&self, s: impl Into<String>) {
        *self.phase.lock().unwrap() = s.into();
    }

    pub fn total_found(&self) -> u64 {
        self.stats.iter().map(|s| s.found_bytes.load(Relaxed)).sum()
    }

    pub fn summary(&self, sel: &[bool]) -> Summary {
        let mut s = Summary { freed: 0, deleted: 0, skipped: 0 };
        for (i, st) in self.stats.iter().enumerate() {
            if sel[i] {
                s.freed += st.freed_bytes.load(Relaxed);
                s.deleted += st.deleted_files.load(Relaxed);
                s.skipped += st.skipped_files.load(Relaxed);
            }
        }
        s
    }

    /// Анализ: сколько можно освободить.
    pub fn scan(&self, sel: &[bool]) {
        self.cancel.store(false, Relaxed);
        self.set_phase("Анализ…");
        for (i, st) in self.stats.iter().enumerate() {
            st.found_bytes.store(0, Relaxed);
            st.found_files.store(0, Relaxed);
            st.set(if sel[i] { CatState::Scanning } else { CatState::Idle });
        }
        self.pool.install(|| (0..CATEGORIES.len()).into_par_iter().filter(|&i| sel[i]).for_each(|i| {
            let st = &self.stats[i];
            let cat = &CATEGORIES[i];
            match cat.special {
                Special::RecycleBin => {
                    targets(cat.id).par_iter().for_each(|t| self.scan_target(t, st));
                    if st.found_bytes.load(Relaxed) == 0 {
                        st.found_bytes.store(sys::recycle_bin_size(), Relaxed);
                    }
                }
                Special::Hibernation => {
                    st.found_bytes.store(root_file_size("hiberfil.sys"), Relaxed);
                }
                Special::Dism => {}
                Special::None => {
                    targets(cat.id).par_iter().for_each(|t| self.scan_target(t, st));
                }
            }
            st.set(CatState::Scanned);
        }));
        self.set_phase(if self.cancel.load(Relaxed) { "Остановлено" } else { "Анализ завершён" });
    }

    /// Очистка выбранных категорий.
    pub fn clean(&self, sel: &[bool]) -> Summary {
        self.cancel.store(false, Relaxed);
        sys::enable_privileges();
        self.set_phase("Очистка…");
        *self.clean_started.lock().unwrap() = Some(std::time::Instant::now());
        for (i, st) in self.stats.iter().enumerate() {
            st.freed_bytes.store(0, Relaxed);
            st.deleted_files.store(0, Relaxed);
            st.skipped_files.store(0, Relaxed);
            st.elapsed_ms.store(0, Relaxed);
            if sel[i] {
                st.set(CatState::Cleaning);
            }
        }
        // Обычные категории — параллельно.
        self.pool.install(|| (0..CATEGORIES.len())
            .into_par_iter()
            .filter(|&i| sel[i] && CATEGORIES[i].special != Special::Dism && CATEGORIES[i].special != Special::Hibernation)
            .for_each(|i| {
                let st = &self.stats[i];
                let cat = &CATEGORIES[i];
                let t0 = std::time::Instant::now();
                if cat.special == Special::RecycleBin {
                    // Напрямую через NT-движок: в десятки раз быстрее, чем SHEmptyRecycleBin.
                    targets(cat.id).par_iter().for_each(|t| self.clean_target(t, st));
                    // Остатки (например, нет прав на чужие корзины) — штатным способом.
                    let rest = sys::recycle_bin_size();
                    if rest > 0 {
                        sys::empty_recycle_bin();
                        st.freed_bytes.fetch_add(rest.saturating_sub(sys::recycle_bin_size()), Relaxed);
                    }
                    sys::refresh_recycle_bin_icon();
                } else {
                    targets(cat.id).par_iter().for_each(|t| self.clean_target(t, st));
                }
                st.elapsed_ms.store(t0.elapsed().as_millis() as u64, Relaxed);
                st.found_bytes.store(0, Relaxed);
                st.set(CatState::Done);
            }));
        // Долгие системные операции — по очереди.
        for (i, cat) in CATEGORIES.iter().enumerate() {
            if !sel[i] || self.cancel.load(Relaxed) {
                continue;
            }
            let st = &self.stats[i];
            let t0 = std::time::Instant::now();
            match cat.special {
                Special::Hibernation => {
                    self.set_phase("Отключение гибернации…");
                    let before = root_file_size("hiberfil.sys");
                    sys::run_hidden(&sys::system32("powercfg.exe"), &["/hibernate", "off"]);
                    let after = root_file_size("hiberfil.sys");
                    st.freed_bytes.store(before.saturating_sub(after), Relaxed);
                    st.found_bytes.store(0, Relaxed);
                    st.set(CatState::Done);
                }
                Special::Dism => {
                    self.set_phase("Очистка WinSxS (DISM), это может занять много времени…");
                    let (_, before) = sys::disk_space("C:\\");
                    sys::run_hidden(
                        &sys::system32("Dism.exe"),
                        &["/Online", "/Cleanup-Image", "/StartComponentCleanup", "/Quiet"],
                    );
                    let (_, after) = sys::disk_space("C:\\");
                    st.freed_bytes.store(after.saturating_sub(before), Relaxed);
                    st.set(CatState::Done);
                }
                _ => continue,
            }
            st.elapsed_ms.store(t0.elapsed().as_millis() as u64, Relaxed);
        }
        for (i, st) in self.stats.iter().enumerate() {
            if sel[i] {
                st.set(CatState::Done);
            }
        }
        self.set_phase(if self.cancel.load(Relaxed) { "Остановлено" } else { "Очистка завершена" });
        self.write_diagnostics(sel);
        self.summary(sel)
    }

    /// Отчёт о последней очистке: сколько и как быстро удалилось по каждой категории.
    /// Помогает понять, что именно тормозит на конкретном ПК.
    fn write_diagnostics(&self, sel: &[bool]) {
        let si = sys::system_info();
        let total_ms = self
            .clean_started
            .lock()
            .unwrap()
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        let mut out = format!(
            "C+ Cleaner {} · {}\nCPU: {} ({} лог. ядер)\nДиск C: {} · потоков удаления: {}\nВсего: {:.1} с\n\n",
            crate::updater::VERSION,
            sys::now_string(),
            si.cpu,
            si.logical,
            si.disk_kind(),
            self.threads,
            total_ms as f64 / 1000.0
        );
        for (i, c) in CATEGORIES.iter().enumerate() {
            if !sel[i] {
                continue;
            }
            let st = &self.stats[i];
            let ms = st.elapsed_ms.load(Relaxed);
            let del = st.deleted_files.load(Relaxed);
            let rate = if ms > 0 { del * 1000 / ms } else { del };
            out += &format!(
                "{:<32} {:>10}  удалено {:>7}  пропущено {:>6}  {:>7.2} с  {:>7} файлов/с\n",
                c.name,
                sys::fmt_size(st.freed_bytes.load(Relaxed)),
                del,
                st.skipped_files.load(Relaxed),
                ms as f64 / 1000.0,
                rate
            );
        }
        let _ = fs::write(sys::data_dir().join("last_clean.txt"), out);
    }

    // ---------- анализ ----------

    fn scan_target(&self, t: &Target, st: &Stats) {
        match t {
            Target::Contents(p) | Target::FilesOnly(p) | Target::Tree(p) => self.scan_dir(p, st),
            Target::Match(dir, pre, suf) => {
                for_matching(dir, pre, suf, |_, len| {
                    st.found_bytes.fetch_add(len, Relaxed);
                    st.found_files.fetch_add(1, Relaxed);
                });
            }
        }
    }

    fn scan_dir(&self, dir: &Path, st: &Stats) {
        if let Some(h) = ntfs::open_dir_path(dir, false) {
            self.scan_handle(&h, st);
        }
    }

    fn scan_handle(&self, dir: &ntfs::Handle, st: &Stats) {
        if self.cancel.load(Relaxed) {
            return;
        }
        let entries = ntfs::list(dir);
        let (mut bytes, mut files) = (0u64, 0u64);
        let mut subdirs = Vec::new();
        for e in &entries {
            if e.is_link() {
                continue; // ссылки не учитываем и внутрь не заходим
            }
            if e.is_dir() {
                subdirs.push(e);
            } else {
                bytes += e.size;
                files += 1;
            }
        }
        st.found_bytes.fetch_add(bytes, Relaxed);
        st.found_files.fetch_add(files, Relaxed);
        subdirs.par_iter().for_each(|e| {
            if let Some(h) = ntfs::open_subdir(dir, &e.name, false) {
                self.scan_handle(&h, st);
            }
        });
    }

    // ---------- очистка ----------

    fn clean_target(&self, t: &Target, st: &Stats) {
        match t {
            Target::Contents(p) | Target::FilesOnly(p) => {
                if safe_root(p) {
                    if let Some(h) = ntfs::open_dir_path(p, false) {
                        self.purge(&h, st, matches!(t, Target::Contents(_)));
                    }
                }
            }
            Target::Tree(p) => {
                if safe_root(p) {
                    if let Some(h) = ntfs::open_dir_path(p, true) {
                        self.purge(&h, st, true);
                        ntfs::delete_handle(&h);
                    }
                }
            }
            Target::Match(dir, pre, suf) => {
                for_matching(dir, pre, suf, |path, len| delete_file(path, len, st));
            }
        }
    }

    /// Очистить содержимое открытого каталога. Файлы удаляются пачками параллельно,
    /// подкаталоги обходятся параллельно, всё — относительно дескриптора родителя.
    fn purge(&self, dir: &ntfs::Handle, st: &Stats, remove_subdirs: bool) {
        if self.cancel.load(Relaxed) {
            return;
        }
        let entries = ntfs::list(dir);
        let mut files = Vec::with_capacity(entries.len());
        let mut subdirs = Vec::new();
        for e in &entries {
            if e.is_link() {
                // Ссылку/точку соединения удаляем как объект, внутрь не заходим.
                if remove_subdirs {
                    ntfs::delete_entry(dir, &e.name);
                }
            } else if e.is_dir() {
                subdirs.push(e);
            } else {
                files.push(e);
            }
        }
        files.sort_unstable_by_key(|e| e.id);
        subdirs.sort_unstable_by_key(|e| e.id);
        let work = |chunk: &[&ntfs::Entry]| {
            if self.cancel.load(Relaxed) {
                return;
            }
            let (mut freed, mut ok, mut bad) = (0u64, 0u64, 0u64);
            for e in chunk {
                if ntfs::delete_entry(dir, &e.name) {
                    freed += e.size;
                    ok += 1;
                } else {
                    bad += 1; // файл занят — пропускаем
                }
            }
            st.freed_bytes.fetch_add(freed, Relaxed);
            st.deleted_files.fetch_add(ok, Relaxed);
            st.skipped_files.fetch_add(bad, Relaxed);
        };
        files.par_chunks(64).for_each(work);
        subdirs.par_iter().for_each(|e| {
            if let Some(h) = ntfs::open_subdir(dir, &e.name, remove_subdirs) {
                self.purge(&h, st, remove_subdirs);
                if remove_subdirs {
                    ntfs::delete_handle(&h);
                }
            }
        });
    }
}

fn delete_file(path: &Path, len: u64, st: &Stats) {
    let ok = fs::remove_file(path).is_ok() || sys::force_delete(path);
    if ok {
        st.freed_bytes.fetch_add(len, Relaxed);
        st.deleted_files.fetch_add(1, Relaxed);
    } else {
        // Файл занят другой программой — пропускаем.
        st.skipped_files.fetch_add(1, Relaxed);
    }
}

/// Защита от удаления корней дисков и важных системных папок.
fn safe_root(p: &Path) -> bool {
    if p.components().count() <= 2 {
        return false;
    }
    let s = p.to_string_lossy().to_lowercase();
    let s = s.trim_end_matches('\\');
    let forbidden = [
        "c:\\windows", "c:\\windows\\system32", "c:\\users", "c:\\program files",
        "c:\\program files (x86)", "c:\\programdata",
    ];
    !forbidden.contains(&s)
}

fn for_matching(dir: &Path, pre: &str, suf: &str, mut f: impl FnMut(&Path, u64)) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if !name.starts_with(pre) || !name.ends_with(suf) {
            continue;
        }
        if let Ok(ft) = e.file_type() {
            if ft.is_file() {
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                f(&e.path(), len);
            }
        }
    }
}

/// Размер системного файла в корне C: (через перечисление каталога — файл может быть занят).
fn root_file_size(name: &str) -> u64 {
    let Ok(rd) = fs::read_dir("C:\\") else { return 0 };
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            return e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    0
}

// ---------- где искать ----------

fn win() -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()))
}

fn program_data() -> PathBuf {
    PathBuf::from(std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into()))
}

/// Профили пользователей на C:.
fn profiles() -> Vec<PathBuf> {
    let mut v = Vec::new();
    let skip = ["public", "default", "default user", "all users", "defaultapppool"];
    if let Ok(rd) = fs::read_dir("C:\\Users") {
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if !ft.is_dir() || ft.is_symlink_dir() {
                continue;
            }
            let n = e.file_name().to_string_lossy().to_lowercase();
            if skip.contains(&n.as_str()) {
                continue;
            }
            v.push(e.path());
        }
    }
    if let Ok(up) = std::env::var("USERPROFILE") {
        let up = PathBuf::from(up);
        if !v.iter().any(|p| p == &up) && up.to_string_lossy().to_lowercase().starts_with("c:") {
            v.push(up);
        }
    }
    v
}

fn subdirs(p: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            if let Ok(ft) = e.file_type() {
                if ft.is_dir() && !ft.is_symlink_dir() {
                    v.push(e.path());
                }
            }
        }
    }
    v
}

const CHROMIUM_PROFILE_CACHES: &[&str] = &[
    "Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache",
    "Media Cache", "Service Worker\\CacheStorage", "Service Worker\\ScriptCache",
    "Application Cache",
];
const CHROMIUM_ROOT_CACHES: &[&str] = &[
    "ShaderCache", "GrShaderCache", "GraphiteDawnCache", "component_crx_cache",
    "Crashpad\\reports", "BrowserMetrics",
];
const ELECTRON_CACHES: &[&str] = &["Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "Crashpad\\reports"];

fn chromium(user_data: &Path, t: &mut Vec<Target>) {
    if !user_data.is_dir() {
        return;
    }
    for c in CHROMIUM_ROOT_CACHES {
        t.push(Target::Contents(user_data.join(c)));
    }
    for prof in subdirs(user_data) {
        for c in CHROMIUM_PROFILE_CACHES {
            t.push(Target::Contents(prof.join(c)));
        }
    }
}

fn targets(id: &str) -> Vec<Target> {
    let mut t = Vec::new();
    let w = win();
    let pd = program_data();
    let profs = profiles();
    let local = |p: &PathBuf| p.join("AppData\\Local");
    let roaming = |p: &PathBuf| p.join("AppData\\Roaming");
    match id {
        "user_temp" => {
            for p in &profs {
                t.push(Target::Contents(local(p).join("Temp")));
            }
        }
        "win_temp" => {
            t.push(Target::Contents(w.join("Temp")));
            t.push(Target::Contents(w.join("System32\\config\\systemprofile\\AppData\\Local\\Temp")));
            t.push(Target::Contents(w.join("ServiceProfiles\\LocalService\\AppData\\Local\\Temp")));
            t.push(Target::Contents(w.join("ServiceProfiles\\NetworkService\\AppData\\Local\\Temp")));
        }
        "win_update" => {
            t.push(Target::Contents(w.join("SoftwareDistribution\\Download")));
            t.push(Target::Contents(w.join("SoftwareDistribution\\DeliveryOptimization")));
            t.push(Target::Contents(w.join("ServiceProfiles\\NetworkService\\AppData\\Local\\Microsoft\\Windows\\DeliveryOptimization\\Cache")));
            t.push(Target::Contents(w.join("ServiceProfiles\\NetworkService\\AppData\\Local\\Microsoft\\Windows\\DeliveryOptimization\\Logs")));
        }
        "dumps" => {
            t.push(Target::Contents(w.join("Minidump")));
            t.push(Target::Match(w.clone(), "memory", ".dmp"));
            t.push(Target::Contents(w.join("LiveKernelReports")));
            t.push(Target::Contents(pd.join("Microsoft\\Windows\\WER\\ReportArchive")));
            t.push(Target::Contents(pd.join("Microsoft\\Windows\\WER\\ReportQueue")));
            t.push(Target::Contents(pd.join("Microsoft\\Windows\\WER\\Temp")));
            for p in &profs {
                t.push(Target::Contents(local(p).join("CrashDumps")));
                t.push(Target::Contents(local(p).join("Microsoft\\Windows\\WER\\ReportArchive")));
                t.push(Target::Contents(local(p).join("Microsoft\\Windows\\WER\\ReportQueue")));
            }
        }
        "logs" => {
            t.push(Target::FilesOnly(w.join("Logs")));
            t.push(Target::Match(w.join("INF"), "setupapi", ".log"));
            t.push(Target::Match(w.clone(), "", ".log"));
            t.push(Target::Match(w.join("Panther"), "", ".log"));
            t.push(Target::FilesOnly(w.join("System32\\LogFiles\\WMI\\RtBackup")));
        }
        "thumbs" => {
            for p in &profs {
                let ex = local(p).join("Microsoft\\Windows\\Explorer");
                t.push(Target::Match(ex.clone(), "thumbcache_", ".db"));
                t.push(Target::Match(ex, "iconcache_", ".db"));
            }
        }
        "shader" => {
            for p in &profs {
                let l = local(p);
                for s in ["D3DSCache", "NVIDIA\\DXCache", "NVIDIA\\GLCache", "NVIDIA\\OptixCache", "AMD\\DxCache", "AMD\\DxcCache", "AMD\\GLCache", "AMD\\VkCache", "Intel\\ShaderCache"] {
                    t.push(Target::Contents(l.join(s)));
                }
                t.push(Target::Contents(p.join("AppData\\LocalLow\\NVIDIA\\PerDriverVersion\\DXCache")));
                t.push(Target::Contents(p.join("AppData\\LocalLow\\NVIDIA\\PerDriverVersion\\GLCache")));
            }
            t.push(Target::Contents(pd.join("NVIDIA Corporation\\NV_Cache")));
        }
        "store_apps" => {
            for p in &profs {
                for pkg in subdirs(&local(p).join("Packages")) {
                    t.push(Target::Contents(pkg.join("TempState")));
                    t.push(Target::Contents(pkg.join("AC\\Temp")));
                    t.push(Target::Contents(pkg.join("AC\\INetCache")));
                }
            }
        }
        "installers" => {
            t.push(Target::Contents(pd.join("NVIDIA Corporation\\Downloader")));
            t.push(Target::Contents(PathBuf::from("C:\\AMD")));
            for p in &profs {
                t.push(Target::Contents(local(p).join("NVIDIA Corporation\\NVIDIA app\\Downloader")));
            }
        }
        "browsers" => {
            for p in &profs {
                let l = local(p);
                let r = roaming(p);
                for ud in [
                    "Google\\Chrome\\User Data",
                    "Google\\Chrome Beta\\User Data",
                    "Microsoft\\Edge\\User Data",
                    "Yandex\\YandexBrowser\\User Data",
                    "BraveSoftware\\Brave-Browser\\User Data",
                    "Vivaldi\\User Data",
                    "Chromium\\User Data",
                ] {
                    chromium(&l.join(ud), &mut t);
                }
                // Opera хранит профиль прямо в папке
                for op in ["Opera Software\\Opera Stable", "Opera Software\\Opera GX Stable"] {
                    for base in [l.join(op), r.join(op)] {
                        if base.is_dir() {
                            for c in CHROMIUM_PROFILE_CACHES.iter().chain(CHROMIUM_ROOT_CACHES) {
                                t.push(Target::Contents(base.join(c)));
                            }
                        }
                    }
                }
                for ff in subdirs(&l.join("Mozilla\\Firefox\\Profiles")) {
                    t.push(Target::Contents(ff.join("cache2")));
                    t.push(Target::Contents(ff.join("startupCache")));
                    t.push(Target::Contents(ff.join("thumbnails")));
                    t.push(Target::Contents(ff.join("jumpListCache")));
                }
                for ff in subdirs(&r.join("Mozilla\\Firefox\\Profiles")) {
                    t.push(Target::Contents(ff.join("shader-cache")));
                    t.push(Target::Contents(ff.join("crashes\\events")));
                }
                t.push(Target::Contents(r.join("Mozilla\\Firefox\\Crash Reports\\pending")));
            }
        }
        "inet" => {
            for p in &profs {
                t.push(Target::Contents(local(p).join("Microsoft\\Windows\\INetCache")));
            }
        }
        "apps_cache" => {
            for p in &profs {
                let l = local(p);
                let r = roaming(p);
                // Любые Electron/Chromium-приложения: их типовые папки кэша
                for base in subdirs(&r).into_iter().chain(subdirs(&l)) {
                    for c in ELECTRON_CACHES {
                        t.push(Target::Contents(base.join(c)));
                    }
                    if base.join("Cache\\Cache_Data").is_dir() {
                        t.push(Target::Contents(base.join("Cache")));
                    }
                }
                for s in [
                    "Microsoft\\Teams\\Cache", "Microsoft\\Teams\\Code Cache", "Microsoft\\Teams\\GPUCache",
                    "Microsoft\\Teams\\Service Worker\\CacheStorage", "Microsoft\\Teams\\logs",
                    "Code\\Cache", "Code\\CachedData", "Code\\CachedExtensionVSIXs", "Code\\logs",
                    "Code\\Service Worker\\CacheStorage",
                    "Telegram Desktop\\tdata\\user_data\\cache", "Telegram Desktop\\tdata\\user_data\\media_cache",
                    "discord\\Cache", "Slack\\Cache", "Slack\\Service Worker\\CacheStorage",
                ] {
                    t.push(Target::Contents(r.join(s)));
                }
                for s in [
                    "Spotify\\Storage", "Spotify\\Browser\\Cache", "Steam\\htmlcache",
                    "EpicGamesLauncher\\Saved\\webcache", "EpicGamesLauncher\\Saved\\webcache_4147",
                    "EpicGamesLauncher\\Saved\\webcache_4430", "EpicGamesLauncher\\Saved\\Logs",
                    "Battle.net\\Cache", "Blizzard Entertainment\\Battle.net\\Cache",
                    "Microsoft\\Windows\\WebCache.old",
                    "Microsoft\\Terminal Server Client\\Cache",
                ] {
                    t.push(Target::Contents(l.join(s)));
                }
            }
        }
        "dev_cache" => {
            for p in &profs {
                let l = local(p);
                for s in ["npm-cache", "pip\\Cache", "uv\\cache", "NuGet\\v3-cache", "NuGet\\plugins-cache", "Yarn\\Cache", "go-build", "pnpm-cache", "node-gyp\\Cache", "ms-playwright-go"] {
                    t.push(Target::Contents(l.join(s)));
                }
                t.push(Target::Contents(roaming(p).join("npm-cache")));
                t.push(Target::Contents(p.join(".gradle\\caches")));
                t.push(Target::Contents(p.join(".cache\\pip")));
            }
        }
        "recycle" => {
            for sid in subdirs(Path::new("C:\\$Recycle.Bin")) {
                t.push(Target::Contents(sid));
            }
        }
        "prefetch" => {
            t.push(Target::Contents(w.join("Prefetch")));
        }
        "win_old" => {
            for d in ["C:\\Windows.old", "C:\\$WINDOWS.~BT", "C:\\$WINDOWS.~WS", "C:\\$GetCurrent"] {
                t.push(Target::Tree(PathBuf::from(d)));
            }
        }
        _ => {}
    }
    // Убираем дубликаты путей
    let key = |x: &Target| -> String {
        match x {
            Target::Contents(p) | Target::FilesOnly(p) | Target::Tree(p) => p.to_string_lossy().to_lowercase(),
            Target::Match(p, a, b) => format!("{}|{}|{}", p.to_string_lossy().to_lowercase(), a, b),
        }
    };
    let mut seen = std::collections::HashSet::new();
    t.retain(|x| seen.insert(key(x)));
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn clean_dir_skips_locked_and_keeps_junction_target() {
        let base = PathBuf::from(std::env::var("CPLUS_TEST_DIR").expect("CPLUS_TEST_DIR"));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        let outside = base.join("outside");
        fs::create_dir_all(root.join(r"a\b\c")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), b"keep").unwrap();
        fs::write(root.join("f1.tmp"), vec![0u8; 1000]).unwrap();
        fs::write(root.join(r"a\b\c\deep.tmp"), vec![0u8; 500]).unwrap();
        fs::write(root.join("ro.tmp"), b"ro").unwrap();
        let mut perm = fs::metadata(root.join("ro.tmp")).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(root.join("ro.tmp"), perm).unwrap();
        fs::write(root.join("locked.tmp"), b"locked").unwrap();
        let _lock = fs::OpenOptions::new().read(true).share_mode(0).open(root.join("locked.tmp")).unwrap();
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(root.join("junction"))
            .arg(&outside)
            .status()
            .unwrap();
        assert!(st.success());

        let e = Engine::new();
        let stats = Stats::default();
        e.scan_dir(&root, &stats);
        assert_eq!(stats.found_files.load(Relaxed), 4, "junction must not be followed during scan");
        e.clean_target(&Target::Contents(root.clone()), &stats);

        assert!(outside.join("keep.txt").exists(), "junction target must survive");
        assert!(!root.join("junction").exists(), "junction link itself removed");
        assert!(root.join("locked.tmp").exists(), "locked file skipped");
        assert!(!root.join("ro.tmp").exists(), "read-only deleted");
        assert!(!root.join("a").exists(), "subdirs removed");
        assert!(root.exists(), "root kept");
        assert_eq!(stats.deleted_files.load(Relaxed), 3);
        assert_eq!(stats.skipped_files.load(Relaxed), 1);
        assert_eq!(stats.freed_bytes.load(Relaxed), 1000 + 500 + 2);
        assert!(!safe_root(Path::new(r"C:\")));
        assert!(!safe_root(Path::new(r"C:\Windows")));
        assert!(!safe_root(Path::new(r"C:\Users\")));
        assert!(safe_root(Path::new(r"C:\Windows\Temp")));
        assert!(safe_root(Path::new(r"C:\Windows.old")));
    }
    fn make_tree(root: &Path, dirs: usize, per_dir: usize) {
        (0..dirs).into_par_iter().for_each(|d| {
            let sub = root.join(format!("d{d}")).join("inner");
            fs::create_dir_all(&sub).unwrap();
            for f in 0..per_dir {
                fs::write(sub.join(format!("f{f}.tmp")), b"0123456789abcdef").unwrap();
            }
        });
    }

    /// Замер: старый способ (std::fs + rayon) против нового (NT API). Запуск:
    /// cargo test --release bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_delete() {
        let base = PathBuf::from(std::env::var("CPLUS_TEST_DIR").expect("CPLUS_TEST_DIR")).join("bench");
        let (dirs, per) = (200, 100); // 20 000 файлов
        let n = (dirs * per) as f64;

        let _ = fs::remove_dir_all(&base);
        make_tree(&base, dirs, per);
        let t = std::time::Instant::now();
        fn old_way(dir: &Path) {
            let entries: Vec<fs::DirEntry> = fs::read_dir(dir).unwrap().flatten().collect();
            entries.par_iter().for_each(|e| {
                let ft = e.file_type().unwrap();
                if ft.is_dir() {
                    old_way(&e.path());
                    let _ = fs::remove_dir(e.path());
                } else {
                    let _ = e.metadata();
                    let _ = fs::remove_file(e.path());
                }
            });
        }
        old_way(&base);
        let old = t.elapsed().as_secs_f64();

        let _ = fs::remove_dir_all(&base);
        make_tree(&base, dirs, per);
        let mut new = 0.0;
        for th in [2usize, 4, 8, 12, 24] {
            let _ = fs::remove_dir_all(&base);
            make_tree(&base, dirs, per);
            let e = Engine::with_threads(th);
            let st = Stats::default();
            let t = std::time::Instant::now();
            e.pool.install(|| e.clean_target(&Target::Contents(base.clone()), &st));
            new = t.elapsed().as_secs_f64();
            assert_eq!(st.deleted_files.load(Relaxed), (dirs * per) as u64);
            assert_eq!(fs::read_dir(&base).unwrap().count(), 0);
            println!("  новый, {th} потоков: {:.0} файлов/с", n / new);
        }
        let e = Engine::new();

        let si = sys::system_info();
        println!("CPU: {} | логических: {} | диск: {} | потоков: {}", si.cpu, si.logical, si.disk_kind(), e.threads);
        println!("старый способ: {:.2} с = {:.0} файлов/с", old, n / old);
        println!("новый способ:  {:.2} с = {:.0} файлов/с  (x{:.1})", new, n / new, old / new);
        let _ = fs::remove_dir_all(&base);
    }
    /// Замер очистки корзины. Перед запуском корзина должна содержать ТОЛЬКО тестовые файлы.
    /// CPLUS_RECYCLE_MODE=nt | shell
    #[test]
    #[ignore]
    fn bench_recycle() {
        let mode = std::env::var("CPLUS_RECYCLE_MODE").unwrap_or_default();
        let e = Engine::new();
        let st = Stats::default();
        e.pool.install(|| targets("recycle").par_iter().for_each(|t| e.scan_target(t, &st)));
        let files = st.found_files.load(Relaxed);
        let t = std::time::Instant::now();
        if mode == "shell" {
            sys::empty_recycle_bin();
        } else {
            e.pool.install(|| targets("recycle").par_iter().for_each(|t| e.clean_target(t, &st)));
            sys::refresh_recycle_bin_icon();
        }
        let dt = t.elapsed().as_secs_f64();
        println!("корзина [{mode}]: {files} файлов за {dt:.2} с = {:.0} файлов/с, осталось {}", files as f64 / dt, sys::recycle_bin_size());
    }
}
