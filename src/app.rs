use crate::{
    config::{self, Config, TYPES},
    monitor::{Chat, Event, Monitor},
    services::Services,
    speakers::{self, Speaker},
};
use eframe::egui::{self, Align, Color32, FontId, RichText, Vec2};
use serde_json::json;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, RwLock, atomic::Ordering},
    time::{Duration, Instant},
};

const ACCENT: Color32 = Color32::from_rgb(105, 175, 240);
const MUTED: Color32 = Color32::from_rgb(132, 143, 160);

struct Entry {
    id: u64,
    chat: Chat,
    translation: Option<String>,
    busy: bool,
    height: f32,
    layout_key: (u32, u32),
}
pub struct App {
    config: Config,
    applied: Arc<Config>,
    shared: Arc<RwLock<Arc<Config>>>,
    path: PathBuf,
    events: crossbeam_channel::Receiver<Event>,
    monitor: Option<Monitor>,
    services: Option<Services>,
    entries: VecDeque<Entry>,
    next_id: u64,
    status: String,
    notice_until: Instant,
    settings: bool,
    tab: usize,
    ng_word: String,
    search: String,
    config_error: bool,
    save_error: Option<String>,
    about: bool,
    theme: String,
    speakers: Vec<Speaker>,
    speaker_search: String,
    speaker_url: String,
    speaker_loading: bool,
    speaker_connected: bool,
    detection: Option<crossbeam_channel::Receiver<crate::detect::Detection>>,
    detected_logs: [Vec<PathBuf>; 2],
    update_tracker: crate::updates::Tracker,
    update_available: Option<crate::updates::Update>,
    update_detail: Option<crate::updates::Update>,
    update_checking: bool,
    updated_notice: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        let path = config::config_path();
        let (config, status, config_error) = if path.exists() {
            match Config::load(&path) {
                Ok(c) => {
                    let message = if Config::needs_protection(&path) {
                        match c.save(&path) {
                            Ok(()) => "APIキーなどの保存を保護しました".into(),
                            Err(e) => format!(
                                "秘密情報の保護に失敗しました。設定から再保存してください: {e}"
                            ),
                        }
                    } else {
                        String::new()
                    };
                    (c, message, false)
                }
                Err(e) => (Config::default(), e, true),
            }
        } else if let Some(legacy) = config::legacy_config() {
            match Config::load(&legacy) {
                Ok(c) => (c, "設定を引き継ぎました".into(), false),
                Err(e) => (Config::default(), e, false),
            }
        } else {
            (Config::default(), String::new(), false)
        };
        let mut config = config;
        if config_error {
            config.set("monitoring_enabled", false);
            config.set("enable_tts", false);
        }
        let applied = Arc::new(config.clone());
        let shared = Arc::new(RwLock::new(applied.clone()));
        let (tx, events) = crossbeam_channel::bounded(256);
        let startup =
            (!config_error && config.flag("start_voicevox_on_launch")).then(|| applied.clone());
        let services = Services::new(tx.clone(), cc.egui_ctx.clone(), startup).ok();
        let update_tracker = crate::updates::Tracker::open(&path, env!("CARGO_PKG_VERSION"));
        let updated_notice = update_tracker.show_current_notes;
        let update_checking = !config_error
            && config.flag("check_for_updates")
            && services.as_ref().is_some_and(|s| s.check_updates(false));
        let monitor = Some(Monitor::start(shared.clone(), tx, cc.egui_ctx.clone()));
        let settings =
            config.text("log_file_path").is_empty() && config.text("log_file_path2").is_empty();
        let detection = if config.text("log_file_path").is_empty()
            || config.text("log_file_path2").is_empty()
        {
            Some(crate::detect::start(cc.egui_ctx.clone()))
        } else {
            None
        };
        Self {
            config,
            applied,
            shared,
            path,
            events,
            monitor,
            services,
            entries: VecDeque::new(),
            next_id: 1,
            status,
            notice_until: Instant::now() + Duration::from_secs(5),
            settings,
            tab: 0,
            ng_word: String::new(),
            search: String::new(),
            config_error,
            save_error: None,
            about: false,
            theme: String::new(),
            speakers: speakers::defaults(),
            speaker_search: String::new(),
            speaker_url: String::new(),
            speaker_loading: false,
            speaker_connected: false,
            detection,
            detected_logs: Default::default(),
            update_tracker,
            update_available: None,
            update_detail: None,
            update_checking,
            updated_notice,
        }
    }
    fn notice(&mut self, text: impl Into<String>) {
        self.status = text.into();
        self.notice_until = Instant::now() + Duration::from_secs(6);
    }
    fn apply(&mut self, save: bool) -> bool {
        self.config.set("max_log_messages", self.config.limit());
        if save {
            let result = if self.config_error {
                Err(
                    "設定ファイルを読めません。正常な設定を取り込むか、APIキーを再設定してください"
                        .into(),
                )
            } else {
                self.config.save(&self.path)
            };
            if let Err(error) = result {
                self.save_error = Some(error);
                self.notice("保存できませんでした。設定を確認して再試行してください");
                return false;
            }
        }
        self.save_error = None;
        self.applied = Arc::new(self.config.clone());
        *self.shared.write().unwrap() = self.applied.clone();
        if let Some(m) = &self.monitor {
            let _ = m.wake.try_send(());
        }
        if !self.config.flag("enable_tts")
            && let Some(s) = &self.services
        {
            s.clear_speech();
        }
        while self.entries.len() > self.config.limit() {
            self.entries.pop_front();
        }
        self.entries.shrink_to_fit();
        for entry in &mut self.entries {
            entry.layout_key = (0, 0);
        }
        if save {
            self.notice("保存しました");
        }
        true
    }
    fn receive(&mut self) {
        if let Some(result) = self.detection.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.detection = None;
            let count = result.fill_empty(&mut self.config);
            let mut applied = (*self.applied).clone();
            if result.fill_empty(&mut applied) > 0 {
                self.applied = Arc::new(applied);
                *self.shared.write().unwrap() = self.applied.clone();
                if let Some(m) = &self.monitor {
                    let _ = m.wake.try_send(());
                }
            }
            self.detected_logs = result.logs;
            if count > 0 {
                self.notice("ログファイルを検出しました");
            } else if self.detected_logs.iter().all(Vec::is_empty) {
                self.notice(
                    "ログが見つかりません。ゲームを起動して再検出するか、参照から選択してください",
                );
            } else {
                self.notice("検出しました。設定済みのパスは保持しています");
            }
        }
        for _ in 0..256 {
            let Ok(event) = self.events.try_recv() else {
                break;
            };
            match event {
                Event::Updates(result, manual) => {
                    self.update_checking = false;
                    if !manual && !self.applied.flag("check_for_updates") {
                        continue;
                    }
                    match result {
                        Ok(Some(update)) => {
                            if manual || self.update_tracker.should_notify(&update.version) {
                                self.update_available = Some(update);
                            }
                        }
                        Ok(None) => {
                            self.update_available = None;
                            if manual {
                                self.notice("新しいバージョンはありません");
                            }
                        }
                        Err(error) => {
                            if manual {
                                self.notice(error);
                            }
                        }
                    }
                }
                Event::Chat(chat) => {
                    if let Some(s) = &self.services {
                        s.on_chat(&chat, &self.applied);
                    }
                    if self.entries.len() >= self.applied.limit() {
                        self.entries.pop_front();
                    }
                    self.entries.push_back(Entry {
                        id: self.next_id,
                        chat,
                        translation: None,
                        busy: false,
                        height: 80.0,
                        layout_key: (0, 0),
                    });
                    self.next_id += 1;
                }
                Event::Status(text) => {
                    if !text.starts_with("ログ監視:") {
                        self.notice(text);
                    }
                }
                Event::Translation(id, result) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                        entry.busy = false;
                        entry.translation =
                            Some(result.unwrap_or_else(|e| format!("翻訳エラー: {e}")));
                        entry.layout_key = (0, 0);
                    }
                }
                Event::Speakers(url, result) => {
                    if url != self.speaker_url {
                        continue;
                    }
                    self.speaker_loading = false;
                    if url != self.config.text("voicevox_url") {
                        continue;
                    }
                    match result {
                        Ok(list) => {
                            self.speakers = list;
                            self.speaker_connected = true;
                        }
                        Err(_) => {
                            // 一覧取得は任意。エンジン未起動でも設定を続けられるため通知しない。
                            self.speaker_connected = false;
                        }
                    }
                }
            }
        }
    }
    fn import(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("設定JSON", &["json"])
            .pick_file()
        {
            match Config::load(&path) {
                Ok(c) => {
                    self.config = c;
                    self.config_error = false;
                    self.save_error = None;
                    self.notice("取り込みました。保存すると次回から使えます");
                }
                Err(e) => self.notice(e),
            }
        }
    }
    fn refresh_speakers(&mut self) {
        if self.speaker_loading {
            return;
        }
        let url = self.config.text("voicevox_url").to_owned();
        if let Some(s) = &self.services
            && s.speakers(url.clone())
        {
            self.speaker_url = url;
            self.speaker_loading = true;
        }
    }
    fn style(&mut self, ctx: &egui::Context) {
        let theme = self.config.text("theme_mode");
        if self.theme == theme {
            return;
        }
        self.theme = theme.into();
        let mut style = egui::Style {
            visuals: if theme == "light" {
                egui::Visuals::light()
            } else {
                egui::Visuals::dark()
            },
            ..Default::default()
        };
        style.spacing.item_spacing = egui::vec2(10.0, 10.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size = egui::vec2(28.0, 30.0);
        style.spacing.combo_width = 230.0;
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(13.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, FontId::proportional(11.0));
        style.visuals.selection.bg_fill = Color32::from_rgb(42, 75, 112);
        if theme != "light" {
            style.visuals.panel_fill = Color32::from_rgb(15, 18, 23);
            style.visuals.window_fill = Color32::from_rgb(24, 29, 37);
            style.visuals.extreme_bg_color = Color32::from_rgb(15, 19, 26);
            style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(33, 40, 51);
            style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(29, 35, 45);
            style.visuals.widgets.inactive.bg_stroke =
                egui::Stroke::new(1.0_f32, Color32::from_rgb(49, 59, 73));
            style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(46, 59, 76);
            style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(38, 49, 64);
            style.visuals.widgets.active.bg_fill = Color32::from_rgb(47, 76, 108);
            style.visuals.override_text_color = Some(Color32::from_rgb(222, 228, 237));
        }
        ctx.set_style(style);
    }
    fn settings_ui(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("settings")).show(ctx, |ui| {
            ui.set_width(610.0_f32.min(ctx.content_rect().width() - 64.0));
            ui.horizontal(|ui| {
                for (index, label) in ["基本", "音声", "翻訳", "フィルター", "NGワード", "Webhook"]
                    .iter()
                    .enumerate()
                {
                    if ui.selectable_value(&mut self.tab, index, *label).clicked()
                        && index == 1
                        && self.speaker_url != self.config.text("voicevox_url")
                    {
                        self.refresh_speakers();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("×").on_hover_text("閉じる").clicked() {
                        self.settings = false;
                    }
                });
            });
            ui.add_space(6.0);
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("settings_body")
                .max_height((ctx.content_rect().height() - 200.0).clamp(180.0, 470.0))
                .min_scrolled_height(340.0)
                .show(ui, |ui| {
                    ui.add_space(8.0);
                    match self.tab {
                        0 => self.basic_ui(ui),
                        1 => self.audio_ui(ui),
                        2 => self.translation_ui(ui),
                        3 => self.filters_ui(ui),
                        4 => self.ng_ui(ui),
                        _ => self.webhook_ui(ui),
                    }
                    ui.add_space(8.0);
                });
            ui.separator();
            if let Some(error)=&self.save_error {ui.colored_label(Color32::from_rgb(255,165,145),format!("保存できません: {error}"));}
            if self.config_error && ui.button("APIキーを再設定").on_hover_text("一般設定を復元し、APIキーとWebhook URLを空にします。保存するまで元ファイルは変更しません。").clicked() {
                match Config::load_public(&self.path) {
                    Ok(mut config)=>{config.clear_secrets();config.set("enable_Webhook",false);self.config=config;self.config_error=false;self.save_error=None;self.notice("APIキーとWebhook URLを入力し直して保存してください");},
                    Err(e)=>self.save_error=Some(e),
                }
            }
            ui.horizontal(|ui| {
                if ui
                    .button("設定を取り込む")
                    .on_hover_text(self.path.display().to_string())
                    .clicked()
                {
                    self.import();
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new("保存").fill(Color32::from_rgb(43, 81, 123)))
                        .clicked() && self.apply(true)
                    {
                        self.settings = false;
                    }
                });
            });
        });
        if response.should_close() {
            self.settings = false;
        }
        if !self.settings {
            self.config = (*self.applied).clone();
        }
    }
    fn check_updates(&mut self) {
        if !self.update_checking
            && let Some(services) = &self.services
        {
            if services.check_updates(true) {
                self.update_checking = true;
            } else {
                self.notice("確認処理が混み合っています。少し待って再試行してください");
            }
        }
    }
    fn update_banner(&mut self, ctx: &egui::Context) {
        if self.update_available.is_none() && !self.updated_notice {
            return;
        }
        let frame = egui::Frame::new()
            .fill(if ctx.style().visuals.dark_mode {
                Color32::from_rgb(25, 45, 65)
            } else {
                Color32::from_rgb(224, 238, 250)
            })
            .inner_margin(egui::Margin::symmetric(14, 6));
        egui::TopBottomPanel::top("update_banner")
            .frame(frame)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some(update) = self.update_available.clone() {
                        ui.label(format!("v{} が利用できます", update.version));
                        if ui.small_button("変更内容").clicked() {
                            self.update_detail = Some(update.clone());
                        }
                        ui.hyperlink_to("配布ページ", &update.url);
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .small_button("×")
                                .on_hover_text("このバージョンの通知を閉じる")
                                .clicked()
                            {
                                self.update_tracker
                                    .dismiss(&update.version, env!("CARGO_PKG_VERSION"));
                                self.update_available = None;
                            }
                        });
                    } else {
                        ui.label(if self.update_tracker.previous.is_some() {
                            format!("v{} にアップデートしました", env!("CARGO_PKG_VERSION"))
                        } else {
                            format!("v{} の更新内容", env!("CARGO_PKG_VERSION"))
                        });
                        if ui.small_button("変更内容").clicked() {
                            let notes = include_str!("../CHANGELOG.md").trim().to_owned();
                            self.update_detail = Some(crate::updates::Update {
                                version: env!("CARGO_PKG_VERSION").into(),
                                url: crate::updates::RELEASES.into(),
                                notes,
                            });
                        }
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("×").clicked() {
                                self.updated_notice = false;
                            }
                        });
                    }
                });
            });
    }
    fn update_details_ui(&mut self, ctx: &egui::Context) {
        let Some(update) = self.update_detail.clone() else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("update_details")).show(ctx, |ui| {
            ui.set_width(500.0_f32.min(ctx.content_rect().width() - 64.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("バージョン {}", update.version)).size(17.0));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("×").clicked() {
                        self.update_detail = None;
                    }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 240.0).clamp(120.0, 360.0))
                .show(ui, |ui| {
                    ui.label(if update.notes.trim().is_empty() {
                        "詳細は配布ページで確認できます"
                    } else {
                        &update.notes
                    });
                });
            ui.separator();
            ui.hyperlink_to("配布ページを開く", &update.url);
        });
        if response.should_close() {
            self.update_detail = None;
        }
    }
    fn about_ui(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("about")).show(ctx, |ui| {
            ui.set_width(470.0_f32.min(ctx.content_rect().width() - 64.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new("ぽえちゃっと").size(18.0));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("×").clicked() {
                        self.about = false;
                    }
                });
            });
            ui.label(format!("バージョン {}", env!("CARGO_PKG_VERSION")));
            ui.separator();
            if ui
                .add_enabled(
                    !self.update_checking,
                    egui::Button::new(if self.update_checking {
                        "確認中…"
                    } else {
                        "更新を確認"
                    }),
                )
                .clicked()
            {
                self.check_updates();
            }
            ui.horizontal(|ui| {
                ui.hyperlink_to(
                    "不具合を報告",
                    "https://github.com/ochi3/PoEChatTool/issues/new/choose",
                );
                ui.hyperlink_to(
                    "配布ページ",
                    "https://github.com/ochi3/PoEChatTool/releases",
                );
            });
            if ui
                .button("診断情報をコピー")
                .on_hover_text(
                    "バージョンと動作対象のみ。APIキー、パス、チャット本文は含めません。",
                )
                .clicked()
            {
                ui.ctx().copy_text(format!(
                    "ぽえちゃっと {}\n対象: {}-{}",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ));
                self.notice("診断情報をコピーしました");
            }
            egui::CollapsingHeader::new("変更履歴").show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("changes")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        ui.label(include_str!("../CHANGELOG.md"));
                    });
            });
            egui::CollapsingHeader::new("既知の制限").show(ui, |ui| {
                ui.label(include_str!("../KNOWN_ISSUES.md"));
            });
            ui.small("MIT License / Copyright (c) 2025 ochi3");
            ui.small("依存ライブラリの表記は同梱のTHIRD_PARTY_NOTICES.txtを参照してください。");
        });
        if response.should_close() {
            self.about = false;
        }
    }
    fn basic_ui(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                self.detection.is_none(),
                egui::Button::new(if self.detection.is_some() {
                    "検出中…"
                } else {
                    "自動検出"
                }),
            )
            .clicked()
        {
            self.detection = Some(crate::detect::start(ui.ctx().clone()));
        }
        for (index, &(key, label)) in [("log_file_path", "PoE1"), ("log_file_path2", "PoE2")]
            .iter()
            .enumerate()
        {
            ui.label(label);
            ui.horizontal(|ui| {
                let mut value = self.config.text(key).to_owned();
                let width = (ui.available_width() - 85.0).max(100.0);
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut value)
                            .desired_width(width)
                            .hint_text("logs/Client.txt"),
                    )
                    .changed()
                {
                    self.config.set(key, value);
                }
                if ui.button("参照").clicked()
                    && let Some(p) = rfd::FileDialog::new()
                        .add_filter("ログ", &["txt"])
                        .pick_file()
                {
                    self.config.set(key, p.to_string_lossy().into_owned());
                }
            });
            if !self.detected_logs[index].is_empty()
                && (self.detected_logs[index].len() > 1
                    || self.detected_logs[index][0].to_string_lossy() != self.config.text(key))
            {
                egui::ComboBox::from_id_salt(("detected", index))
                    .selected_text("検出した候補")
                    .width(480.0)
                    .show_ui(ui, |ui| {
                        for path in &self.detected_logs[index] {
                            let path = path.to_string_lossy();
                            if ui
                                .selectable_label(self.config.text(key) == path, path.as_ref())
                                .clicked()
                            {
                                self.config.set(key, path.into_owned());
                            }
                        }
                    });
            }
        }
        ui.add_space(8.0);
        number(
            ui,
            &mut self.config,
            "max_log_messages",
            "表示件数",
            1.0..=10_000.0,
            1.0,
        );
        number(
            ui,
            &mut self.config,
            "font_size",
            "文字サイズ",
            10.0..=30.0,
            1.0,
        );
        choice(
            ui,
            &mut self.config,
            "theme_mode",
            "外観",
            &[("dark", "ダーク"), ("light", "ライト")],
        );
        ui.horizontal_wrapped(|ui| {
            toggle(ui, &mut self.config, "show_timestamp", "タイムスタンプ");
            toggle(ui, &mut self.config, "show_chat_type", "チャット種別");
            toggle(
                ui,
                &mut self.config,
                "show_translation_buttons",
                "翻訳ボタン",
            );
        });
        toggle(
            ui,
            &mut self.config,
            "check_for_updates",
            "起動時に更新を確認",
        );
    }
    fn audio_ui(&mut self, ui: &mut egui::Ui) {
        choice(
            ui,
            &mut self.config,
            "tts_engine",
            "エンジン",
            &[("pyttsx3", "Windows標準音声"), ("voicevox", "VOICEVOX")],
        );
        if self.config.text("tts_engine") == "voicevox" {
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("VOICEVOXをダウンロード", "https://voicevox.hiroshiba.jp/");
                ui.weak("ZIP版を推奨します。ダウンロード後、すべて展開してください。");
            });
            if self.speaker_url.is_empty() {
                self.refresh_speakers();
            }
            self.speaker_choices(ui);
            number(
                ui,
                &mut self.config,
                "voicevox_speed_scale",
                "速さ",
                0.5..=3.0,
                0.05,
            );
            number(
                ui,
                &mut self.config,
                "voicevox_volume_scale",
                "音量",
                0.0..=2.0,
                0.05,
            );
            ui.separator();
            ui.scope(|ui| {
                text(ui, &mut self.config, "voicevox_url", "URL", false);
                toggle(
                    ui,
                    &mut self.config,
                    "start_voicevox_on_launch",
                    "ぽえちゃっと起動時に起動",
                );
                ui.weak("保存後、次回の起動から有効です。起動済みの場合はそのまま接続します。");
                toggle(
                    ui,
                    &mut self.config,
                    "auto_start_voicevox",
                    "必要なときに自動起動",
                );
                ui.horizontal(|ui| {
                    text(ui, &mut self.config, "voicevox_path", "実行ファイル", false);
                    if ui.button("参照").clicked()
                        && let Some(p) = rfd::FileDialog::new()
                            .add_filter("実行ファイル", &["exe"])
                            .pick_file()
                    {
                        self.config
                            .set("voicevox_path", p.to_string_lossy().into_owned());
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.weak("指定するファイル：");
                    ui.monospace("VOICEVOX/vv-engine/run.exe");
                });
                ui.weak("インストール先の上記ファイルを「参照」で選択してください。エンジンのみ起動します。");
            });
        } else {
            number(ui, &mut self.config, "tts_rate", "速さ", 50.0..=400.0, 1.0);
            number(ui, &mut self.config, "tts_volume", "音量", 0.0..=1.0, 0.05);
        }
        choice(
            ui,
            &mut self.config,
            "tts_mode",
            "待機",
            &[("queue", "順番に読む"), ("skip", "最新だけ残す")],
        );
        ui.add_space(4.0);
        if ui.button("試聴").clicked()
            && let Some(s) = &self.services
            && !s.test_speech(&self.config)
        {
            self.notice("読み上げの待機上限です");
        }
    }
    fn speaker_choices(&mut self, ui: &mut egui::Ui) {
        let previous = self.config.text("voicevox_character").to_owned();
        let mut selected = previous.clone();
        ui.horizontal(|ui| {
            ui.add_sized([100.0, 24.0], egui::Label::new("キャラクター"));
            egui::ComboBox::from_id_salt("character")
                .width(230.0)
                .height(260.0)
                .selected_text(&selected)
                .show_ui(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.speaker_search)
                            .hint_text("検索")
                            .desired_width(210.0),
                    );
                    ui.separator();
                    let query = self.speaker_search.to_lowercase();
                    for speaker in &self.speakers {
                        if !query.is_empty() && !speaker.name.to_lowercase().contains(&query) {
                            continue;
                        }
                        ui.selectable_value(&mut selected, speaker.name.clone(), &speaker.name);
                    }
                });
            if ui
                .add_enabled(
                    !self.speaker_loading,
                    egui::Button::new(if self.speaker_loading {
                        "取得中"
                    } else {
                        "更新"
                    }),
                )
                .on_hover_text("VOICEVOXを起動してから一覧を更新できます。未接続でも標準の候補を選択できます。")
                .clicked()
            {
                self.refresh_speakers();
            }
            if self.speaker_connected {
                ui.colored_label(Color32::from_rgb(112, 197, 160), "●")
                    .on_hover_text("接続済み");
            }
        });
        if selected != previous {
            self.config.set("voicevox_character", selected.clone());
            if let Some(first) = self
                .speakers
                .iter()
                .find(|s| s.name == selected)
                .and_then(|s| s.styles.first())
            {
                self.config.set("voicevox_style", first.clone());
            }
        }
        let mut style = self.config.text("voicevox_style").to_owned();
        ui.horizontal(|ui| {
            ui.add_sized([100.0, 24.0], egui::Label::new("スタイル"));
            egui::ComboBox::from_id_salt("voice_style")
                .width(230.0)
                .selected_text(&style)
                .show_ui(ui, |ui| {
                    if let Some(speaker) = self.speakers.iter().find(|s| s.name == selected) {
                        for value in &speaker.styles {
                            ui.selectable_value(&mut style, value.clone(), value);
                        }
                    }
                });
        });
        self.config.set("voicevox_style", style);
    }
    fn translation_ui(&mut self, ui: &mut egui::Ui) {
        choice(
            ui,
            &mut self.config,
            "translation_service",
            "サービス",
            &[
                ("google", "Google翻訳"),
                ("deepl", "DeepL"),
                ("google_cloud", "Google Cloud"),
            ],
        );
        choice(
            ui,
            &mut self.config,
            "source_language",
            "翻訳元",
            &[
                ("auto", "自動"),
                ("ja", "日本語"),
                ("en", "英語"),
                ("ko", "韓国語"),
                ("zh", "中国語"),
                ("ru", "ロシア語"),
                ("de", "ドイツ語"),
                ("fr", "フランス語"),
            ],
        );
        choice(
            ui,
            &mut self.config,
            "target_language",
            "翻訳先",
            &[
                ("ja", "日本語"),
                ("en", "英語"),
                ("ko", "韓国語"),
                ("zh", "中国語"),
                ("ru", "ロシア語"),
                ("de", "ドイツ語"),
                ("fr", "フランス語"),
            ],
        );
        match self.config.text("translation_service") {
            "deepl" => text(ui, &mut self.config, "deepl_api_key", "APIキー", true),
            "google_cloud" => text(
                ui,
                &mut self.config,
                "google_cloud_api_key",
                "APIキー",
                true,
            ),
            _ => {
                ui.small("APIキー不要・非公式方式")
                    .on_hover_text("サービス側の変更で利用できなくなる場合があります");
            }
        }
        egui::CollapsingHeader::new("言語コードを直接指定").show(ui, |ui| {
            text(ui, &mut self.config, "source_language", "翻訳元", false);
            text(ui, &mut self.config, "target_language", "翻訳先", false);
        });
    }
    fn filters_ui(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("filters")
            .spacing([24.0, 14.0])
            .show(ui, |ui| {
                ui.label("");
                ui.small("表示");
                ui.small("読み上げ");
                ui.small("色");
                ui.end_row();
                for kind in TYPES {
                    ui.label(kind);
                    for key in ["chat_filter", "chat_tts_filter"] {
                        let mut enabled = self.config.allowed(key, kind);
                        if ui.checkbox(&mut enabled, "").changed() {
                            self.config.0[key][kind] = enabled.into();
                        }
                    }
                    let mut color = parse_color(
                        self.config.0["chat_colors"][kind]
                            .as_str()
                            .unwrap_or("#FFFFFF"),
                    );
                    if ui.color_edit_button_srgba(&mut color).changed() {
                        self.config.0["chat_colors"][kind] =
                            format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b()).into();
                    }
                    ui.end_row();
                }
            });
        ui.add_space(12.0);
        toggle(
            ui,
            &mut self.config,
            "spam_space_filter",
            "空白の多いメッセージを非表示",
        );
        if self.config.flag("spam_space_filter") {
            number(
                ui,
                &mut self.config,
                "spam_space_threshold",
                "空白数",
                1.0..=100.0,
                1.0,
            );
        }
    }
    fn ng_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            toggle(ui, &mut self.config, "ng_word_display_filter", "非表示");
            toggle(ui, &mut self.config, "ng_word_tts_filter", "読み上げを除外");
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.ng_word)
                    .hint_text("NGワード")
                    .desired_width(330.0),
            );
            if ui.button("追加").clicked() && !self.ng_word.trim().is_empty() {
                let word = self.ng_word.trim().to_owned();
                self.config.0["ng_words"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"word":word,"display":true,"tts":true}));
                self.ng_word.clear();
            }
        });
        let mut remove = None;
        if let Some(words) = self.config.0["ng_words"].as_array_mut() {
            for (index, word) in words.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [180.0, 24.0],
                            egui::Label::new(word["word"].as_str().unwrap_or("")).truncate(),
                        );
                        for (key, label) in [("display", "非表示"), ("tts", "読まない")] {
                            let mut value = word[key].as_bool().unwrap_or(true);
                            if ui.checkbox(&mut value, label).changed() {
                                word[key] = value.into();
                            }
                        }
                        if ui.small_button("×").on_hover_text("削除").clicked() {
                            remove = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = remove {
                words.remove(index);
            }
        }
    }
    fn webhook_ui(&mut self, ui: &mut egui::Ui) {
        toggle(ui, &mut self.config, "enable_Webhook", "Webhook転送");
        text(ui, &mut self.config, "Webhook_webhook_url", "URL", true);
        text(
            ui,
            &mut self.config,
            "Webhook_message_format",
            "形式",
            false,
        );
        ui.small("{timestamp}  {type}  {username}  {message}  {source}");
    }
    fn toolbar(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::new()
            .fill(ctx.style().visuals.window_fill)
            .inner_margin(egui::Margin::symmetric(14, 10));
        egui::TopBottomPanel::top("toolbar")
            .frame(frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mut changed = false;
                    for (key, label, tip) in [
                        (
                            "monitoring_enabled",
                            "チャット受信",
                            "新着チャットの受信を切り替え",
                        ),
                        ("enable_tts", "読み上げ", "音声の読み上げを切り替え"),
                        (
                            "auto_scroll",
                            "自動スクロール",
                            "新着メッセージにスクロール",
                        ),
                    ] {
                        let enabled = self.config.flag(key);
                        if ui
                            .selectable_label(
                                enabled,
                                RichText::new(label).color(if enabled { ACCENT } else { MUTED }),
                            )
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.config.set(key, !enabled);
                            changed = true;
                        }
                    }
                    if changed && !self.apply(true) {
                        self.config = (*self.applied).clone();
                        self.settings = true;
                    }
                    ui.add_space(4.0);
                    let search_width = (ui.available_width() - 160.0).clamp(90.0, 300.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text("検索")
                            .desired_width(search_width),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.menu_button("···", |ui| {
                            if ui.button("表示をクリア").clicked() {
                                self.entries.clear();
                                self.entries.shrink_to_fit();
                                ui.close();
                            }
                            if ui.button("設定を取り込む").clicked() {
                                self.import();
                                ui.close();
                            }
                            if ui.button("このアプリについて").clicked() {
                                self.about = true;
                                ui.close();
                            }
                        });
                        if ui.button("設定").clicked() {
                            self.settings = true;
                        }
                        ui.label(
                            RichText::new(self.entries.len().to_string())
                                .small()
                                .color(MUTED),
                        )
                        .on_hover_text(format!("表示中 / 上限 {} 件", self.config.limit()));
                    });
                });
            });
    }
    fn chats(&mut self, ui: &mut egui::Ui) {
        let search = self.search.to_lowercase();
        let font_size = self.config.number("font_size") as f32;
        let mut ng = None;
        let mut translate = None;
        egui::ScrollArea::vertical()
            .id_salt("chats")
            .stick_to_bottom(self.config.flag("auto_scroll"))
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let width = ui.available_width();
                let mut y = 0.0;
                let layout_key = (width.to_bits(), font_size.to_bits());
                let visible = viewport.expand(160.0);
                if self.entries.is_empty() {
                    ui.add_space(80.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(
                                if self.config.text("log_file_path").is_empty()
                                    && self.config.text("log_file_path2").is_empty()
                                {
                                    "ログファイルを選択"
                                } else {
                                    "新着を待っています"
                                },
                            )
                            .color(MUTED),
                        );
                        if ui.button("設定").clicked() {
                            self.settings = true;
                        }
                    });
                }
                let mut matched = 0;
                for entry in &mut self.entries {
                    if !search.is_empty()
                        && !entry.chat.message.to_lowercase().contains(&search)
                        && !entry.chat.user.to_lowercase().contains(&search)
                    {
                        continue;
                    }
                    matched += 1;
                    if entry.layout_key != layout_key {
                        let wrap = (width - 20.0).max(60.0);
                        let text_width = (wrap
                            - if self.config.flag("show_translation_buttons") {
                                50.0
                            } else {
                                0.0
                            })
                        .max(40.0);
                        let job = chat_line(
                            &entry.chat,
                            &self.config,
                            text_width,
                            ui.visuals().text_color(),
                        );
                        entry.height =
                            ui.fonts_mut(|f| f.layout_job(job).size().y).max(22.0) + 16.0;
                        if let Some(text) = &entry.translation {
                            entry.height += ui.fonts_mut(|f| {
                                f.layout(
                                    text.clone(),
                                    FontId::proportional(font_size),
                                    Color32::WHITE,
                                    wrap,
                                )
                                .size()
                                .y
                            }) + 8.0;
                        }
                        entry.layout_key = layout_key;
                    }
                    if y + entry.height < visible.top() || y > visible.bottom() {
                        ui.allocate_space(Vec2::new(width, entry.height));
                        y += entry.height;
                        continue;
                    }
                    let before = ui.cursor().top();
                    ui.push_id(entry.id, |ui| {
                        let fill = if ui.visuals().dark_mode {
                            Color32::from_rgb(23, 28, 36)
                        } else {
                            Color32::from_rgb(250, 251, 253)
                        };
                        egui::Frame::new()
                            .fill(fill)
                            .corner_radius(4)
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                let content_width = (width - 20.0).max(60.0);
                                let show_translate = self.config.flag("show_translation_buttons");
                                let text_width = (content_width
                                    - if show_translate { 50.0 } else { 0.0 })
                                .max(40.0);
                                ui.set_width(content_width);
                                ui.spacing_mut().interact_size.y = 22.0;
                                ui.spacing_mut().button_padding = egui::vec2(5.0, 1.0);
                                let hover_rect = egui::Rect::from_min_size(
                                    ui.cursor().min,
                                    Vec2::new(content_width, (entry.height - 16.0).max(22.0)),
                                )
                                .expand(6.0);
                                let hovered =
                                    ui.is_enabled() && ui.rect_contains_pointer(hover_rect);
                                let button_rect = egui::Rect::from_min_size(
                                    egui::pos2(ui.max_rect().right() - 40.0, ui.cursor().min.y),
                                    Vec2::new(40.0, 22.0),
                                );
                                ui.horizontal_top(|ui| {
                                    let job = chat_line(
                                        &entry.chat,
                                        &self.config,
                                        text_width,
                                        ui.visuals().text_color(),
                                    );
                                    let response = ui
                                        .allocate_ui_with_layout(
                                            Vec2::new(text_width, 0.0),
                                            egui::Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.set_min_width(text_width);
                                                ui.add(
                                                    egui::Label::new(job).wrap().selectable(true),
                                                )
                                            },
                                        )
                                        .inner;
                                    response.context_menu(|ui| {
                                        if ui.button("コピー").clicked() {
                                            ui.ctx().copy_text(entry.chat.message.clone());
                                            ui.close();
                                        }
                                        if ui.button("NGワードに追加").clicked() {
                                            ng = Some(entry.chat.message.clone());
                                            ui.close();
                                        }
                                    });
                                });
                                if show_translate
                                    && hovered
                                    && ui
                                        .put(
                                            button_rect,
                                            egui::Button::new(
                                                RichText::new(if entry.busy {
                                                    "···"
                                                } else {
                                                    "翻訳"
                                                })
                                                .size(11.0),
                                            )
                                            .frame(false)
                                            .sense(
                                                if entry.busy {
                                                    egui::Sense::hover()
                                                } else {
                                                    egui::Sense::click()
                                                },
                                            ),
                                        )
                                        .on_hover_text("このメッセージを翻訳")
                                        .clicked()
                                {
                                    translate = Some((entry.id, entry.chat.message.clone()));
                                }
                                if let Some(text) = &entry.translation {
                                    ui.add_space(6.0);
                                    ui.label(RichText::new(text).size(font_size).color(ACCENT));
                                }
                            });
                        ui.add_space(4.0);
                    });
                    let actual = ui.cursor().top() - before;
                    if (entry.height - actual).abs() > 0.5 {
                        entry.height = actual;
                        ui.ctx().request_repaint();
                    }
                    y += actual;
                }
                if matched == 0 && !search.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("該当するメッセージはありません").color(MUTED));
                    });
                }
            });
        if let Some(word) = ng {
            self.ng_word = word;
            self.tab = 4;
            self.settings = true;
        }
        if let Some((id, text)) = translate
            && let Some(s) = &self.services
        {
            if s.translate(id, text, &self.applied) {
                if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                    entry.busy = true;
                }
            } else {
                self.notice("翻訳の待機上限です");
            }
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive();
        self.style(ctx);
        if !self.events.is_empty() {
            ctx.request_repaint();
        }
        self.toolbar(ctx);
        self.update_banner(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(12),
            )
            .show(ctx, |ui| {
                self.chats(ui);
            });
        if self.settings {
            self.settings_ui(ctx);
        }
        if self.about {
            self.about_ui(ctx);
        }
        if self.update_detail.is_some() {
            self.update_details_ui(ctx);
        }
        if !self.status.is_empty() && Instant::now() < self.notice_until {
            ctx.request_repaint_after(self.notice_until.saturating_duration_since(Instant::now()));
            egui::Area::new(egui::Id::new("notice"))
                .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -18.0])
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style())
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.set_max_width(520.0);
                            ui.label(&self.status);
                        });
                });
        }
        if let Some(s) = &self.services {
            let dropped = s.dropped.load(Ordering::Relaxed);
            if dropped > 0 {
                egui::Area::new(egui::Id::new("dropped"))
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-12.0, -10.0])
                    .show(ctx, |ui| {
                        ui.small(format!("省略 {dropped}"))
                            .on_hover_text("待機上限に達した読み上げ・Webhookの件数");
                    });
            }
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.services.take();
        self.monitor.take();
    }
}

fn text(ui: &mut egui::Ui, c: &mut Config, key: &str, label: &str, password: bool) {
    ui.label(label);
    let mut value = c.text(key).to_owned();
    if ui
        .add(
            egui::TextEdit::singleline(&mut value)
                .password(password)
                .desired_width(370.0),
        )
        .changed()
    {
        c.set(key, value);
    }
}
fn toggle(ui: &mut egui::Ui, c: &mut Config, key: &str, label: &str) {
    let mut value = c.flag(key);
    if ui.checkbox(&mut value, label).changed() {
        c.set(key, value);
    }
}
fn number(
    ui: &mut egui::Ui,
    c: &mut Config,
    key: &str,
    label: &str,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
) {
    ui.horizontal(|ui| {
        ui.add_sized([100.0, 24.0], egui::Label::new(label));
        let mut value = c.number(key);
        if ui
            .add(egui::Slider::new(&mut value, range).step_by(step))
            .changed()
        {
            c.set(key, value);
        }
    });
}
fn choice(ui: &mut egui::Ui, c: &mut Config, key: &str, label: &str, options: &[(&str, &str)]) {
    ui.horizontal(|ui| {
        ui.add_sized([100.0, 24.0], egui::Label::new(label));
        let mut value = c.text(key).to_owned();
        egui::ComboBox::from_id_salt(key)
            .selected_text(
                options
                    .iter()
                    .find(|(v, _)| *v == value)
                    .map(|(_, l)| *l)
                    .unwrap_or(&value),
            )
            .show_ui(ui, |ui| {
                for (v, l) in options {
                    ui.selectable_value(&mut value, v.to_string(), *l);
                }
            });
        c.set(key, value);
    });
}
fn chat_line(chat: &Chat, config: &Config, width: f32, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    let size = config.number("font_size") as f32;
    let small = egui::TextFormat::simple(FontId::proportional((size - 3.0).max(10.0)), MUTED);
    if config.flag("show_timestamp") {
        job.append(
            &format!("[{}]  ", chat.timestamp.get(11..16).unwrap_or("")),
            0.0,
            small,
        );
    }
    let chat_color = parse_color(
        config.0["chat_colors"][&chat.kind]
            .as_str()
            .unwrap_or("#FFFFFF"),
    );
    if config.flag("show_chat_type") {
        job.append(
            &format!("[{}]  ", chat.kind),
            0.0,
            egui::TextFormat::simple(FontId::proportional((size - 3.0).max(10.0)), chat_color),
        );
    }
    job.append(
        &format!("{}: ", chat.user),
        0.0,
        egui::TextFormat::simple(FontId::proportional(size), chat_color),
    );
    job.append(
        &chat.message,
        0.0,
        egui::TextFormat::simple(FontId::proportional(size), color),
    );
    job
}

fn parse_color(s: &str) -> Color32 {
    let s = s.trim_start_matches('#');
    if s.len() == 6
        && let Ok(n) = u32::from_str_radix(s, 16)
    {
        return Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8);
    }
    Color32::LIGHT_GRAY
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(path: PathBuf) -> (App, crossbeam_channel::Sender<Event>) {
        let config = Config::default();
        let applied = Arc::new(config.clone());
        let (tx, events) = crossbeam_channel::bounded(4);
        (
            App {
                config,
                applied: applied.clone(),
                shared: Arc::new(RwLock::new(applied)),
                path,
                events,
                monitor: None,
                services: None,
                entries: VecDeque::new(),
                next_id: 1,
                status: String::new(),
                notice_until: Instant::now(),
                settings: true,
                tab: 0,
                ng_word: String::new(),
                search: String::new(),
                config_error: false,
                save_error: None,
                about: false,
                theme: String::new(),
                speakers: speakers::defaults(),
                speaker_search: String::new(),
                speaker_url: String::new(),
                speaker_loading: false,
                speaker_connected: false,
                detection: None,
                detected_logs: Default::default(),
                update_tracker: crate::updates::Tracker::detached(),
                update_available: None,
                update_detail: None,
                update_checking: false,
                updated_notice: false,
            },
            tx,
        )
    }
    #[test]
    fn offline_voicevox_keeps_choices_without_error_notice_and_can_reconnect() {
        let (mut app, tx) = fixture(PathBuf::new());
        app.status = "既存の通知".into();
        app.speaker_url = app.config.text("voicevox_url").into();
        app.speaker_loading = true;
        app.speaker_connected = true;
        let count = app.speakers.len();
        let selected = app.config.text("voicevox_character").to_owned();
        tx.send(Event::Speakers(
            app.speaker_url.clone(),
            Err("connection refused".into()),
        ))
        .unwrap();
        app.receive();
        assert_eq!(app.status, "既存の通知");
        assert!(!app.speaker_loading);
        assert!(!app.speaker_connected);
        assert_eq!(app.speakers.len(), count);
        assert_eq!(app.config.text("voicevox_character"), selected);
        assert!(count > 0);
        tx.send(Event::Speakers(
            app.speaker_url.clone(),
            Ok(vec![Speaker {
                name: "起動後の候補".into(),
                styles: vec!["通常".into()],
            }]),
        ))
        .unwrap();
        app.receive();
        assert!(app.speaker_connected);
        assert_eq!(app.speakers[0].name, "起動後の候補");
        assert_eq!(app.status, "既存の通知");
    }
    #[test]
    fn automatic_update_failures_are_quiet_and_disabled_checks_are_ignored() {
        let (mut app, tx) = fixture(PathBuf::new());
        app.status = "既存の通知".into();
        app.update_checking = true;
        tx.send(Event::Updates(Err("offline".into()), false))
            .unwrap();
        app.receive();
        assert_eq!(app.status, "既存の通知");
        assert!(!app.update_checking);
        assert!(app.update_available.is_none());
        let mut config = Config::default();
        config.set("check_for_updates", false);
        app.applied = Arc::new(config);
        tx.send(Event::Updates(
            Ok(Some(crate::updates::Update {
                version: "9.0.0".into(),
                url: crate::updates::RELEASES.into(),
                notes: String::new(),
            })),
            false,
        ))
        .unwrap();
        app.receive();
        assert!(app.update_available.is_none());
        assert_eq!(app.status, "既存の通知");
        tx.send(Event::Updates(Err("manual failure".into()), true))
            .unwrap();
        app.receive();
        assert_eq!(app.status, "manual failure");
    }
    #[test]
    fn save_failure_preserves_live_settings_and_can_retry() {
        let root = std::env::temp_dir().join(format!(
            "poechat-save-ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let blocked = root.join("blocked");
        std::fs::write(&blocked, b"fixture").unwrap();
        let (mut app, _tx) = fixture(blocked.join("settings.json"));
        app.config.set("font_size", 24);
        assert!(!app.apply(true));
        assert!(app.settings);
        assert!(app.save_error.is_some());
        assert_eq!(app.applied.number("font_size"), 16.0);
        assert_eq!(app.config.number("font_size"), 24.0);
        std::fs::remove_file(&blocked).unwrap();
        std::fs::create_dir(&blocked).unwrap();
        assert!(app.apply(true));
        assert!(app.save_error.is_none());
        assert_eq!(app.applied.number("font_size"), 24.0);
        assert_eq!(Config::load(&app.path).unwrap().number("font_size"), 24.0);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
}
