#![windows_subsystem = "windows"]

mod cleaner;
mod icon_art;
mod ntfs;
mod settings;
mod sys;
mod ui;
mod updater;

use settings::Settings;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--scan-report") {
        // Диагностика: только анализ (ничего не удаляет), итог в файл.
        let engine = cleaner::Engine::new();
        let sel = vec![true; cleaner::CATEGORIES.len()];
        engine.scan(&sel);
        let mut out = String::new();
        for (k, c) in cleaner::CATEGORIES.iter().enumerate() {
            let st = &engine.stats[k];
            out += &format!(
                "{}\t{}\t{}\n",
                c.id,
                sys::fmt_size(st.found_bytes.load(std::sync::atomic::Ordering::Relaxed)),
                st.found_files.load(std::sync::atomic::Ordering::Relaxed)
            );
        }
        out += &format!("ИТОГО\t{}\n", sys::fmt_size(engine.total_found()));
        if let Some(path) = args.get(i + 1) {
            let _ = std::fs::write(path, out);
        }
        return;
    }
    if args.iter().any(|a| a == "--auto") {
        run_auto();
        return;
    }
    updater::cleanup_old();
    ui::run();
}

/// Тихий режим для планировщика: чистит выбранные категории и пишет итог в журнал.
fn run_auto() {
    let s = Settings::load();
    if s.min_free_gb > 0 {
        let (_, free) = sys::disk_space("C:\\");
        if free >= s.min_free_gb as u64 * 1024 * 1024 * 1024 {
            return;
        }
    }
    // Тяжёлые операции (гибернация, DISM, Windows.old) в автоочистке не выполняем.
    let sel: Vec<bool> = s
        .selected
        .iter()
        .enumerate()
        .map(|(i, &on)| on && !cleaner::is_deep(i))
        .collect();
    let engine = cleaner::Engine::new();
    let (_, before) = sys::disk_space("C:\\");
    let sum = engine.clean(&sel);
    let (_, after) = sys::disk_space("C:\\");
    let freed = sum.freed.max(after.saturating_sub(before));
    settings::log_append(&format!(
        "{}|Авто|{}|{}|{}",
        sys::now_string(),
        freed,
        sum.deleted,
        sum.skipped
    ));
}
