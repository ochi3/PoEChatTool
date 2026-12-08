use crate::config::Config;
use crossbeam_channel::{Receiver, bounded};
use regex::Regex;
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    thread,
};

#[derive(Default)]
pub struct Detection {
    pub logs: [Vec<PathBuf>; 2],
}
impl Detection {
    pub fn fill_empty(&self, config: &mut Config) -> usize {
        let mut count = 0;
        for (index, key) in ["log_file_path", "log_file_path2"].iter().enumerate() {
            if config.text(key).trim().is_empty()
                && let Some(path) = self.logs[index].first()
            {
                config.set(key, path.to_string_lossy().into_owned());
                count += 1;
            }
        }
        count
    }
}

pub fn start(ctx: eframe::egui::Context) -> Receiver<Detection> {
    let (tx, rx) = bounded(1);
    thread::spawn(move || {
        let _ = tx.send(detect());
        ctx.request_repaint();
    });
    rx
}

pub fn detect() -> Detection {
    let mut steam = Vec::new();
    use windows::{
        Win32::System::Registry::*,
        core::{PCWSTR, w},
    };
    for (hive, key, value) in [
        (
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam"),
            w!("SteamPath"),
        ),
        (
            HKEY_LOCAL_MACHINE,
            w!("Software\\WOW6432Node\\Valve\\Steam"),
            w!("InstallPath"),
        ),
        (
            HKEY_LOCAL_MACHINE,
            w!("Software\\Valve\\Steam"),
            w!("InstallPath"),
        ),
    ] {
        let mut buffer = [0u16; 32768];
        let mut size = (buffer.len() * 2) as u32;
        let result = unsafe {
            RegGetValueW(
                hive,
                key,
                value,
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if result.is_ok() {
            let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
            steam.push(PathBuf::from(String::from_utf16_lossy(&buffer[..len])));
        }
    }
    let mut installs = Vec::new();
    for key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = std::env::var_os(key) {
            let root = PathBuf::from(root);
            steam.push(root.join("Steam"));
            for game in ["Path of Exile", "Path of Exile 2"] {
                installs.push(root.join("Grinding Gear Games").join(game));
            }
        }
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let drives = unsafe { GetLogicalDrives() };
    for index in 0..26 {
        if drives & (1 << index) == 0 {
            continue;
        }
        let root = format!("{}:\\", char::from(b'A' + index));
        let wide: Vec<_> = root.encode_utf16().chain(Some(0)).collect();
        if unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr()).0) } != 3 {
            continue;
        }
        let root = PathBuf::from(root);
        for folder in [
            "Steam",
            "SteamLibrary",
            "Games/Steam",
            "Program Files (x86)/Steam",
        ] {
            steam.push(root.join(folder));
        }
        for base in [
            "",
            "Games",
            "Grinding Gear Games",
            "Games/Grinding Gear Games",
        ] {
            for game in ["Path of Exile", "Path of Exile 2"] {
                installs.push(root.join(base).join(game));
            }
        }
    }
    collect(steam, installs, running_games())
}

fn small_text(path: &Path) -> Option<String> {
    // 設定ファイルだけを読み、巨大なログやドライブ全体は走査しない。
    let file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > 2 * 1024 * 1024 {
        return None;
    }
    let mut text = String::new();
    file.take(2 * 1024 * 1024).read_to_string(&mut text).ok()?;
    Some(text)
}

fn values(text: &str, key: &str) -> Vec<String> {
    let regex = Regex::new(r#""([^"\\]*(?:\\.[^"\\]*)*)"\s+"([^"\\]*(?:\\.[^"\\]*)*)""#).unwrap();
    regex
        .captures_iter(text)
        .filter(|m| {
            m[1].eq_ignore_ascii_case(key) || (key == "path" && m[1].parse::<u32>().is_ok())
        })
        .map(|m| m[2].replace("\\\\", "\\").replace("\\\"", "\""))
        .collect()
}

fn unique(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|p| seen.insert(p.to_string_lossy().replace('/', "\\").to_lowercase()))
        .collect()
}

fn collect(steam: Vec<PathBuf>, installs: Vec<PathBuf>, running: Vec<PathBuf>) -> Detection {
    let mut candidates: [Vec<(bool, PathBuf)>; 2] = Default::default();
    for install in running {
        add_install(&mut candidates, install, true);
    }
    for install in installs {
        add_install(&mut candidates, install, false);
    }
    let mut libraries = unique(steam);
    for root in libraries.clone() {
        if let Some(text) = small_text(&root.join("steamapps/libraryfolders.vdf")) {
            libraries.extend(
                values(&text, "path")
                    .into_iter()
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute()),
            );
        }
    }
    for library in unique(libraries) {
        for (index, app, game) in [
            (0, "238960", "Path of Exile"),
            (1, "2694490", "Path of Exile 2"),
        ] {
            let mut folders = vec![game.to_owned()];
            if let Some(text) =
                small_text(&library.join(format!("steamapps/appmanifest_{app}.acf")))
            {
                folders.extend(values(&text, "installdir"));
            }
            for folder in folders {
                let log = library
                    .join("steamapps/common")
                    .join(folder)
                    .join("logs/Client.txt");
                if log.is_file() {
                    candidates[index].push((false, log));
                }
            }
        }
    }
    let mut result = Detection::default();
    for (index, list) in candidates.iter_mut().enumerate() {
        // 起動中のクライアントを優先し、それ以外は更新が新しいログを選ぶ。
        list.sort_by_key(|(active, path)| {
            (
                std::cmp::Reverse(*active),
                std::cmp::Reverse(fs::metadata(path).ok().and_then(|m| m.modified().ok())),
            )
        });
        result.logs[index] = unique(list.drain(..).map(|(_, p)| p).collect());
    }
    result
}

fn add_install(candidates: &mut [Vec<(bool, PathBuf)>; 2], install: PathBuf, active: bool) {
    let index = usize::from(
        install.to_string_lossy().to_lowercase().contains("exile 2")
            || install.to_string_lossy().to_lowercase().contains("exile2"),
    );
    let log = install.join("logs/Client.txt");
    if log.is_file() {
        candidates[index].push((active, log));
    }
}

fn running_games() -> Vec<PathBuf> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32EnumProcesses(ids: *mut u32, size: u32, needed: *mut u32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, id: u32) -> *mut c_void;
        fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: u32,
            path: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    let mut result = Vec::new();
    let mut ids = [0u32; 4096];
    let mut needed = 0;
    if unsafe {
        K32EnumProcesses(
            ids.as_mut_ptr(),
            std::mem::size_of_val(&ids) as u32,
            &mut needed,
        )
    } == 0
    {
        return result;
    }
    for id in ids
        .iter()
        .take((needed as usize / 4).min(ids.len()))
        .filter(|id| **id != 0)
    {
        unsafe {
            let handle = OpenProcess(0x1000, 0, *id);
            if handle.is_null() {
                continue;
            }
            let mut buffer = [0u16; 32768];
            let mut len = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) != 0;
            CloseHandle(handle);
            if !ok {
                continue;
            }
            let path = PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize]));
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if name.starts_with("pathofexile")
                && name.ends_with(".exe")
                && let Some(parent) = path.parent()
            {
                result.push(parent.to_path_buf());
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_modern_and_legacy_steam_library_paths() {
        let vdf = r#""libraryfolders" { "0" { "path" "C:\\Steam" } "1" "D:\\SteamLibrary" }"#;
        assert_eq!(values(vdf, "path"), vec![r"C:\Steam", r"D:\SteamLibrary"]);
    }
    #[test]
    fn detects_both_games_from_custom_steam_library_and_preserves_settings() {
        let root = std::env::temp_dir().join(format!("poechat-detect-{}", std::process::id()));
        let steam = root.join("Steam");
        let library = root.join("CustomLibrary");
        fs::create_dir_all(steam.join("steamapps")).unwrap();
        fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!(
                r#""0" {{ "path" "{}" }}"#,
                library.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        for (app, folder) in [("238960", "CustomPoE"), ("2694490", "Path of Exile 2")] {
            let game = library.join("steamapps/common").join(folder);
            fs::create_dir_all(game.join("logs")).unwrap();
            fs::write(game.join("logs/Client.txt"), b"log").unwrap();
            fs::write(
                library.join(format!("steamapps/appmanifest_{app}.acf")),
                format!(r#""installdir" "{folder}""#),
            )
            .unwrap();
        }
        let result = collect(vec![steam], vec![], vec![]);
        assert_eq!(result.logs[0].len(), 1);
        assert_eq!(result.logs[1].len(), 1);
        let mut config = Config::default();
        config.set("log_file_path", "keep-existing");
        assert_eq!(result.fill_empty(&mut config), 1);
        assert_eq!(config.text("log_file_path"), "keep-existing");
        assert!(config.text("log_file_path2").ends_with("Client.txt"));
        fs::remove_dir_all(root).unwrap();
    }
}
