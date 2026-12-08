use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const TYPES: [&str; 5] = [
    "グローバル",
    "パーティー",
    "トレード",
    "ウィスパー",
    "ギルド",
];

#[derive(Clone)]
pub struct Config(pub Value);

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut safe = self.0.clone();
        for key in crate::secrets::KEYS {
            if safe.get(key).is_some() {
                safe[key] = "[保護済み]".into();
            }
        }
        f.debug_tuple("Config").field(&safe).finish()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self(json!({
            "log_file_path":"", "log_file_path2":"", "monitoring_enabled":true,
            "enable_tts":true, "auto_scroll":true, "tts_engine":"pyttsx3",
            "voicevox_url":"http://127.0.0.1:50021", "voicevox_character":"ずんだもん",
            "voicevox_style":"ノーマル", "tts_mode":"queue", "tts_rate":175,
            "tts_volume":0.5, "voicevox_speed_scale":1.25, "voicevox_volume_scale":1.005,
            "auto_start_voicevox":false, "start_voicevox_on_launch":false, "voicevox_path":"", "font_size":16,
            "font_family":"Meiryo UI", "theme_mode":"dark", "max_log_messages":100,
            "show_timestamp":true, "show_chat_type":false, "show_translation_buttons":true,"check_for_updates":true,
            "translation_service":"google", "target_language":"ja", "source_language":"auto",
            "deepl_api_key":"", "google_cloud_api_key":"", "enable_Webhook":false,
            "Webhook_webhook_url":"", "Webhook_message_format":"[{type}] {username}: {message}",
            "ng_words":[], "ng_word_display_filter":true, "ng_word_tts_filter":true,
            "spam_space_threshold":7, "spam_space_filter":false,
            "chat_filter":{"グローバル":true,"パーティー":true,"トレード":true,"ウィスパー":true,"ギルド":true},
            "chat_tts_filter":{"グローバル":true,"パーティー":true,"トレード":true,"ウィスパー":true,"ギルド":true},
            "chat_colors":{"グローバル":"#FF6666","パーティー":"#58A6FF","トレード":"#FFB454","ウィスパー":"#E3B3F0","ギルド":"#8BD5A3"}
        }))
    }
}

impl Config {
    pub fn text(&self, key: &str) -> &str {
        self.0[key].as_str().unwrap_or("")
    }
    pub fn flag(&self, key: &str) -> bool {
        self.0[key].as_bool().unwrap_or(false)
    }
    pub fn number(&self, key: &str) -> f64 {
        self.0[key].as_f64().unwrap_or(0.0)
    }
    pub fn limit(&self) -> usize {
        (self.number("max_log_messages") as usize).clamp(1, 10_000)
    }
    pub fn allowed(&self, key: &str, kind: &str) -> bool {
        self.0[key][kind].as_bool().unwrap_or(true)
    }
    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0[key] = value.into();
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let bytes = bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes);
        let source: Value =
            serde_json::from_slice(bytes).map_err(|e| format!("設定JSONを読めません: {e}"))?;
        if !source.is_object() {
            return Err("設定のルートはオブジェクトである必要があります".into());
        }
        let mut result = Self::default();
        merge(&mut result.0, source);
        result.set("max_log_messages", result.limit());
        result.set("font_size", result.number("font_size").clamp(10.0, 30.0));
        if let Some(words) = result.0["ng_words"].as_array_mut() {
            words.retain(|w| w.is_object() && w["word"].is_string());
        }
        Ok(result)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let mut config = Self::load_public(path)?;
        crate::secrets::restore(&mut config.0, path)?;
        Ok(config)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let previous = if path.exists() {
            Some(Self::load_public(path)?)
        } else {
            None
        };
        let public = crate::secrets::prepare(&self.0, path, previous.as_ref().map(|c| &c.0))?;
        if let Some(previous) = previous {
            let backup = if previous.0.get(crate::secrets::STORE_KEY).is_some()
                && crate::secrets::KEYS
                    .iter()
                    .all(|key| previous.text(key).is_empty())
            {
                let mut raw = previous.0;
                for key in crate::secrets::KEYS {
                    raw.as_object_mut().unwrap().remove(key);
                }
                raw
            } else {
                crate::secrets::prepare(&previous.0, path, Some(&public))?
            };
            crate::secrets::atomic_write(
                &path.with_extension("json.bak"),
                &serde_json::to_vec_pretty(&backup).map_err(|e| e.to_string())?,
            )?;
        }
        crate::secrets::atomic_write(
            path,
            &serde_json::to_vec_pretty(&public).map_err(|e| e.to_string())?,
        )
    }

    pub fn load_public(path: &Path) -> Result<Self, String> {
        Self::parse(&fs::read(path).map_err(|e| format!("設定を読めません: {e}"))?)
    }
    pub fn clear_secrets(&mut self) {
        self.0
            .as_object_mut()
            .unwrap()
            .remove(crate::secrets::STORE_KEY);
        for key in crate::secrets::KEYS {
            self.set(key, "");
        }
    }
    pub fn needs_protection(path: &Path) -> bool {
        [path.to_path_buf(), path.with_extension("json.bak")]
            .iter()
            .any(|path| {
                Self::load_public(path).is_ok_and(|c| {
                    crate::secrets::KEYS
                        .iter()
                        .any(|key| !c.text(key).is_empty())
                })
            })
    }
    pub fn blocked(&self, message: &str, mode: &str) -> bool {
        if !self.flag(&format!("ng_word_{mode}_filter")) {
            return false;
        }
        let lower = message.to_lowercase();
        self.0["ng_words"].as_array().is_some_and(|words| {
            words.iter().any(|word| {
                let needle = word["word"].as_str().unwrap_or("");
                !needle.is_empty()
                    && word[mode].as_bool().unwrap_or(false)
                    && lower.contains(&needle.to_lowercase())
            })
        })
    }
}

fn merge(target: &mut Value, source: Value) {
    if let (Some(t), Some(s)) = (target.as_object_mut(), source.as_object()) {
        for (key, value) in s {
            if let Some(existing) = t.get_mut(key) {
                if existing.is_object() && value.is_object() {
                    merge(existing, value.clone());
                } else if existing.is_null()
                    || std::mem::discriminant(existing) == std::mem::discriminant(value)
                {
                    *existing = value.clone();
                }
            } else {
                t.insert(key.clone(), value.clone());
            }
        }
    }
}

pub fn config_path() -> PathBuf {
    if let Some(path) = std::env::args_os()
        .skip_while(|arg| arg != "--config")
        .nth(1)
    {
        return path.into();
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        PathBuf::from(appdata)
            .join("PoEChatToolRust")
            .join("poe_chat_config.json")
    } else {
        PathBuf::from("poe_chat_config.json")
    }
}

pub fn legacy_config() -> Option<PathBuf> {
    let mut paths = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        paths.push(PathBuf::from(appdata).join("PoEChatTool/poe_chat_config.json"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        paths.push(parent.join("poe_chat_config.json"));
    }
    paths.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "poechat-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        dir
    }
    #[test]
    fn migrates_plaintext_and_backup_without_exposing_keys() {
        let dir = temp_dir("protected");
        let path = dir.join("settings.json");
        let mut c = Config::default();
        c.set("deepl_api_key", "fixture-deepl-secret-0123456789");
        c.set("google_cloud_api_key", "fixture-google-secret-0123456789");
        c.set(
            "Webhook_webhook_url",
            "https://example.invalid/fixture-webhook-0123456789",
        );
        c.0["chat_colors"]["ウィスパー"] = "#B16DB1".into();
        fs::write(&path, serde_json::to_vec(&c.0).unwrap()).unwrap();
        assert!(Config::needs_protection(&path));
        c.save(&path).unwrap();
        let loaded = Config::load(&path).unwrap();
        for key in crate::secrets::KEYS {
            assert_eq!(loaded.text(key), c.text(key));
        }
        assert_eq!(loaded.0["chat_colors"]["ウィスパー"], "#B16DB1");
        for file in [&path, &path.with_extension("json.bak")] {
            let text = fs::read_to_string(file).unwrap();
            assert!(!text.contains("fixture-deepl-secret"));
            assert!(!text.contains("fixture-google-secret"));
            assert!(!text.contains("fixture-webhook"));
            assert_eq!(
                Config::load(file).unwrap().text("deepl_api_key"),
                c.text("deepl_api_key")
            );
        }
        assert!(!Config::needs_protection(&path));
        let before = fs::read_dir(&dir).unwrap().count();
        loaded.save(&path).unwrap();
        loaded.save(&path).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), before);
        assert!(!format!("{loaded:?}").contains("fixture-deepl-secret"));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn changed_secrets_keep_previous_protected_backup() {
        let dir = temp_dir("secret-history");
        let path = dir.join("settings.json");
        let mut c = Config::default();
        c.set("deepl_api_key", "fixture-old-key-0123456789");
        c.save(&path).unwrap();
        c.set("deepl_api_key", "fixture-new-key-0123456789");
        c.save(&path).unwrap();
        assert_eq!(
            Config::load(&path).unwrap().text("deepl_api_key"),
            "fixture-new-key-0123456789"
        );
        assert_eq!(
            Config::load(&path.with_extension("json.bak"))
                .unwrap()
                .text("deepl_api_key"),
            "fixture-old-key-0123456789"
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn damaged_secret_store_requires_explicit_reset() {
        let dir = temp_dir("secret-damage");
        let path = dir.join("settings.json");
        let mut c = Config::default();
        c.set("log_file_path", "retain-log-path");
        c.set("deepl_api_key", "fixture-key-0123456789");
        c.save(&path).unwrap();
        let mut public = Config::load_public(&path).unwrap();
        let store = dir.join(public.text(crate::secrets::STORE_KEY));
        fs::write(store, b"broken").unwrap();
        assert!(Config::load(&path).is_err());
        public.clear_secrets();
        public.save(&path).unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.text("log_file_path"), "retain-log-path");
        assert_eq!(loaded.text("deepl_api_key"), "");
        public.set(crate::secrets::STORE_KEY, "../unexpected.dat");
        fs::write(&path, serde_json::to_vec(&public.0).unwrap()).unwrap();
        assert!(Config::load(&path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn failed_backup_keeps_active_config_intact() {
        let dir = temp_dir("backup-error");
        let path = dir.join("settings.json");
        let mut c = Config::default();
        c.set("source_language", "en");
        c.save(&path).unwrap();
        fs::create_dir(path.with_extension("json.bak")).unwrap();
        c.set("source_language", "ja");
        assert!(c.save(&path).is_err());
        assert_eq!(Config::load(&path).unwrap().text("source_language"), "en");
        assert!(
            !fs::read_dir(&dir).unwrap().any(|p| p
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("tmp-"))
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn imports_legacy_and_preserves_unknown_keys() {
        let cfg=Config::parse(br##"{"max_log_messages":0,"chat_filter":{"guild":false},"extra":"keep","tts_rate":"broken"}"##).unwrap();
        assert_eq!(cfg.limit(), 1);
        assert_eq!(cfg.text("extra"), "keep");
        assert!(cfg.allowed("chat_filter", "グローバル"));
        assert_eq!(cfg.number("tts_rate"), 175.0);
    }
    #[test]
    fn ng_filters_are_independent() {
        let mut c = Config::default();
        c.set(
            "ng_words",
            json!([{"word":"SPAM","display":true,"tts":false}]),
        );
        assert!(c.blocked("a spam message", "display"));
        assert!(!c.blocked("a spam message", "tts"));
        assert!(Config::parse(b"[]").is_err());
    }
    #[test]
    fn atomic_save_keeps_previous_config_backup() {
        let dir = std::env::temp_dir().join(format!("poechat-config-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let mut c = Config::default();
        c.set("source_language", "en");
        c.save(&path).unwrap();
        c.set("source_language", "ja");
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap().text("source_language"), "ja");
        assert_eq!(
            Config::load(&path.with_extension("json.bak"))
                .unwrap()
                .text("source_language"),
            "en"
        );
        fs::remove_file(&path).unwrap();
        fs::remove_file(path.with_extension("json.bak")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
