//! Rust-side (tray and notch menu) strings.

pub fn resolve_auto() -> &'static str {
    unsafe {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;
        let mut buf = [0u16; 85];
        let n = GetUserDefaultLocaleName(&mut buf);
        if n > 0 {
            let name = String::from_utf16_lossy(&buf[..(n as usize - 1)]).to_lowercase();
            if let Some(lang) = language_from_windows_locale(&name) {
                return lang;
            }
        }
    }
    "en"
}

/// Map a Windows locale name onto a language code this app ships.
fn language_from_windows_locale(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    if name.starts_with("zh-tw")
        || name.starts_with("zh-hant")
        || name.starts_with("zh-hk")
        || name.starts_with("zh-mo")
    {
        return Some("zh-Hant");
    }
    if name.starts_with("zh-cn")
        || name.starts_with("zh-hans")
        || name.starts_with("zh-sg")
        || name.starts_with("zh")
    {
        return Some("zh");
    }
    if name.starts_with("ja") {
        return Some("ja");
    }
    if name.starts_with("ko") {
        return Some("ko");
    }
    if name.starts_with("pt-br") {
        return Some("pt-BR");
    }
    if name.starts_with("ru") {
        return Some("ru");
    }
    if name.starts_with("uk") {
        return Some("uk");
    }
    if name.starts_with("es") {
        return Some("es");
    }
    if name.starts_with("fr") {
        return Some("fr");
    }
    None
}

pub fn tr(lang: &str, key: &str) -> &'static str {
    match (lang, key) {
        ("pt-BR", "settings") => "Configurações…",
        ("es", "settings") => "Ajustes…",
        ("zh", "settings") => "设置…",
        ("zh-Hant", "settings") => "設定…",
        ("ja", "settings") => "設定…",
        ("ko", "settings") => "설정…",
        ("ru", "settings") => "Настройки…",
        ("uk", "settings") => "Налаштування…",
        ("fr", "settings") => "Réglages…",
        (_, "settings") => "Settings…",
        ("pt-BR", "quit_app") => "Sair do PerfNotch",
        ("es", "quit_app") => "Salir de PerfNotch",
        ("zh", "quit_app") => "退出 PerfNotch",
        ("zh-Hant", "quit_app") => "結束 PerfNotch",
        ("ja", "quit_app") => "PerfNotch を終了",
        ("ko", "quit_app") => "PerfNotch 종료",
        ("ru", "quit_app") => "Выйти из PerfNotch",
        ("uk", "quit_app") => "Вийти з PerfNotch",
        ("fr", "quit_app") => "Quitter",
        (_, "quit_app") => "Quit PerfNotch",
        (_, _) => "",
    }
}

#[cfg(test)]
mod tests {
    use super::{language_from_windows_locale, tr};

    #[test]
    fn locales_map_to_shipped_languages() {
        assert_eq!(language_from_windows_locale("pt-br"), Some("pt-BR"));
        assert_eq!(language_from_windows_locale("zh-tw"), Some("zh-Hant"));
        assert_eq!(language_from_windows_locale("zh-cn"), Some("zh"));
        assert_eq!(language_from_windows_locale("es-mx"), Some("es"));
        assert_eq!(language_from_windows_locale("en-us"), None);
        assert_eq!(language_from_windows_locale("fr-fr"), Some("fr"));
    }

    #[test]
    fn every_language_has_the_tray_labels() {
        for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
            assert!(!tr(lang, "settings").is_empty(), "{lang} settings");
            assert!(!tr(lang, "quit_app").is_empty(), "{lang} quit");
        }
    }
}
