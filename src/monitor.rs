use crate::config::Config;
use crossbeam_channel::{Receiver, Sender, bounded};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use regex::Regex;
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

#[derive(Clone, Debug)]
pub struct Chat {
    pub timestamp: String,
    pub kind: String,
    pub user: String,
    pub message: String,
    pub source: String,
}

#[derive(Debug)]
pub enum Event {
    Chat(Chat),
    Status(String),
    Translation(u64, Result<String, String>),
    Speakers(String, Result<Vec<crate::speakers::Speaker>, String>),
    Updates(Result<Option<crate::updates::Update>, String>, bool),
}

pub struct Parser(Regex);
impl Parser {
    pub fn new() -> Self {
        Self(Regex::new(r"(\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2}).*?\[INFO Client \d+\]\s+([#%$@&])([^:]+): (.+)").unwrap())
    }
    pub fn parse(&self, line: &str, source: &str) -> Option<Chat> {
        let m = self.0.captures(line)?;
        let kind = match &m[2] {
            "#" => "グローバル",
            "%" => "パーティー",
            "$" => "トレード",
            "@" => "ウィスパー",
            "&" => "ギルド",
            _ => return None,
        };
        Some(Chat {
            timestamp: m[1].into(),
            kind: kind.into(),
            user: m[3].into(),
            message: m[4].trim_end().into(),
            source: source.into(),
        })
    }
}

// 読みかけのUTF-8行を保持し、異常に長い行は改行まで読み捨てる。
#[derive(Default)]
pub struct Lines {
    pending: Vec<u8>,
    discarding: bool,
}
impl Lines {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut result = Vec::new();
        for &b in bytes {
            if b == b'\n' {
                if !self.discarding {
                    result.push(
                        String::from_utf8_lossy(&self.pending)
                            .trim_end_matches('\r')
                            .to_string(),
                    );
                }
                self.pending.clear();
                self.discarding = false;
            } else if !self.discarding {
                if self.pending.len() >= 64 * 1024 {
                    self.pending.clear();
                    self.discarding = true;
                } else {
                    self.pending.push(b);
                }
            }
        }
        result
    }
}

pub struct Tail {
    path: PathBuf,
    file: Option<File>,
    pos: u64,
    created: Option<std::time::SystemTime>,
    lines: Lines,
    initialized: bool,
    missing: bool,
    buffer: Vec<u8>,
}
impl Tail {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            pos: 0,
            created: None,
            lines: Lines::default(),
            initialized: false,
            missing: false,
            buffer: vec![0; 64 * 1024],
        }
    }
    pub fn read(&mut self) -> std::io::Result<Vec<String>> {
        let metadata = match fs::metadata(&self.path) {
            Ok(m) => m,
            Err(e) => {
                self.file = None;
                self.missing = true;
                return Err(e);
            }
        };
        let created = metadata.created().ok();
        let replaced = self.missing || (self.created.is_some() && created != self.created);
        let truncated = metadata.len() < self.pos;
        if self.file.is_none() || replaced || truncated {
            let mut file = File::open(&self.path)?;
            self.pos = if !self.initialized && !self.missing {
                metadata.len()
            } else {
                0
            };
            file.seek(SeekFrom::Start(self.pos))?;
            self.file = Some(file);
            self.created = created;
            self.lines = Lines::default();
            self.initialized = true;
            self.missing = false;
        }
        let count = self.file.as_mut().unwrap().read(&mut self.buffer)?;
        self.pos += count as u64;
        Ok(self.lines.push(&self.buffer[..count]))
    }
    fn more(&self) -> bool {
        fs::metadata(&self.path).is_ok_and(|m| m.len() > self.pos)
    }
}

pub struct Monitor {
    pub wake: Sender<()>,
    pub stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Monitor {
    pub fn start(
        config: Arc<RwLock<Arc<Config>>>,
        events: Sender<Event>,
        repaint: eframe::egui::Context,
    ) -> Self {
        let (wake, rx) = bounded(1);
        let worker_wake = wake.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let handle =
            thread::spawn(move || run(config, events, rx, worker_wake, worker_stop, repaint));
        Self {
            wake,
            stop,
            handle: Some(handle),
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.wake.try_send(());
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(
    config: Arc<RwLock<Arc<Config>>>,
    events: Sender<Event>,
    rx: Receiver<()>,
    wake: Sender<()>,
    stop: Arc<AtomicBool>,
    ctx: eframe::egui::Context,
) {
    let parser = Parser::new();
    let mut signature = String::new();
    let mut tails: Vec<(String, Tail)> = Vec::new();
    let mut watcher: Option<RecommendedWatcher> = None;
    let mut last_errors = std::collections::HashSet::new();
    while !stop.load(Ordering::Relaxed) {
        let cfg = config.read().unwrap().clone();
        let next = format!(
            "{}\n{}\n{}",
            cfg.flag("monitoring_enabled"),
            cfg.text("log_file_path"),
            cfg.text("log_file_path2")
        );
        if signature != next {
            signature = next;
            tails.clear();
            last_errors.clear();
            let sender = wake.clone();
            watcher = notify::recommended_watcher(move |_: notify::Result<notify::Event>| {
                let _ = sender.try_send(());
            })
            .ok();
            if cfg.flag("monitoring_enabled") {
                for (key, source) in [("log_file_path", "PoE1"), ("log_file_path2", "PoE2")] {
                    if cfg.text(key).is_empty() {
                        continue;
                    }
                    let path = PathBuf::from(cfg.text(key));
                    if let (Some(w), Some(parent)) = (&mut watcher, path.parent()) {
                        let _ = w.watch(parent, RecursiveMode::NonRecursive);
                    }
                    let mut tail = Tail::new(path);
                    let _ = tail.read();
                    tails.push((source.into(), tail));
                }
                let _ =
                    events.try_send(Event::Status(format!("ログ監視: {}ファイル", tails.len())));
                ctx.request_repaint();
            }
        }
        let mut more = false;
        for (source, tail) in &mut tails {
            match tail.read() {
                Ok(lines) => {
                    last_errors.remove(source);
                    for line in lines {
                        if let Some(chat) = parser.parse(&line, source) {
                            if !cfg.allowed("chat_filter", &chat.kind)
                                || cfg.blocked(&chat.message, "display")
                            {
                                continue;
                            }
                            if cfg.flag("spam_space_filter")
                                && chat.message.matches(' ').count()
                                    >= cfg.number("spam_space_threshold").max(1.0) as usize
                            {
                                continue;
                            }
                            // 表示待ち行列を制限し、停止時にも必ず抜けられるようにする。
                            let mut event = Event::Chat(chat);
                            loop {
                                match events.send_timeout(event, Duration::from_millis(100)) {
                                    Ok(()) => {
                                        ctx.request_repaint();
                                        break;
                                    }
                                    Err(crossbeam_channel::SendTimeoutError::Timeout(e)) => {
                                        event = e;
                                        if stop.load(Ordering::Relaxed) {
                                            return;
                                        }
                                    }
                                    Err(_) => return,
                                }
                            }
                        }
                    }
                    more |= tail.more();
                }
                Err(_) => {
                    if last_errors.insert(source.clone()) {
                        let _=events.try_send(Event::Status(format!("{source}: ログを読み取れません。パスと権限を確認してください（再試行します）")));
                        ctx.request_repaint();
                    }
                }
            }
        }
        // 通知を基本とし、通知漏れとログ再作成のため2秒ごとに補完確認する。
        if !more {
            let _ = rx.recv_timeout(Duration::from_secs(2));
        }
    }
    drop(watcher);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_real_log_formats_and_ignores_local() {
        let p = Parser::new();
        for (prefix, kind) in [
            ("#", "グローバル"),
            ("%", "パーティー"),
            ("$", "トレード"),
            ("@From ", "ウィスパー"),
            ("&", "ギルド"),
        ] {
            let c = p
                .parse(
                    &format!(
                        "2026/12/08 12:00:00 123 abc [INFO Client 456] {prefix}名前: hello: world"
                    ),
                    "PoE2",
                )
                .unwrap();
            assert_eq!(c.kind, kind);
            assert_eq!(c.message, "hello: world");
        }
        assert!(
            p.parse("2026/12/08 12:00:00 [INFO Client 1] 名前: local", "PoE1")
                .is_none()
        );
        assert!(
            p.parse("2026/12/08 12:00:00 [DEBUG Client 1] #名前: hidden", "PoE1")
                .is_none()
        );
    }
    #[test]
    fn buffers_partial_utf8_and_drops_oversize_lines() {
        let mut l = Lines::default();
        let bytes = "日本語\n".as_bytes();
        assert!(l.push(&bytes[..2]).is_empty());
        assert_eq!(l.push(&bytes[2..]), ["日本語"]);
        assert!(l.push(&vec![b'a'; 70_000]).is_empty());
        assert_eq!(l.push(b"\nok\r\n"), ["ok"]);
    }
    #[test]
    fn tail_skips_history_and_reads_append_and_truncation() {
        use std::io::Write;
        let path =
            std::env::temp_dir().join(format!("poechat-tail-test-{}.txt", std::process::id()));
        fs::write(&path, b"history\n").unwrap();
        let mut t = Tail::new(path.clone());
        assert!(t.read().unwrap().is_empty());
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"new").unwrap();
        assert!(t.read().unwrap().is_empty());
        f.write_all(b"\n").unwrap();
        assert_eq!(t.read().unwrap(), ["new"]);
        drop(f);
        fs::write(&path, b"x\n").unwrap();
        assert_eq!(t.read().unwrap(), ["x"]);
        drop(t);
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn missing_file_is_read_when_created() {
        let path =
            std::env::temp_dir().join(format!("poechat-missing-test-{}.txt", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut t = Tail::new(path.clone());
        assert!(t.read().is_err());
        fs::write(&path, b"first\n").unwrap();
        assert_eq!(t.read().unwrap(), ["first"]);
        drop(t);
        fs::remove_file(path).unwrap();
    }
}
