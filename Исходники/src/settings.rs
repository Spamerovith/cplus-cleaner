// Настройки и журнал (простые текстовые файлы в %APPDATA%\C+ Cleaner).

use crate::cleaner::CATEGORIES;
use crate::sys;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AutoMode {
    Off,
    Logon,
    Hourly,
    Daily,
    Weekly,
}

impl AutoMode {
    pub const ALL: [AutoMode; 5] = [AutoMode::Off, AutoMode::Logon, AutoMode::Hourly, AutoMode::Daily, AutoMode::Weekly];
    pub fn key(self) -> &'static str {
        match self {
            AutoMode::Off => "off",
            AutoMode::Logon => "logon",
            AutoMode::Hourly => "hourly",
            AutoMode::Daily => "daily",
            AutoMode::Weekly => "weekly",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            AutoMode::Off => "Выключена",
            AutoMode::Logon => "При входе в Windows",
            AutoMode::Hourly => "Каждый час",
            AutoMode::Daily => "Каждый день",
            AutoMode::Weekly => "Раз в неделю",
        }
    }
    fn from_key(s: &str) -> AutoMode {
        Self::ALL.into_iter().find(|m| m.key() == s).unwrap_or(AutoMode::Off)
    }
}

pub const DAYS: [(&str, &str); 7] = [
    ("MON", "Пн"), ("TUE", "Вт"), ("WED", "Ср"), ("THU", "Чт"), ("FRI", "Пт"), ("SAT", "Сб"), ("SUN", "Вс"),
];

#[derive(Clone)]
pub struct Settings {
    pub selected: Vec<bool>,
    pub auto_mode: AutoMode,
    pub hour: u32,
    pub minute: u32,
    pub day: usize,
    /// Автоочистка запускается, только если свободно меньше N ГБ (0 = всегда).
    pub min_free_gb: u32,
}

impl Settings {
    fn path() -> std::path::PathBuf {
        sys::data_dir().join("settings.ini")
    }

    pub fn load() -> Settings {
        let mut s = Settings {
            selected: CATEGORIES.iter().map(|c| c.default_on).collect(),
            auto_mode: AutoMode::Off,
            hour: 12,
            minute: 0,
            day: 0,
            min_free_gb: 0,
        };
        let Ok(text) = std::fs::read_to_string(Self::path()) else { return s };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if let Some(id) = k.strip_prefix("cat.") {
                if let Some(i) = CATEGORIES.iter().position(|c| c.id == id) {
                    s.selected[i] = v == "1";
                }
                continue;
            }
            match k {
                "auto.mode" => s.auto_mode = AutoMode::from_key(v),
                "auto.hour" => s.hour = v.parse().unwrap_or(12).min(23),
                "auto.minute" => s.minute = v.parse().unwrap_or(0).min(59),
                "auto.day" => s.day = v.parse().unwrap_or(0).min(6),
                "auto.min_free_gb" => s.min_free_gb = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let mut out = String::new();
        for (i, c) in CATEGORIES.iter().enumerate() {
            out += &format!("cat.{}={}\n", c.id, if self.selected[i] { 1 } else { 0 });
        }
        out += &format!("auto.mode={}\n", self.auto_mode.key());
        out += &format!("auto.hour={}\n", self.hour);
        out += &format!("auto.minute={}\n", self.minute);
        out += &format!("auto.day={}\n", self.day);
        out += &format!("auto.min_free_gb={}\n", self.min_free_gb);
        let _ = std::fs::write(Self::path(), out);
    }

    /// Создать/удалить задачу планировщика под текущий режим.
    pub fn apply_task(&self) -> bool {
        let time = format!("{:02}:{:02}", self.hour, self.minute);
        match self.auto_mode {
            AutoMode::Off => {
                if sys::task_exists() {
                    sys::delete_task()
                } else {
                    true
                }
            }
            AutoMode::Logon => sys::create_task("ONLOGON", &time, ""),
            AutoMode::Hourly => sys::create_task("HOURLY", &time, ""),
            AutoMode::Daily => sys::create_task("DAILY", &time, ""),
            AutoMode::Weekly => sys::create_task("WEEKLY", &time, DAYS[self.day].0),
        }
    }
}

// ---------- журнал ----------

fn log_path() -> std::path::PathBuf {
    sys::data_dir().join("history.log")
}

pub fn log_append(line: &str) {
    use std::io::Write;
    let path = log_path();
    // ограничиваем журнал последними 300 строками
    if let Ok(text) = std::fs::read_to_string(&path) {
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() > 300 {
            let keep = lines[lines.len() - 250..].join("\n") + "\n";
            let _ = std::fs::write(&path, keep);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

pub fn log_read() -> Vec<String> {
    std::fs::read_to_string(log_path())
        .map(|t| t.lines().rev().map(|s| s.to_string()).collect())
        .unwrap_or_default()
}
