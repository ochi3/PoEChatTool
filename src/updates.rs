use reqwest::blocking::Client;
use semver::Version;
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

pub const RELEASES: &str = "https://github.com/ochi3/PoEChatTool/releases";
const API: &str = "https://api.github.com/repos/ochi3/PoEChatTool/releases?per_page=100";

#[derive(Clone, Debug)]
pub struct Update {
    pub version: String,
    pub url: String,
    pub notes: String,
}

pub fn check(client: &Client) -> Result<Option<Update>, String> {
    let response = client
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(8))
        .send()
        .map_err(|_| "更新情報に接続できませんでした".to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "更新情報を確認できません（HTTP {}）",
            response.status().as_u16()
        ));
    }
    let mut bytes = Vec::new();
    response
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "更新情報を読み取れません".to_string())?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("更新情報が大きすぎます".into());
    }
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "更新情報の形式が不正です".to_string())?;
    select(&value, env!("CARGO_PKG_VERSION"))
}

fn select(value: &Value, current: &str) -> Result<Option<Update>, String> {
    let current =
        Version::parse(current).map_err(|_| "現在のバージョンを確認できません".to_string())?;
    let releases = value.as_array().ok_or("更新情報の形式が不正です")?;
    let mut best: Option<(Version, Update)> = None;
    for release in releases {
        if release["draft"].as_bool().unwrap_or(false) {
            continue;
        }
        let Some(tag) = release["tag_name"].as_str() else {
            continue;
        };
        if tag.len() > 96 {
            continue;
        }
        let Ok(version) = Version::parse(tag.strip_prefix('v').unwrap_or(tag)) else {
            continue;
        };
        if !version.cmp_precedence(&current).is_gt()
            || (current.pre.is_empty()
                && (!version.pre.is_empty() || release["prerelease"].as_bool().unwrap_or(false)))
        {
            continue;
        }
        let Some(url) = release["html_url"]
            .as_str()
            .filter(|url| valid_release_url(url))
        else {
            continue;
        };
        let expected = format!("poechat-{version}-windows-x64.zip");
        // 旧Python版の汎用ZIPや、タグと版番号が異なる添付物を案内しない。
        if !release["assets"]
            .as_array()
            .is_some_and(|assets| assets.iter().any(|a| a["name"].as_str() == Some(&expected)))
        {
            continue;
        }
        if best
            .as_ref()
            .is_some_and(|(previous, _)| !previous.cmp_precedence(&version).is_lt())
        {
            continue;
        }
        let notes = release["body"]
            .as_str()
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .take(2400)
            .collect();
        best = Some((
            version.clone(),
            Update {
                version: version.to_string(),
                url: url.into(),
                notes,
            },
        ));
    }
    Ok(best.map(|(_, update)| update))
}

fn valid_release_url(value: &str) -> bool {
    if value.len() > 1024 {
        return false;
    }
    reqwest::Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("github.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().starts_with("/ochi3/PoEChatTool/releases/tag/")
    })
}

pub struct Tracker {
    path: PathBuf,
    pub previous: Option<String>,
    pub show_current_notes: bool,
    dismissed: Option<String>,
}
impl Tracker {
    pub fn open(config_path: &Path, current: &str) -> Self {
        let path = config_path.with_extension("state.json");
        let value = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .unwrap_or_else(|| json!({}));
        let old = value["last_opened_version"].as_str().unwrap_or("");
        let previous = match (Version::parse(old), Version::parse(current)) {
            (Ok(old), Ok(now)) if now.cmp_precedence(&old).is_gt() => Some(old.to_string()),
            _ => None,
        };
        let show_current_notes = previous.is_some() || (old.is_empty() && config_path.is_file());
        let tracker = Self {
            path,
            previous,
            show_current_notes,
            dismissed: value["dismissed_update"].as_str().map(str::to_owned),
        };
        tracker.save(current);
        tracker
    }
    fn save(&self, current: &str) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let result = (|| {
            if let Some(parent) = self.path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            crate::secrets::atomic_write(
                &self.path,
                &serde_json::to_vec_pretty(
                    &json!({"last_opened_version":current,"dismissed_update":self.dismissed}),
                )
                .map_err(|e| e.to_string())?,
            )
        })();
        // 通知履歴を保存できなくても、チャットや設定の使用は妨げない。
        let _: Result<(), String> = result;
    }
    pub fn should_notify(&self, version: &str) -> bool {
        self.dismissed.as_deref() != Some(version)
    }
    pub fn dismiss(&mut self, version: &str, current: &str) {
        self.dismissed = Some(version.into());
        self.save(current);
    }
    #[cfg(test)]
    pub fn detached() -> Self {
        Self {
            path: PathBuf::new(),
            previous: None,
            show_current_notes: false,
            dismissed: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn release(version: &str) -> Value {
        json!({"tag_name":format!("v{version}"),"html_url":format!("{RELEASES}/tag/v{version}"),"body":"変更内容","assets":[{"name":format!("poechat-{version}-windows-x64.zip")} ]})
    }
    #[test]
    fn only_compatible_assets_notify_and_highest_version_wins() {
        let mut old = release("1.0.4");
        old["assets"] = json!([{"name":"poechat.zip"}]);
        let list = json!([
            old,
            release("0.3.0-beta.11"),
            release("0.3.0-beta.3"),
            release("0.3.0-beta.9")
        ]);
        assert_eq!(
            select(&list, "0.3.0-beta.2").unwrap().unwrap().version,
            "0.3.0-beta.11"
        );
        assert!(
            select(&json!([release("0.3.0-beta.2")]), "0.3.0-beta.2")
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn stable_users_do_not_get_prereleases_or_untrusted_links() {
        let mut bad = release("3.0.0");
        bad["html_url"] =
            "https://github.com.example.invalid/ochi3/PoEChatTool/releases/tag/v3.0.0".into();
        let mut draft = release("4.0.0");
        draft["draft"] = true.into();
        let list = json!([bad, draft, release("2.0.0-beta.1"), release("1.1.0")]);
        assert_eq!(select(&list, "1.0.0").unwrap().unwrap().version, "1.1.0");
        assert!(select(&json!({}), "1.0.0").is_err());
        assert!(
            select(&json!([release("1.0.0+rebuilt")]), "1.0.0")
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn upgrade_notice_is_once_and_dismissal_is_remembered() {
        let root = std::env::temp_dir().join(format!(
            "poechat-updates-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("settings.json");
        assert!(Tracker::open(&path, "0.3.0-beta.1").previous.is_none());
        let mut tracker = Tracker::open(&path, "0.3.0-beta.2");
        assert_eq!(tracker.previous.as_deref(), Some("0.3.0-beta.1"));
        tracker.dismiss("0.3.0-beta.3", "0.3.0-beta.2");
        let tracker = Tracker::open(&path, "0.3.0-beta.2");
        assert!(tracker.previous.is_none());
        assert!(!tracker.should_notify("0.3.0-beta.3"));
        assert!(tracker.should_notify("0.3.0-beta.4"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn existing_install_gets_current_notes_when_notification_history_is_new() {
        let root = std::env::temp_dir().join(format!(
            "poechat-updates-bootstrap-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("settings.json");
        fs::write(&path, b"{}").unwrap();
        let first = Tracker::open(&path, "0.3.0-beta.3");
        assert!(first.show_current_notes);
        assert!(first.previous.is_none());
        assert!(!Tracker::open(&path, "0.3.0-beta.3").show_current_notes);
        fs::remove_dir_all(root).unwrap();
    }
}
