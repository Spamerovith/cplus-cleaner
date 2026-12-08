// Интерфейс на egui: тёмная тема, карточки, собственные виджеты.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Pos2, Rect,
    Sense, Stroke, StrokeKind, Ui,
};

use crate::cleaner::{self, CatState, Engine, Group, Special, CATEGORIES};
use crate::settings::{self, AutoMode, Settings, DAYS};
use crate::updater::{self, State as UpdState};
use crate::{icon_art, sys};

const BG: Color32 = Color32::from_rgb(0x0E, 0x10, 0x16);
const SIDEBAR: Color32 = Color32::from_rgb(0x12, 0x15, 0x1D);
const CARD: Color32 = Color32::from_rgb(0x17, 0x1B, 0x24);
const CARD_HOVER: Color32 = Color32::from_rgb(0x1D, 0x22, 0x2D);
const BORDER: Color32 = Color32::from_rgb(0x25, 0x2B, 0x38);
const TEXT: Color32 = Color32::from_rgb(0xE8, 0xEA, 0xF0);
const DIM: Color32 = Color32::from_rgb(0x8A, 0x93, 0xA6);
const FAINT: Color32 = Color32::from_rgb(0x5A, 0x62, 0x74);
const CYAN: Color32 = Color32::from_rgb(0x22, 0xD3, 0xEE);
const VIOLET: Color32 = Color32::from_rgb(0x8B, 0x5C, 0xF6);
const GREEN: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
const AMBER: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
const RED: Color32 = Color32::from_rgb(0xF8, 0x71, 0x71);

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}
fn semi() -> FontFamily {
    FontFamily::Name("semi".into())
}

pub fn run() {
    let icon = icon_art::icon_rgba(64);
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("C+ Cleaner")
            .with_inner_size([1080.0, 740.0])
            .with_min_inner_size([880.0, 600.0])
            .with_icon(egui::IconData { rgba: icon, width: 64, height: 64 }),
        ..Default::default()
    };
    let _ = eframe::run_native("C+ Cleaner", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Clean,
    Auto,
    History,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Scan,
    Clean,
}

struct Report {
    freed: u64,
    deleted: u64,
    skipped: u64,
}

struct App {
    engine: Arc<Engine>,
    settings: Settings,
    page: Page,
    disk: (u64, u64),
    disk_t: Instant,
    job: Option<Job>,
    job_started: Instant,
    report: Arc<Mutex<Option<Report>>>,
    shown_report: Option<Report>,
    confirm: bool,
    task_on: bool,
    task_msg: Option<(String, bool)>,
    history: Vec<String>,
    logo: egui::TextureHandle,
    update: Arc<Mutex<UpdState>>,
    update_dismissed: bool,
    update_error_shown: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_style(&cc.egui_ctx);
        let rgba = icon_art::icon_rgba(96);
        let logo = cc.egui_ctx.load_texture(
            "logo",
            egui::ColorImage::from_rgba_unmultiplied([96, 96], &rgba),
            egui::TextureOptions::LINEAR,
        );
        let mut app = App {
            engine: Arc::new(Engine::new()),
            settings: Settings::load(),
            page: Page::Clean,
            disk: sys::disk_space("C:\\"),
            disk_t: Instant::now(),
            job: None,
            job_started: Instant::now(),
            report: Arc::new(Mutex::new(None)),
            shown_report: None,
            confirm: false,
            task_on: sys::task_exists(),
            task_msg: None,
            history: settings::log_read(),
            logo,
            update: Arc::new(Mutex::new(UpdState::Idle)),
            update_dismissed: false,
            update_error_shown: false,
        };
        app.start(Job::Scan, &cc.egui_ctx);
        app.check_updates(&cc.egui_ctx);
        app
    }

    fn busy(&self) -> bool {
        self.engine.busy.load(Relaxed)
    }

    fn start(&mut self, job: Job, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        self.engine.busy.store(true, Relaxed);
        self.job = Some(job);
        self.job_started = Instant::now();
        if job == Job::Clean {
            self.shown_report = None;
        }
        let engine = self.engine.clone();
        let sel = self.settings.selected.clone();
        let report = self.report.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            match job {
                Job::Scan => engine.scan(&sel),
                Job::Clean => {
                    let (_, before) = sys::disk_space("C:\\");
                    let sum = engine.clean(&sel);
                    let (_, after) = sys::disk_space("C:\\");
                    let freed = sum.freed.max(after.saturating_sub(before));
                    settings::log_append(&format!(
                        "{}|Вручную|{}|{}|{}",
                        sys::now_string(),
                        freed,
                        sum.deleted,
                        sum.skipped
                    ));
                    *report.lock().unwrap() = Some(Report { freed, deleted: sum.deleted, skipped: sum.skipped });
                }
            }
            engine.busy.store(false, Relaxed);
            ctx.request_repaint();
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.disk_t.elapsed().as_secs_f32() > 1.5 {
            self.disk = sys::disk_space("C:\\");
            self.disk_t = Instant::now();
        }
        if let Some(r) = self.report.lock().unwrap().take() {
            self.shown_report = Some(r);
            self.history = settings::log_read();
            self.disk = sys::disk_space("C:\\");
        }
        if !self.busy() {
            self.job = None;
        }
        if self.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }

        egui::SidePanel::left("nav")
            .exact_width(232.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(Margin::same(18)))
            .show(ctx, |ui| self.sidebar(ui));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 20 }))
            .show(ctx, |ui| {
                self.update_banner(ui);
                match self.page {
                    Page::Clean => self.page_clean(ui),
                    Page::Auto => self.page_auto(ui),
                    Page::History => self.page_history(ui),
                }
            });

        if self.confirm {
            let mut close = false;
            let mut go = false;
            egui::Modal::new(egui::Id::new("confirm"))
                .frame(egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(16)).inner_margin(Margin::same(24)).stroke(Stroke::new(1.0_f32, BORDER)))
                .show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.label(egui::RichText::new("Глубокая очистка").family(bold()).size(19.0).color(TEXT));
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Выбраны пункты глубокой очистки:").color(DIM));
                    for (i, c) in CATEGORIES.iter().enumerate() {
                        if self.settings.selected[i] && cleaner::is_deep(i) {
                            ui.label(egui::RichText::new(format!("•  {}", c.name)).color(AMBER));
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Эти действия нельзя отменить. Продолжить?").color(DIM));
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "Очистить", vec2(140.0, 38.0), true).clicked() {
                            go = true;
                        }
                        if secondary_button(ui, "Отмена", vec2(110.0, 38.0), true).clicked() {
                            close = true;
                        }
                    });
                });
            if go {
                self.confirm = false;
                self.start(Job::Clean, ctx);
            } else if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.confirm = false;
            }
        }
    }
}

// ================= страницы =================

impl App {
    fn sidebar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(vec2(40.0, 40.0)));
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add_space(1.0);
                ui.label(egui::RichText::new("C+ Cleaner").family(bold()).size(19.0).color(TEXT));
                ui.label(egui::RichText::new("очистка диска C:").size(12.0).color(DIM));
            });
        });
        ui.add_space(26.0);
        for (p, title, glyph) in [
            (Page::Clean, "Очистка", "◆"),
            (Page::Auto, "Автоочистка", "◷"),
            (Page::History, "Журнал", "≡"),
        ] {
            if nav_item(ui, title, glyph, self.page == p).clicked() {
                self.page = p;
                if p == Page::History {
                    self.history = settings::log_read();
                }
            }
            ui.add_space(4.0);
        }

        // Низ панели: состояние диска и автоочистки
        let avail = ui.available_height();
        ui.add_space((avail - 196.0).max(8.0));
        let (total, free) = self.disk;
        let used = total.saturating_sub(free);
        let frac = if total > 0 { used as f32 / total as f32 } else { 0.0 };
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Диск C:").family(semi()).size(13.5).color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(format!("{:.0}%", frac * 100.0)).size(12.5).color(usage_color(frac)));
                    });
                });
                ui.add_space(6.0);
                bar(ui, frac, usage_color(frac), 6.0);
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!("свободно {}", sys::fmt_size(free))).size(12.0).color(DIM));
                let si = sys::system_info();
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(short_cpu(&si.cpu, si.vendor())).size(11.0).color(FAINT)).truncate());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("{} · {} потоков удаления", si.disk_kind(), self.engine.threads))
                            .size(11.0)
                            .color(FAINT),
                    )
                    .truncate(),
                )
                .on_hover_text(format!(
                    "{}\nЛогических ядер: {}\nДиск C: {}\nПотоков удаления: {}",
                    si.cpu,
                    si.logical,
                    si.disk_kind(),
                    self.engine.threads
                ));
            });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let (c, t) = if self.task_on { (GREEN, "Автоочистка включена") } else { (FAINT, "Автоочистка выключена") };
            let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, c);
            ui.label(egui::RichText::new(t).size(12.0).color(DIM));
        });
        ui.add_space(2.0);
        let st = self.update.lock().unwrap().clone();
        let hint = match st {
            UpdState::Checking => "проверка…".to_string(),
            UpdState::UpToDate => "последняя версия".to_string(),
            UpdState::Available { ref tag, .. } => format!("есть {tag}"),
            UpdState::Downloading { .. } => "загрузка…".to_string(),
            UpdState::Failed(_) => "нет связи".to_string(),
            UpdState::Idle => "проверить".to_string(),
        };
        let resp = ui.add(
            egui::Label::new(egui::RichText::new(format!("v{} · {}", updater::VERSION, hint)).size(11.5).color(FAINT))
                .sense(Sense::click()),
        );
        if resp.clicked() && !matches!(st, UpdState::Checking | UpdState::Downloading { .. }) {
            self.update_dismissed = false;
            self.check_updates(ui.ctx());
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    fn check_updates(&mut self, ctx: &egui::Context) {
        *self.update.lock().unwrap() = UpdState::Checking;
        let st = self.update.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = updater::check();
            *st.lock().unwrap() = r;
            ctx.request_repaint();
        });
    }

    fn install_update(&mut self, tag: String, url: String, ctx: &egui::Context) {
        *self.update.lock().unwrap() = UpdState::Downloading { tag };
        let st = self.update.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // при успехе программа перезапускается и сюда не возвращается
            if let Err(e) = updater::install(&url) {
                *st.lock().unwrap() = UpdState::Failed(e);
            }
            ctx.request_repaint();
        });
    }

    fn update_banner(&mut self, ui: &mut Ui) {
        let st = self.update.lock().unwrap().clone();
        let (text, col, action) = match &st {
            UpdState::Available { tag, url } if !self.update_dismissed => (
                format!("Доступна новая версия {tag} (у вас v{})", updater::VERSION),
                CYAN,
                Some((tag.clone(), url.clone())),
            ),
            UpdState::Downloading { tag } => (format!("Загрузка {tag}… программа перезапустится сама"), CYAN, None),
            UpdState::Failed(e) if self.update_error_shown => (e.clone(), RED, None),
            _ => return,
        };
        egui::Frame::new()
            .fill(col.gamma_multiply(0.12))
            .stroke(Stroke::new(1.0_f32, col.gamma_multiply(0.5)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if matches!(st, UpdState::Downloading { .. }) {
                        ui.add(egui::Spinner::new().size(14.0).color(CYAN));
                    } else {
                        ui.label(egui::RichText::new("⟳").size(15.0).color(col));
                    }
                    ui.label(egui::RichText::new(text).family(semi()).size(14.0).color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some((tag, url)) = action {
                            if secondary_button(ui, "Позже", vec2(90.0, 32.0), true).clicked() {
                                self.update_dismissed = true;
                            }
                            if primary_button(ui, "Обновить", vec2(120.0, 32.0), !self.busy()).clicked() {
                                self.update_error_shown = true;
                                self.install_update(tag, url, ui.ctx());
                            }
                        } else if matches!(st, UpdState::Failed(_)) {
                            if secondary_button(ui, "Закрыть", vec2(90.0, 32.0), true).clicked() {
                                self.update_error_shown = false;
                            }
                        }
                    });
                });
            });
        ui.add_space(14.0);
    }

    fn page_clean(&mut self, ui: &mut Ui) {
        let busy = self.busy();
        let found = self.engine.total_found();
        let (total, free) = self.disk;
        let used = total.saturating_sub(free);
        let frac = if total > 0 { used as f32 / total as f32 } else { 0.0 };

        // ---------- главная карточка ----------
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(CornerRadius::same(18))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(Margin::same(22))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ring(ui, frac, 56.0);
                    ui.add_space(18.0);
                    ui.vertical(|ui| {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Локальный диск C:").size(13.0).color(DIM));
                        ui.label(
                            egui::RichText::new(format!("{} свободно", sys::fmt_size(free)))
                                .family(bold())
                                .size(26.0)
                                .color(TEXT),
                        );
                        ui.label(egui::RichText::new(format!("занято {} из {}", sys::fmt_size(used), sys::fmt_size(total))).size(13.0).color(DIM));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Можно освободить").size(13.0).color(DIM));
                            let txt = if self.job == Some(Job::Scan) && busy { format!("{}…", sys::fmt_size(found)) } else { sys::fmt_size(found) };
                            ui.label(egui::RichText::new(txt).family(bold()).size(15.0).color(CYAN));
                        });
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.allocate_ui_with_layout(vec2(190.0, 110.0), egui::Layout::top_down(egui::Align::Max), |ui| {
                            let any = self.settings.selected.iter().any(|&b| b);
                            if busy {
                                if secondary_button(ui, "Остановить", vec2(190.0, 44.0), true).clicked() {
                                    self.engine.cancel.store(true, Relaxed);
                                }
                            } else if primary_button(ui, "Очистить", vec2(190.0, 50.0), any).clicked() {
                                let deep = (0..CATEGORIES.len()).any(|i| self.settings.selected[i] && cleaner::is_deep(i));
                                if deep {
                                    self.confirm = true;
                                } else {
                                    self.start(Job::Clean, ui.ctx());
                                }
                            }
                            ui.add_space(8.0);
                            if secondary_button(ui, "Анализ", vec2(190.0, 38.0), !busy && any).clicked() {
                                self.shown_report = None;
                                self.start(Job::Scan, ui.ctx());
                            }
                        });
                    });
                });

                // прогресс / итог
                if busy {
                    ui.add_space(16.0);
                    let s = self.engine.summary(&self.settings.selected);
                    let phase = self.engine.phase.lock().unwrap().clone();
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(CYAN));
                        ui.label(egui::RichText::new(&phase).size(13.0).color(TEXT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let el = self.job_started.elapsed().as_secs_f64();
                            let secs = el as u64;
                            let txt = if self.job == Some(Job::Clean) {
                                let del_t = self
                                    .engine
                                    .clean_started
                                    .lock()
                                    .unwrap()
                                    .map(|t| t.elapsed().as_secs_f64())
                                    .unwrap_or(el);
                                let rate = if del_t > 0.3 { (s.deleted as f64 / del_t) as u64 } else { 0 };
                                let mbs = if del_t > 0.3 { s.freed as f64 / del_t } else { 0.0 } as u64;
                                format!(
                                    "{} файлов/с · {}/с · удалено {} · пропущено {} · {} · {} с",
                                    rate,
                                    sys::fmt_size(mbs),
                                    s.deleted,
                                    s.skipped,
                                    sys::fmt_size(s.freed),
                                    secs
                                )
                            } else {
                                format!("{} с", secs)
                            };
                            ui.label(egui::RichText::new(txt).size(12.5).color(DIM));
                        });
                    });
                    ui.add_space(6.0);
                    indeterminate(ui);
                } else if let Some(r) = &self.shown_report {
                    ui.add_space(16.0);
                    egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(0x34, 0xD3, 0x99, 22))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("✔").size(15.0).color(GREEN));
                                ui.label(egui::RichText::new(format!("Освобождено {}", sys::fmt_size(r.freed))).family(semi()).size(14.5).color(GREEN));
                                ui.label(
                                    egui::RichText::new(format!(
                                        "удалено файлов: {}   ·   пропущено занятых: {}",
                                        r.deleted, r.skipped
                                    ))
                                    .size(13.0)
                                    .color(DIM),
                                );
                            });
                        });
                }
            });

        ui.add_space(18.0);

        // ---------- пресеты ----------
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Что очищать").family(bold()).size(17.0).color(TEXT));
            ui.add_space(10.0);
            let mut changed = false;
            if chip(ui, "Рекомендуемое", false, !busy).clicked() {
                for (i, c) in CATEGORIES.iter().enumerate() {
                    self.settings.selected[i] = c.recommended;
                }
                changed = true;
            }
            if chip(ui, "Максимум", false, !busy).clicked() {
                for s in self.settings.selected.iter_mut() {
                    *s = true;
                }
                changed = true;
            }
            if chip(ui, "Снять всё", false, !busy).clicked() {
                for s in self.settings.selected.iter_mut() {
                    *s = false;
                }
                changed = true;
            }
            if changed {
                self.settings.save();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let n = self.settings.selected.iter().filter(|&&b| b).count();
                ui.label(egui::RichText::new(format!("выбрано {} из {}", n, CATEGORIES.len())).size(12.5).color(DIM));
            });
        });
        ui.add_space(10.0);

        // ---------- список категорий ----------
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut changed = false;
            for g in [Group::System, Group::Browsers, Group::Apps, Group::Dev, Group::Deep] {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(g.title().to_uppercase()).family(semi()).size(11.5).color(FAINT));
                ui.add_space(4.0);
                for (i, c) in CATEGORIES.iter().enumerate() {
                    if c.group != g {
                        continue;
                    }
                    if self.category_row(ui, i, busy) {
                        changed = true;
                    }
                    ui.add_space(6.0);
                }
            }
            if changed {
                self.settings.save();
            }
            ui.add_space(8.0);
        });
    }

    fn category_row(&mut self, ui: &mut Ui, i: usize, busy: bool) -> bool {
        let c = &CATEGORIES[i];
        let st = &self.engine.stats[i];
        let on = self.settings.selected[i];
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 62.0), Sense::click());
        let hovered = resp.hovered() && !busy;
        let p = ui.painter().clone();
        p.rect_filled(rect, CornerRadius::same(12), if hovered { CARD_HOVER } else { CARD });
        if on {
            p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0x22, 0xD3, 0xEE, 40)), StrokeKind::Inside);
        }

        // переключатель
        let t = ui.ctx().animate_bool_with_time(egui::Id::new(("sw", i)), on, 0.15);
        let sw = Rect::from_center_size(pos2(rect.left() + 34.0, rect.center().y), vec2(38.0, 22.0));
        let off_c = Color32::from_rgb(0x2A, 0x31, 0x3F);
        p.rect_filled(sw, CornerRadius::same(11), lerp_color(off_c, CYAN, t));
        let kx = egui::lerp(sw.left() + 11.0..=sw.right() - 11.0, t);
        p.circle_filled(pos2(kx, sw.center().y), 8.0, Color32::WHITE);

        // текст
        let x0 = rect.left() + 66.0;
        let right_w = 190.0;
        let text_w = (rect.right() - right_w - x0 - 10.0).max(60.0);
        let name_col = if on { TEXT } else { DIM };
        let name = elided(&p, c.name, FontId::new(15.0, semi()), name_col, text_w);
        p.galley(pos2(x0, rect.top() + 11.0), name, name_col);
        let desc = elided(&p, c.desc,FontId::new(12.5, FontFamily::Proportional), FAINT, text_w);
        p.galley(pos2(x0, rect.top() + 34.0), desc, FAINT);

        // справа: размер / состояние
        let rx = rect.right() - 18.0;
        let cy = rect.center().y;
        let state = st.state();
        let found = st.found_bytes.load(Relaxed);
        match state {
            CatState::Scanning | CatState::Cleaning => {
                let spin = Rect::from_center_size(pos2(rx - 8.0, cy), vec2(16.0, 16.0));
                ui.put(spin, egui::Spinner::new().size(15.0).color(if state == CatState::Cleaning { VIOLET } else { CYAN }));
                if state == CatState::Cleaning {
                    let freed = st.freed_bytes.load(Relaxed);
                    p.text(pos2(rx - 26.0, cy), Align2::RIGHT_CENTER, sys::fmt_size(freed), FontId::new(13.0, FontFamily::Proportional), DIM);
                } else if found > 0 {
                    p.text(pos2(rx - 26.0, cy), Align2::RIGHT_CENTER, sys::fmt_size(found), FontId::new(13.0, FontFamily::Proportional), DIM);
                }
            }
            CatState::Done => {
                let freed = st.freed_bytes.load(Relaxed);
                let skipped = st.skipped_files.load(Relaxed);
                p.text(pos2(rx, cy - 8.0), Align2::RIGHT_CENTER, format!("−{}", sys::fmt_size(freed)), FontId::new(14.5, semi()), GREEN);
                let ms = st.elapsed_ms.load(Relaxed);
                let del = st.deleted_files.load(Relaxed);
                let mut sub = format!("{} файлов · {:.1} с", del, ms as f64 / 1000.0);
                if skipped > 0 {
                    sub += &format!(" · пропущено {}", skipped);
                }
                p.text(pos2(rx, cy + 11.0), Align2::RIGHT_CENTER, sub, FontId::new(11.5, FontFamily::Proportional), FAINT);
            }
            CatState::Scanned => {
                let (txt, col) = if c.special == Special::Dism {
                    ("—".to_string(), DIM)
                } else if found > 0 {
                    (sys::fmt_size(found), if on { CYAN } else { DIM })
                } else {
                    ("пусто".to_string(), FAINT)
                };
                p.text(pos2(rx, cy - (if found > 0 { 8.0 } else { 0.0 })), Align2::RIGHT_CENTER, txt, FontId::new(15.0, semi()), col);
                if found > 0 {
                    let files = st.found_files.load(Relaxed);
                    let sub = if files > 0 { format!("{} файлов", files) } else { String::new() };
                    p.text(pos2(rx, cy + 11.0), Align2::RIGHT_CENTER, sub, FontId::new(11.5, FontFamily::Proportional), FAINT);
                }
            }
            CatState::Idle => {
                p.text(pos2(rx, cy), Align2::RIGHT_CENTER, if on { "…" } else { "" }, FontId::new(14.0, FontFamily::Proportional), FAINT);
            }
        }
        if resp.clicked() && !busy {
            self.settings.selected[i] = !on;
            return true;
        }
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        false
    }

    fn page_auto(&mut self, ui: &mut Ui) {
        title(ui, "Автоочистка", "Программа сама очистит диск по расписанию через планировщик Windows");
        ui.add_space(16.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card(ui, |ui| {
                ui.label(egui::RichText::new("Когда запускать").family(semi()).size(15.0).color(TEXT));
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    for m in AutoMode::ALL {
                        if chip(ui, m.title(), self.settings.auto_mode == m, true).clicked() {
                            self.settings.auto_mode = m;
                        }
                    }
                });
                let m = self.settings.auto_mode;
                if m == AutoMode::Daily || m == AutoMode::Weekly || m == AutoMode::Hourly {
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if m == AutoMode::Hourly { "Начиная с" } else { "Время" }).color(DIM));
                        ui.add_space(6.0);
                        egui::ComboBox::from_id_salt("hour")
                            .width(64.0)
                            .selected_text(format!("{:02}", self.settings.hour))
                            .show_ui(ui, |ui| {
                                for h in 0..24 {
                                    ui.selectable_value(&mut self.settings.hour, h, format!("{h:02}"));
                                }
                            });
                        ui.label(egui::RichText::new(":").color(DIM));
                        egui::ComboBox::from_id_salt("minute")
                            .width(64.0)
                            .selected_text(format!("{:02}", self.settings.minute))
                            .show_ui(ui, |ui| {
                                for mm in (0..60).step_by(5) {
                                    ui.selectable_value(&mut self.settings.minute, mm, format!("{mm:02}"));
                                }
                            });
                    });
                }
                if m == AutoMode::Weekly {
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("День").color(DIM));
                        ui.add_space(6.0);
                        for (d, (_, name)) in DAYS.iter().enumerate() {
                            if chip(ui, name, self.settings.day == d, true).clicked() {
                                self.settings.day = d;
                            }
                        }
                    });
                }
            });
            ui.add_space(12.0);
            card(ui, |ui| {
                ui.label(egui::RichText::new("Условие").family(semi()).size(15.0).color(TEXT));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let mut only_low = self.settings.min_free_gb > 0;
                    if switch(ui, &mut only_low).clicked() {
                        self.settings.min_free_gb = if only_low { 20 } else { 0 };
                    }
                    ui.label(egui::RichText::new("Чистить, только если свободно меньше").color(TEXT));
                    if self.settings.min_free_gb > 0 {
                        ui.add(egui::DragValue::new(&mut self.settings.min_free_gb).range(1..=2000).suffix(" ГБ"));
                    }
                });
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(
                        "Очищаются категории, отмеченные на странице «Очистка». Пункты глубокой очистки \
                         (Windows.old, гибернация, WinSxS, Prefetch) в автоматическом режиме не выполняются. \
                         Занятые файлы пропускаются.",
                    )
                    .size(12.5)
                    .color(DIM),
                );
            });
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "Сохранить", vec2(170.0, 42.0), true).clicked() {
                    self.settings.save();
                    let ok = self.settings.apply_task();
                    self.task_on = sys::task_exists();
                    self.task_msg = Some(if ok {
                        if self.settings.auto_mode == AutoMode::Off {
                            ("Автоочистка выключена".into(), true)
                        } else {
                            (format!("Готово: {}", self.settings.auto_mode.title().to_lowercase()), true)
                        }
                    } else {
                        ("Не удалось изменить задачу планировщика".into(), false)
                    });
                }
                if self.task_on {
                    ui.add_space(6.0);
                    if secondary_button(ui, "Запустить сейчас", vec2(170.0, 42.0), !self.busy()).clicked() {
                        sys::run_hidden(&sys::system32("schtasks.exe"), &["/Run", "/TN", sys::TASK_NAME]);
                        self.task_msg = Some(("Автоочистка запущена в фоне, итог появится в журнале".into(), true));
                    }
                }
                if let Some((m, ok)) = &self.task_msg {
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new(m).size(13.0).color(if *ok { GREEN } else { RED }));
                }
            });
            ui.add_space(14.0);
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            ui.label(
                egui::RichText::new(format!(
                    "Задача: «{}». Запускается файл: {}. Если переместите программу, нажмите «Сохранить» ещё раз.",
                    sys::TASK_NAME,
                    exe
                ))
                .size(12.0)
                .color(FAINT),
            );
        });
    }

    fn page_history(&mut self, ui: &mut Ui) {
        let entries: Vec<Vec<String>> = self
            .history
            .iter()
            .map(|l| l.split('|').map(|s| s.to_string()).collect::<Vec<_>>())
            .filter(|v| v.len() >= 5)
            .collect();
        let total: u64 = entries.iter().map(|v| v[2].parse::<u64>().unwrap_or(0)).sum();
        title(ui, "Журнал", &format!("Всего освобождено: {}", sys::fmt_size(total)));
        ui.add_space(16.0);
        if entries.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("Пока пусто").family(semi()).size(16.0).color(DIM));
                ui.label(egui::RichText::new("Здесь появятся результаты ручной и автоматической очистки").size(13.0).color(FAINT));
            });
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for v in &entries {
                let w = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(vec2(w, 54.0), Sense::hover());
                let p = ui.painter().clone();
                p.rect_filled(rect, CornerRadius::same(12), CARD);
                let auto = v[1] == "Авто";
                let badge_c = if auto { VIOLET } else { CYAN };
                let badge = Rect::from_min_size(pos2(rect.left() + 16.0, rect.center().y - 11.0), vec2(78.0, 22.0));
                p.rect_filled(badge, CornerRadius::same(11), badge_c.gamma_multiply(0.18));
                p.text(badge.center(), Align2::CENTER_CENTER, &v[1], FontId::new(12.0, semi()), badge_c);
                p.text(pos2(rect.left() + 110.0, rect.center().y), Align2::LEFT_CENTER, &v[0], FontId::new(14.0, FontFamily::Proportional), TEXT);
                let freed = v[2].parse::<u64>().unwrap_or(0);
                p.text(pos2(rect.right() - 18.0, rect.center().y - 8.0), Align2::RIGHT_CENTER, format!("−{}", sys::fmt_size(freed)), FontId::new(15.0, semi()), GREEN);
                p.text(
                    pos2(rect.right() - 18.0, rect.center().y + 11.0),
                    Align2::RIGHT_CENTER,
                    format!("удалено {} · пропущено {}", v[3], v[4]),
                    FontId::new(11.5, FontFamily::Proportional),
                    FAINT,
                );
                ui.add_space(6.0);
            }
        });
    }
}

// ================= виджеты =================

fn title(ui: &mut Ui, t: &str, sub: &str) {
    ui.label(egui::RichText::new(t).family(bold()).size(26.0).color(TEXT));
    ui.label(egui::RichText::new(sub).size(13.5).color(DIM));
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn nav_item(ui: &mut Ui, text: &str, glyph: &str, active: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
    let p = ui.painter().clone();
    let hover_t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || active, 0.12);
    if active {
        p.rect_filled(rect, CornerRadius::same(10), Color32::from_rgba_unmultiplied(0x22, 0xD3, 0xEE, 26));
        let bar = Rect::from_min_size(pos2(rect.left(), rect.top() + 10.0), vec2(3.0, 20.0));
        p.rect_filled(bar, CornerRadius::same(2), CYAN);
    } else if hover_t > 0.0 {
        p.rect_filled(rect, CornerRadius::same(10), Color32::from_white_alpha((10.0 * hover_t) as u8));
    }
    let col = if active { TEXT } else { lerp_color(DIM, TEXT, hover_t) };
    p.text(pos2(rect.left() + 18.0, rect.center().y), Align2::CENTER_CENTER, glyph, FontId::new(14.0, FontFamily::Proportional), if active { CYAN } else { col });
    p.text(pos2(rect.left() + 36.0, rect.center().y), Align2::LEFT_CENTER, text, FontId::new(14.5, semi()), col);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn primary_button(ui: &mut Ui, text: &str, size: egui::Vec2, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() && enabled, 0.12);
    let press = if resp.is_pointer_button_down_on() && enabled { 0.97 } else { 1.0 };
    let rect = Rect::from_center_size(rect.center(), rect.size() * press);
    let (mut c1, mut c2) = (CYAN, VIOLET);
    if !enabled {
        c1 = Color32::from_rgb(0x2A, 0x31, 0x3F);
        c2 = c1;
    } else if t > 0.0 {
        c1 = lerp_color(c1, Color32::WHITE, 0.12 * t);
        c2 = lerp_color(c2, Color32::WHITE, 0.12 * t);
    }
    gradient_pill(ui.painter(), rect, 12.0, c1, c2);
    p_text(ui, rect.center(), text, FontId::new(16.0, bold()), if enabled { Color32::WHITE } else { FAINT });
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn secondary_button(ui: &mut Ui, text: &str, size: egui::Vec2, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() && enabled, 0.12);
    let p = ui.painter().clone();
    let fill = lerp_color(Color32::from_rgb(0x20, 0x26, 0x32), Color32::from_rgb(0x2A, 0x31, 0x40), t);
    p.rect_filled(rect, CornerRadius::same(12), fill);
    p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0_f32, BORDER), StrokeKind::Inside);
    p_text(ui, rect.center(), text, FontId::new(14.5, semi()), if enabled { TEXT } else { FAINT });
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn chip(ui: &mut Ui, text: &str, selected: bool, enabled: bool) -> egui::Response {
    let font = FontId::new(13.0, semi());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, TEXT);
    let size = vec2(galley.size().x + 28.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() && enabled, 0.12);
    let p = ui.painter().clone();
    let (fill, stroke, col) = if selected {
        (Color32::from_rgba_unmultiplied(0x22, 0xD3, 0xEE, 34), CYAN, CYAN)
    } else {
        (lerp_color(CARD, CARD_HOVER, t), BORDER, if enabled { TEXT } else { FAINT })
    };
    p.rect_filled(rect, CornerRadius::same(16), fill);
    p.rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.0_f32, stroke), StrokeKind::Inside);
    p.galley(rect.center() - galley.size() / 2.0, galley, col);
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn switch(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.15);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(11), lerp_color(Color32::from_rgb(0x2A, 0x31, 0x3F), CYAN, t));
    let kx = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    p.circle_filled(pos2(kx, rect.center().y), 8.0, Color32::WHITE);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn p_text(ui: &Ui, center: Pos2, text: &str, font: FontId, color: Color32) {
    ui.painter().text(center, Align2::CENTER_CENTER, text, font, color);
}

fn gradient_pill(p: &egui::Painter, rect: Rect, r: f32, c1: Color32, c2: Color32) {
    let r = r.min(rect.height() / 2.0);
    p.rect_filled(Rect::from_min_size(rect.min, vec2(r * 2.0, rect.height())), CornerRadius::same(r as u8), c1);
    p.rect_filled(Rect::from_min_max(pos2(rect.right() - r * 2.0, rect.top()), rect.max), CornerRadius::same(r as u8), c2);
    let mut mesh = egui::epaint::Mesh::default();
    let (x0, x1) = (rect.left() + r, rect.right() - r);
    mesh.colored_vertex(pos2(x0, rect.top()), c1);
    mesh.colored_vertex(pos2(x1, rect.top()), c2);
    mesh.colored_vertex(pos2(x1, rect.bottom()), c2);
    mesh.colored_vertex(pos2(x0, rect.bottom()), c1);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(mesh));
}

fn bar(ui: &mut Ui, frac: f32, color: Color32, h: f32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same((h / 2.0) as u8), Color32::from_rgb(0x26, 0x2C, 0x39));
    let fw = (rect.width() * frac.clamp(0.0, 1.0)).max(h);
    p.rect_filled(Rect::from_min_size(rect.min, vec2(fw, h)), CornerRadius::same((h / 2.0) as u8), color);
}

fn indeterminate(ui: &mut Ui) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 4.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(2), Color32::from_rgb(0x26, 0x2C, 0x39));
    let time = ui.input(|i| i.time) as f32;
    let t = (time * 0.7).fract();
    let seg = w * 0.28;
    let x = rect.left() - seg + (w + seg) * t;
    let r = Rect::from_min_max(pos2(x.max(rect.left()), rect.top()), pos2((x + seg).min(rect.right()), rect.bottom()));
    if r.width() > 0.0 {
        gradient_pill(&p, r, 2.0, CYAN, VIOLET);
    }
}

fn ring(ui: &mut Ui, frac: f32, radius: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(radius * 2.0 + 12.0, radius * 2.0 + 12.0), Sense::hover());
    let c = rect.center();
    let p = ui.painter().clone();
    let width: f32 = 11.0;
    p.circle_stroke(c, radius, Stroke::new(width, Color32::from_rgb(0x25, 0x2B, 0x38)));
    let col = usage_color(frac);
    let n = 96;
    let end = frac.clamp(0.0, 1.0) * std::f32::consts::TAU;
    let pts: Vec<Pos2> = (0..=n)
        .map(|k| {
            let a = -std::f32::consts::FRAC_PI_2 + end * k as f32 / n as f32;
            pos2(c.x + radius * a.cos(), c.y + radius * a.sin())
        })
        .collect();
    if frac > 0.0 {
        p.add(egui::Shape::line(pts.clone(), Stroke::new(width, col)));
        p.circle_filled(pts[0], width / 2.0, col);
        p.circle_filled(*pts.last().unwrap(), width / 2.0, col);
    }
    p.text(c - vec2(0.0, 6.0), Align2::CENTER_CENTER, format!("{:.0}%", frac * 100.0), FontId::new(20.0, bold()), TEXT);
    p.text(c + vec2(0.0, 14.0), Align2::CENTER_CENTER, "занято", FontId::new(11.0, FontFamily::Proportional), DIM);
}

/// «AMD Ryzen 5 5600 6-Core Processor» → «Ryzen 5 5600», «Intel(R) Core(TM) i7-12700K» → «Core i7-12700K».
fn short_cpu(name: &str, vendor: &str) -> String {
    let mut s = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    for cut in [" with ", " CPU @", " @ ", " Processor"] {
        if let Some(i) = s.find(cut) {
            s.truncate(i);
        }
    }
    let all: Vec<&str> = s.split_whitespace().collect();
    // «13th Gen» и подобное — убрать
    let words: Vec<&str> = all
        .iter()
        .enumerate()
        .filter(|(i, w)| **w != "Gen" && all.get(i + 1) != Some(&"Gen"))
        .map(|(_, w)| *w)
        .collect::<Vec<_>>()
        .into_iter()
        .filter(|w| !w.ends_with("-Core") && !w.ends_with("-core") && *w != "AMD" && *w != "Intel" && *w != "CPU")
        .collect();
    let short = words.join(" ");
    match (vendor, short.is_empty()) {
        ("", true) => "Процессор".into(),
        (v, true) => v.into(),
        ("", false) => short,
        (v, false) => format!("{v} {short}"),
    }
}

fn usage_color(frac: f32) -> Color32 {
    if frac > 0.92 {
        RED
    } else if frac > 0.8 {
        AMBER
    } else {
        CYAN
    }
}

fn elided(p: &egui::Painter, text: &str, font: FontId, color: Color32, max_w: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
    p.layout_job(job)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

// ================= стиль и шрифты =================

fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fdir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    let mut load = |key: &str, files: &[&str]| -> bool {
        for f in files {
            if let Ok(bytes) = std::fs::read(format!("{fdir}{f}")) {
                fonts.font_data.insert(key.to_string(), Arc::new(egui::FontData::from_owned(bytes)));
                return true;
            }
        }
        false
    };
    let has_reg = load("ui", &["segoeui.ttf"]);
    let has_bold = load("ui-bold", &["segoeuib.ttf", "segoeui.ttf"]);
    let has_semi = load("ui-semi", &["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf"]);
    let has_sym = load("ui-sym", &["seguisym.ttf"]);
    let base: Vec<String> = fonts.families[&FontFamily::Proportional].clone();
    let with = |first: Option<&str>| {
        let mut v: Vec<String> = Vec::new();
        if let Some(f) = first {
            v.push(f.to_string());
        }
        v.extend(base.iter().cloned());
        if has_sym {
            v.push("ui-sym".into());
        }
        v
    };
    let reg = with(if has_reg { Some("ui") } else { None });
    let bold_v = with(if has_bold { Some("ui-bold") } else { None });
    let semi_v = with(if has_semi { Some("ui-semi") } else { None });
    fonts.families.insert(FontFamily::Proportional, reg);
    fonts.families.insert(bold(), bold_v);
    fonts.families.insert(semi(), semi_v);
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(0x0B, 0x0D, 0x12);
    v.faint_bg_color = CARD;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x22, 0xD3, 0xEE, 70);
    v.selection.stroke = Stroke::new(1.0_f32, CYAN);
    v.window_corner_radius = CornerRadius::same(12);
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.menu_corner_radius = CornerRadius::same(10);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(8);
    }
    v.widgets.noninteractive.fg_stroke.color = TEXT;
    v.widgets.inactive.bg_fill = Color32::from_rgb(0x20, 0x26, 0x32);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x20, 0x26, 0x32);
    v.widgets.inactive.fg_stroke.color = TEXT;
    v.widgets.hovered.bg_fill = Color32::from_rgb(0x2A, 0x31, 0x40);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2A, 0x31, 0x40);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x3A, 0x44, 0x58));
    v.widgets.active.bg_fill = Color32::from_rgb(0x30, 0x38, 0x4A);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x30, 0x38, 0x4A);
    ctx.set_visuals(v);

    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.scroll.bar_width = 6.0;
        s.text_styles.insert(egui::TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
    });
}
