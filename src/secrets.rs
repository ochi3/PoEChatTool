use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::*,
    },
    core::PCWSTR,
};

pub const KEYS: [&str; 3] = [
    "deepl_api_key",
    "google_cloud_api_key",
    "Webhook_webhook_url",
];
pub const STORE_KEY: &str = "protected_secret_file";
static SERIAL: AtomicU64 = AtomicU64::new(0);

fn nonce() -> String {
    format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )
}
pub fn extract(config: &Value) -> Value {
    let mut result = json!({});
    for key in KEYS {
        result[key] = config[key].as_str().unwrap_or("").into();
    }
    result
}
fn store_path(config_path: &Path, name: &str) -> Result<PathBuf, String> {
    if !name.starts_with(".poechat-secrets-")
        || !name.ends_with(".dat")
        || name.contains(['/', '\\', ':'])
        || name.contains("..")
    {
        return Err("秘密情報ファイルの参照が不正です".into());
    }
    Ok(config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(name))
}
pub fn restore(config: &mut Value, path: &Path) -> Result<(), String> {
    let Some(name) = config.get(STORE_KEY).and_then(Value::as_str) else {
        return Ok(());
    };
    let file = store_path(path, name)?;
    let data = fs::read(file).map_err(|_| {
        "保護された秘密情報を読めません。元の設定フォルダーを確認してください".to_string()
    })?;
    if data.len() > 1024 * 1024 {
        return Err("秘密情報ファイルのサイズが不正です".into());
    }
    let mut bytes = crypt(&data, false)?;
    let result: Result<Value, _> = serde_json::from_slice(&bytes);
    bytes.fill(0);
    let secrets = result.map_err(|_| "秘密情報の形式が不正です".to_string())?;
    for key in KEYS {
        config[key] = secrets[key]
            .as_str()
            .ok_or("秘密情報の形式が不正です")?
            .into();
    }
    Ok(())
}

pub fn prepare(config: &Value, path: &Path, reusable: Option<&Value>) -> Result<Value, String> {
    let secrets = extract(config);
    let mut public = config.clone();
    for key in KEYS {
        public
            .as_object_mut()
            .ok_or("設定形式が不正です")?
            .remove(key);
    }
    public.as_object_mut().unwrap().remove(STORE_KEY);
    if KEYS.iter().all(|key| secrets[key].as_str() == Some("")) {
        return Ok(public);
    }
    for candidate in [Some(config), reusable].into_iter().flatten() {
        if let Some(name) = candidate.get(STORE_KEY).and_then(Value::as_str) {
            let mut check = candidate.clone();
            if restore(&mut check, path).is_ok() && extract(&check) == secrets {
                public[STORE_KEY] = name.into();
                return Ok(public);
            }
        }
    }
    let mut bytes =
        serde_json::to_vec(&secrets).map_err(|_| "秘密情報を保存できません".to_string())?;
    let encrypted = crypt(&bytes, true);
    bytes.fill(0);
    let encrypted = encrypted?;
    let name = format!(".poechat-secrets-{}.dat", nonce());
    let file = store_path(path, &name)?;
    let mut handle = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .map_err(|e| format!("秘密情報を保存できません: {e}"))?;
    if let Err(e) = handle
        .write_all(&encrypted)
        .and_then(|()| handle.sync_all())
    {
        drop(handle);
        let _ = fs::remove_file(&file);
        return Err(format!("秘密情報を保存できません: {e}"));
    }
    public[STORE_KEY] = name.into();
    Ok(public)
}

fn crypt(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| "秘密情報が大きすぎます")?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let result = unsafe {
        if protect {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    result.map_err(|_| {
        if protect {
            "Windowsで秘密情報を保護できませんでした".to_string()
        } else {
            "秘密情報を復号できません。このWindowsユーザーでAPIキーを再設定してください".to_string()
        }
    })?;
    if output.pbData.is_null() {
        return Err("Windowsの保護処理が空の結果を返しました".into());
    }
    unsafe {
        let buffer = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = buffer.to_vec();
        buffer.fill(0);
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let temp = path.with_extension(format!("tmp-{}", nonce()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        let from: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
