use crate::{
    config::Config,
    monitor::{Chat, Event},
};
use crossbeam_channel::{Receiver, Sender, bounded};
use reqwest::blocking::{Client, Response};
use serde_json::{Value, json};
use std::{
    io::Read,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

#[derive(Clone)]
struct SpeechJob {
    text: String,
    config: Arc<Config>,
}
struct TranslateJob {
    id: u64,
    text: String,
    config: Arc<Config>,
}
struct WebhookJob {
    chat: Chat,
    config: Arc<Config>,
}

enum Request {
    Translate(TranslateJob),
    Speakers(String),
    Updates(bool),
}

pub struct Services {
    speech: Sender<SpeechJob>,
    speech_pending: Receiver<SpeechJob>,
    translate: Sender<Request>,
    webhook: Sender<WebhookJob>,
    stop: Arc<AtomicBool>,
    pub dropped: Arc<AtomicUsize>,
    engine: Arc<Mutex<Option<std::process::Child>>>,
}

impl Services {
    pub fn new(
        events: Sender<Event>,
        ctx: eframe::egui::Context,
        startup: Option<Arc<Config>>,
    ) -> Result<Self, String> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("PoEChatTool/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let engine = Arc::new(Mutex::new(None::<std::process::Child>));
        let (speech, speech_rx) = bounded::<SpeechJob>(32);
        let speech_pending = speech_rx.clone();
        let (translate, translate_rx) = bounded::<Request>(16);
        let (webhook, webhook_rx) = bounded::<WebhookJob>(32);
        {
            let client = client.clone();
            let events = events.clone();
            let ctx = ctx.clone();
            let stop = stop.clone();
            let engine = engine.clone();
            thread::spawn(move || {
                let mut audio = Audio::new();
                let mut speaker_cache = None;
                if let Some(config) = startup
                    && let Err(e) = ensure_voicevox(&client, &config, &engine, &stop)
                {
                    status(&events, &ctx, e);
                }
                while !stop.load(Ordering::Relaxed) {
                    let Ok(job) = speech_rx.recv_timeout(Duration::from_millis(200)) else {
                        continue;
                    };
                    let result = if job.config.text("tts_engine") == "voicevox" {
                        if (job.config.flag("auto_start_voicevox")
                            || job.config.flag("start_voicevox_on_launch"))
                            && let Err(e) = ensure_voicevox(&client, &job.config, &engine, &stop)
                        {
                            status(&events, &ctx, e);
                        }
                        match voicevox(&client, &job.text, &job.config, &mut speaker_cache) {
                            Ok(wav) => audio.wav(&wav),
                            Err(e) => {
                                status(&events, &ctx, format!("{e}。Windows音声で読み上げます"));
                                audio.speak(&job.text, &job.config, &stop)
                            }
                        }
                    } else {
                        audio.speak(&job.text, &job.config, &stop)
                    };
                    if let Err(e) = result {
                        status(&events, &ctx, e);
                    }
                }
                if let Some(mut child) = engine.lock().unwrap().take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            });
        }
        {
            let client = client.clone();
            let events = events.clone();
            let ctx = ctx.clone();
            let stop = stop.clone();
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Ok(request) = translate_rx.recv_timeout(Duration::from_millis(200)) {
                        let mut event = match request {
                            Request::Updates(manual) => {
                                Event::Updates(crate::updates::check(&client), manual)
                            }
                            Request::Translate(job) => Event::Translation(
                                job.id,
                                translate_text(&client, &job.text, &job.config),
                            ),
                            Request::Speakers(url) => {
                                let result = json_response(
                                    client
                                        .get(format!("{}/speakers", url.trim_end_matches('/')))
                                        .timeout(Duration::from_secs(4))
                                        .send(),
                                )
                                .and_then(|value| crate::speakers::parse(&value));
                                Event::Speakers(url, result)
                            }
                        };
                        // 結果を破棄すると「翻訳中」の表示が残るため、停止可能な待機で届ける。
                        loop {
                            match events.send_timeout(event, Duration::from_millis(100)) {
                                Ok(()) => {
                                    ctx.request_repaint();
                                    break;
                                }
                                Err(crossbeam_channel::SendTimeoutError::Timeout(e)) => {
                                    event = e;
                                    if stop.load(Ordering::Relaxed) {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                    }
                }
            });
        }
        {
            let stop = stop.clone();
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Ok(job) = webhook_rx.recv_timeout(Duration::from_millis(200))
                        && let Err(e) = send_webhook(&client, &job.chat, &job.config)
                    {
                        status(&events, &ctx, e);
                    }
                }
            });
        }
        Ok(Self {
            speech,
            speech_pending,
            translate,
            webhook,
            stop,
            dropped: Arc::new(AtomicUsize::new(0)),
            engine,
        })
    }
    pub fn on_chat(&self, chat: &Chat, config: &Arc<Config>) {
        if config.flag("enable_tts")
            && config.allowed("chat_tts_filter", &chat.kind)
            && !config.blocked(&chat.message, "tts")
        {
            if config.text("tts_mode") == "skip" {
                while self.speech_pending.try_recv().is_ok() {}
            }
            if self
                .speech
                .try_send(SpeechJob {
                    text: chat.message.clone(),
                    config: config.clone(),
                })
                .is_err()
            {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
        if config.flag("enable_Webhook")
            && !config.text("Webhook_webhook_url").is_empty()
            && self
                .webhook
                .try_send(WebhookJob {
                    chat: chat.clone(),
                    config: config.clone(),
                })
                .is_err()
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn translate(&self, id: u64, text: String, config: &Arc<Config>) -> bool {
        self.translate
            .try_send(Request::Translate(TranslateJob {
                id,
                text,
                config: config.clone(),
            }))
            .is_ok()
    }
    pub fn clear_speech(&self) {
        while self.speech_pending.try_recv().is_ok() {}
    }
    pub fn speakers(&self, url: String) -> bool {
        self.translate.try_send(Request::Speakers(url)).is_ok()
    }
    pub fn check_updates(&self, manual: bool) -> bool {
        self.translate.try_send(Request::Updates(manual)).is_ok()
    }
    pub fn test_speech(&self, c: &Config) -> bool {
        self.speech
            .try_send(SpeechJob {
                text: "読み上げのテストです".into(),
                config: Arc::new(c.clone()),
            })
            .is_ok()
    }
}
impl Drop for Services {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mut child) = self.engine.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn ensure_voicevox(
    client: &Client,
    config: &Config,
    engine: &Mutex<Option<std::process::Child>>,
    stop: &AtomicBool,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let url = format!(
        "{}/version",
        config.text("voicevox_url").trim_end_matches('/')
    );
    let ready = || {
        client
            .get(&url)
            .timeout(Duration::from_millis(500))
            .send()
            .is_ok_and(|r| r.status().is_success())
    };
    if stop.load(Ordering::Relaxed) || ready() {
        return Ok(());
    }
    let path = std::path::Path::new(config.text("voicevox_path"));
    if !path.is_file() {
        return Err(
            "VOICEVOXの実行ファイルを設定してください（VOICEVOX/vv-engine/run.exe）".into(),
        );
    }
    let path = path
        .canonicalize()
        .map_err(|_| "VOICEVOXの実行ファイルを確認できません")?;
    {
        let mut owned = engine.lock().unwrap();
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(child) = owned.as_mut()
            && child
                .try_wait()
                .map_err(|_| "VOICEVOXの起動状態を確認できません")?
                .is_some()
        {
            *owned = None;
        }
        if owned.is_none() {
            let child = std::process::Command::new(&path)
                .current_dir(
                    path.parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(std::path::Path::new(".")),
                )
                .creation_flags(0x08000000)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|_| "VOICEVOXを起動できません。実行ファイルのパスを確認してください")?;
            *owned = Some(child);
        }
    }
    // 起動待ちは音声ワーカー内で行い、画面の操作を止めない。
    for _ in 0..100 {
        if stop.load(Ordering::Relaxed) || ready() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err("VOICEVOXの起動を待っています。接続URLとエンジンの状態を確認してください".into())
}
fn status(events: &Sender<Event>, ctx: &eframe::egui::Context, text: String) {
    let _ = events.try_send(Event::Status(text));
    ctx.request_repaint();
}

fn body(response: Response) -> Result<Vec<u8>, String> {
    let response = response
        .error_for_status()
        .map_err(|e| format!("通信エラー: {}", e.without_url()))?;
    let mut bytes = Vec::new();
    response
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "応答を読み取れません".to_string())?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("サービスの応答が大きすぎます".into());
    }
    Ok(bytes)
}
fn json_response(response: Result<Response, reqwest::Error>) -> Result<Value, String> {
    let response = response.map_err(|e| {
        let error = e.without_url();
        #[cfg(test)]
        eprintln!("模擬通信の診断: {error:?}");
        format!("接続エラー: {error}")
    })?;
    serde_json::from_slice(&body(response)?).map_err(|_| "サービスの応答形式が不正です".into())
}

fn translate_text(client: &Client, text: &str, c: &Config) -> Result<String, String> {
    let source = c.text("source_language");
    let target = c.text("target_language");
    match c.text("translation_service") {
        "google" => {
            let value = json_response(
                client
                    .get("https://translate.googleapis.com/translate_a/single")
                    .query(&[
                        ("client", "gtx"),
                        ("sl", source),
                        ("tl", target),
                        ("dt", "t"),
                        ("q", text),
                    ])
                    .send(),
            )?;
            let parts = value[0]
                .as_array()
                .ok_or("Google翻訳の応答形式が変わりました")?;
            let translation: String = parts.iter().filter_map(|part| part[0].as_str()).collect();
            if translation.is_empty() {
                Err("翻訳結果が空です".into())
            } else {
                Ok(translation)
            }
        }
        "google_cloud" => {
            if c.text("google_cloud_api_key").is_empty() {
                return Err("Google Cloud APIキーを設定してください".into());
            }
            let mut data = json!({"q":text,"target":target,"format":"text"});
            if source != "auto" {
                data["source"] = source.into();
            }
            let value = json_response(
                client
                    .post("https://translation.googleapis.com/language/translate/v2")
                    .query(&[("key", c.text("google_cloud_api_key"))])
                    .json(&data)
                    .send(),
            )?;
            value["data"]["translations"][0]["translatedText"]
                .as_str()
                .map(|s| html_escape::decode_html_entities(s).into_owned())
                .ok_or("翻訳結果がありません".into())
        }
        "deepl" => {
            let key = c.text("deepl_api_key");
            if key.is_empty() {
                return Err("DeepL APIキーを設定してください".into());
            }
            let endpoint = if key.ends_with(":fx") {
                "https://api-free.deepl.com/v2/translate"
            } else {
                "https://api.deepl.com/v2/translate"
            };
            let mut data = json!({"text":[text],"target_lang":target.to_uppercase()});
            if source != "auto" {
                data["source_lang"] = source.to_uppercase().into();
            }
            let value = json_response(
                client
                    .post(endpoint)
                    .header("Authorization", format!("DeepL-Auth-Key {key}"))
                    .json(&data)
                    .send(),
            )?;
            value["translations"][0]["text"]
                .as_str()
                .map(str::to_owned)
                .ok_or("翻訳結果がありません".into())
        }
        _ => Err("未対応の翻訳サービスです".into()),
    }
}

fn webhook_message(chat: &Chat, c: &Config) -> String {
    // 挿入した本文中の {username} などを再展開しない。
    let template = c.text("Webhook_message_format");
    let mut output = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        output.push_str(&rest[..start]);
        let after = &rest[start..];
        if let Some(end) = after.find('}') {
            let token = &after[..=end];
            let time = chat.timestamp.get(11..16).unwrap_or(&chat.timestamp);
            output.push_str(match token {
                "{timestamp}" => time,
                "{type}" => &chat.kind,
                "{username}" => &chat.user,
                "{message}" => &chat.message,
                "{source}" => &chat.source,
                _ => token,
            });
            rest = &after[end + 1..];
        } else {
            output.push_str(after);
            return output;
        }
    }
    output.push_str(rest);
    output
}
fn send_webhook(client: &Client, chat: &Chat, c: &Config) -> Result<(), String> {
    let content = webhook_message(chat, c);
    // Discord側の上限を超えた場合は途中送信せず、表示して利用者に知らせる。
    if content.chars().count() > 2000 {
        return Err("Webhook: メッセージが2000文字を超えたため送信しませんでした".into());
    }
    let response = client
        .post(c.text("Webhook_webhook_url"))
        .json(&json!({"content":content,"allowed_mentions":{"parse":[]}}))
        .send()
        .map_err(|e| format!("Webhook: {}", e.without_url()))?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!(
            "Webhook HTTP {}（再送は行いません）",
            response.status()
        ))
    }
}

fn voicevox(
    client: &Client,
    text: &str,
    c: &Config,
    cache: &mut Option<(String, String)>,
) -> Result<Vec<u8>, String> {
    let base = c.text("voicevox_url").trim_end_matches('/');
    let cache_key = format!(
        "{}\n{}\n{}",
        base,
        c.text("voicevox_character"),
        c.text("voicevox_style")
    );
    let speaker = if let Some((_, id)) = cache.as_ref().filter(|(key, _)| key == &cache_key) {
        id.clone()
    } else {
        let speakers = json_response(client.get(format!("{base}/speakers")).send())?;
        let speaker = speakers
            .as_array()
            .and_then(|list| {
                list.iter()
                    .find(|s| s["name"].as_str() == Some(c.text("voicevox_character")))
            })
            .and_then(|s| s["styles"].as_array())
            .and_then(|styles| {
                styles
                    .iter()
                    .find(|s| s["name"].as_str() == Some(c.text("voicevox_style")))
            })
            .and_then(|s| s["id"].as_u64())
            .ok_or("VOICEVOXのキャラクターまたはスタイルが見つかりません")?;
        let speaker = speaker.to_string();
        *cache = Some((cache_key, speaker.clone()));
        speaker
    };
    let mut query = json_response(
        client
            .post(format!("{base}/audio_query"))
            .query(&[("text", text), ("speaker", &speaker)])
            .send(),
    )?;
    query["speedScale"] = c.number("voicevox_speed_scale").clamp(0.5, 3.0).into();
    query["volumeScale"] = c.number("voicevox_volume_scale").clamp(0.0, 2.0).into();
    let response = client
        .post(format!("{base}/synthesis"))
        .query(&[("speaker", speaker)])
        .json(&query)
        .send()
        .map_err(|e| format!("VOICEVOX: {}", e.without_url()))?;
    body(response)
}

struct Audio {
    voice: Option<windows::Win32::Media::Speech::ISpVoice>,
    com: bool,
}
impl Audio {
    fn new() -> Self {
        Self {
            voice: None,
            com: false,
        }
    }
    fn speak(&mut self, text: &str, c: &Config, _stop: &AtomicBool) -> Result<(), String> {
        use windows::{Win32::Media::Speech::*, core::PCWSTR};
        if self.voice.is_none() {
            use windows::Win32::System::Com::*;
            if !self.com {
                self.com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            }
            if self.com {
                self.voice = unsafe { CoCreateInstance(&SpVoice, None, CLSCTX_ALL) }.ok();
            }
        }
        let voice = self
            .voice
            .as_ref()
            .ok_or("Windows音声を初期化できませんでした")?;
        let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        unsafe {
            voice
                .SetRate(
                    ((c.number("tts_rate") - 175.0) / 25.0)
                        .round()
                        .clamp(-10.0, 10.0) as i32,
                )
                .map_err(|e| e.to_string())?;
            voice
                .SetVolume((c.number("tts_volume").clamp(0.0, 1.0) * 100.0) as u16)
                .map_err(|e| e.to_string())?;
            // 専用ワーカーで同期実行し、SAPI内部に無制限の待ち行列を作らない。
            voice
                .Speak(PCWSTR(text.as_ptr()), SPF_IS_NOT_XML.0 as u32, None)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    fn wav(&self, wav: &[u8]) -> Result<(), String> {
        use windows::{Win32::Media::Audio::*, core::PCWSTR};
        // WAVはメモリから同期再生し、一時ファイルの作成・削除を不要にする。
        if unsafe {
            PlaySoundW(
                PCWSTR(wav.as_ptr().cast()),
                None,
                SND_MEMORY | SND_SYNC | SND_NODEFAULT,
            )
        }
        .as_bool()
        {
            Ok(())
        } else {
            Err("音声を再生できません".into())
        }
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        self.voice.take();
        if self.com {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // 同一プロセス内の模擬HTTP接続を直列化し、Windowsの接続終了と次の試験を分離する。
    static NETWORK: Mutex<()> = Mutex::new(());
    #[test]
    fn engine_start_reuses_ready_server_and_reports_missing_executable() {
        let _guard = NETWORK.lock().unwrap_or_else(|e| e.into_inner());
        let (url, server) = mock(vec![
            ("200 OK", b"\"1.0\"".to_vec()),
            ("503 Service Unavailable", vec![]),
        ]);
        let mut config = Config::default();
        config.set("voicevox_url", url);
        let client = Client::builder().no_proxy().build().unwrap();
        let engine = Mutex::new(None);
        let stop = AtomicBool::new(false);
        assert!(ensure_voicevox(&client, &config, &engine, &stop).is_ok());
        assert!(engine.lock().unwrap().is_none());
        assert!(
            ensure_voicevox(&client, &config, &engine, &stop)
                .unwrap_err()
                .contains("run.exe")
        );
        assert_eq!(server.join().unwrap().len(), 2);
    }
    #[test]
    fn webhook_preserves_tokens_in_message() {
        let c = Config::default();
        let chat = Chat {
            timestamp: "2026/12/08 12:34:56".into(),
            kind: "ギルド".into(),
            user: "user".into(),
            message: "{username}".into(),
            source: "PoE1".into(),
        };
        assert_eq!(webhook_message(&chat, &c), "[ギルド] user: {username}");
    }

    fn mock(responses: Vec<(&'static str, Vec<u8>)>) -> (String, thread::JoinHandle<Vec<String>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr());
        let handle = thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let mut request = server
                    .recv_timeout(Duration::from_secs(8))
                    .unwrap()
                    .expect("模擬要求が届きません");
                let mut record = format!("{} {} HTTP/1.1\r\n", request.method(), request.url());
                for header in request.headers() {
                    record.push_str(&format!("{header}\r\n"));
                }
                record.push_str("\r\n");
                request.as_reader().read_to_string(&mut record).unwrap();
                requests.push(record);
                let code: u16 = status.split_whitespace().next().unwrap().parse().unwrap();
                request
                    .respond(tiny_http::Response::from_data(body).with_status_code(code))
                    .unwrap();
            }
            requests
        });
        (url, handle)
    }
    #[test]
    fn webhook_disables_mentions_and_surfaces_rate_limit() {
        let _guard = NETWORK.lock().unwrap_or_else(|e| e.into_inner());
        let (url, server) = mock(vec![("429 Too Many Requests", b"{}".to_vec())]);
        let mut c = Config::default();
        c.set("Webhook_webhook_url", url);
        let chat = Chat {
            timestamp: String::new(),
            kind: "ギルド".into(),
            user: "user".into(),
            message: "@everyone".into(),
            source: "PoE1".into(),
        };
        let client = Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(0)
            .build()
            .unwrap();
        let error = send_webhook(&client, &chat, &c).unwrap_err();
        assert!(error.contains("429"), "{error}");
        let requests = server.join().unwrap();
        let data: Value =
            serde_json::from_str(requests[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(data["allowed_mentions"]["parse"], json!([]));
    }
    #[test]
    fn voicevox_uses_selected_speaker_and_reuses_lookup() {
        let _guard = NETWORK.lock().unwrap_or_else(|e| e.into_inner());
        let speakers = serde_json::to_vec(
            &json!([{"name":"ずんだもん","styles":[{"name":"ノーマル","id":3}]}]),
        )
        .unwrap();
        let (url, server) = mock(vec![
            ("200 OK", speakers),
            ("200 OK", b"{}".to_vec()),
            ("200 OK", b"WAV".to_vec()),
            ("200 OK", b"{}".to_vec()),
            ("200 OK", b"WAV".to_vec()),
        ]);
        let mut c = Config::default();
        c.set("voicevox_url", url);
        let client = Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(0)
            .build()
            .unwrap();
        let mut cache = None;
        assert_eq!(voicevox(&client, "test", &c, &mut cache).unwrap(), b"WAV");
        assert_eq!(voicevox(&client, "test2", &c, &mut cache).unwrap(), b"WAV");
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /speakers"));
        assert!(requests[1].contains("speaker=3"));
        let data: Value =
            serde_json::from_str(requests[2].split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(data["speedScale"], 1.25);
        assert!(requests[3].starts_with("POST /audio_query"));
    }
    #[test]
    fn catalog_refresh_returns_engine_choices_as_event() {
        let _guard = NETWORK.lock().unwrap_or_else(|e| e.into_inner());
        let data = serde_json::to_vec(
            &json!([{"name":"追加キャラクター","styles":[{"name":"通常","id":777}]}]),
        )
        .unwrap();
        let (url, server) = mock(vec![("200 OK", data)]);
        let (tx, rx) = bounded(4);
        let services = Services::new(tx, eframe::egui::Context::default(), None).unwrap();
        assert!(services.speakers(url.clone()));
        match rx.recv_timeout(Duration::from_secs(8)).unwrap() {
            Event::Speakers(source, Ok(list)) => {
                assert_eq!(source, url);
                assert_eq!(list[0].name, "追加キャラクター");
                assert_eq!(list[0].styles, ["通常"]);
            }
            event => panic!("候補取得に失敗: {event:?}"),
        }
        drop(services);
        assert!(server.join().unwrap()[0].starts_with("GET /speakers"));
    }
}
