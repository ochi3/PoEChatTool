# ぽえちゃっと

Path of Exile / Path of Exile 2のチャットを、見やすく表示・翻訳・読み上げするWindows用アプリです。Rust版としてリニューアルしました。

## ダウンロードと起動

1. [Releases](https://github.com/ochi3/PoEChatTool/releases)からRust版の `poechat-<バージョン>-windows-x64.zip` をダウンロードします。
2. ZIPを展開し、`ぽえちゃっと.exe` を起動します。Pythonのインストールは不要です。
3. PoEを起動し、「設定」→「基本」でログの検出結果を確認して保存します。見つからない場合はゲームの `logs/Client.txt` を指定してください。

チャット受信を有効にすると、その時点以降のメッセージを表示します。対象はWindows 64bitです。

## 主な機能

- PoE / PoE2のログ自動検出・同時受信
- 時刻・名前・本文をまとめたコンパクトな表示、検索・本文コピー
- メッセージにカーソルを合わせて翻訳。Google翻訳、DeepL、Google Cloud Translationに対応
- Windows音声・VOICEVOXで読み上げ。キャラクター・スタイルの選択とエンジンの自動起動
- ダーク / ライトテーマ、文字サイズ・チャット色・表示フィルターの設定
- NGワード、読み上げフィルター、Discord Webhook
- 新しいRust版の公開通知と変更履歴の表示

初期設定はダークテーマ、時刻表示ON、チャット種別表示OFFです。

## 設定と引き継ぎ

旧Python版の設定は初回起動時に取り込みます。「設定」→「設定を取り込む」から手動で指定することもできます。取り込み元は変更しません。

設定は `%APPDATA%\PoEChatToolRust` に保存します。APIキーとWebhook URLはWindowsのユーザー単位で暗号化します。別のPCやWindowsユーザーに移す場合は再入力してください。

VOICEVOXを使う場合はエンジンを別途用意してください。DeepL / Google Cloudには自身のAPIキーが必要です。翻訳時には本文を選択したサービスへ送信します。APIキー不要のGoogle翻訳は非公式方式のため、サービス側の変更で使えなくなる場合があります。

詳しい操作・設定保護・ビルド手順は[利用・開発ガイド](https://github.com/ochi3/PoEChatTool/blob/main/docs/GUIDE.md)、対応上の制限は[既知の制限](https://github.com/ochi3/PoEChatTool/blob/main/KNOWN_ISSUES.md)を参照してください。

## VOICEVOXで読み上げる

VOICEVOXは、ずんだもんなどのキャラクターの声で文章を読み上げる音声合成ソフトです。ぽえちゃっととは別にインストールして使用します。

### 導入手順

1. [VOICEVOX公式サイト](https://voicevox.hiroshiba.jp/)からWindows版をダウンロードします。**ぽえちゃっととの連携にはZIP版を推奨します。** 展開先とエンジンの実行ファイルを確認しやすくなります。
2. ZIPを任意の保存先にすべて展開します。ZIP内から直接実行せず、展開したフォルダーを使用してください。初回は[公式の導入手順](https://voicevox.hiroshiba.jp/how_to_use/)に従ってVOICEVOXを起動します。
3. ぽえちゃっとの「設定」→「音声」で、読み上げエンジンを **VOICEVOX** に変更します。
4. 接続URLは、通常は `http://127.0.0.1:50021` のままで使用できます。
5. キャラクター一覧の「更新」を押し、好きなキャラクターとスタイルを選びます。
6. 設定を保存し、メイン画面の「読み上げ」を有効にします。

### 自動起動する場合

ぽえちゃっとと同時に起動する場合は「ぽえちゃっと起動時に起動」をONにして保存します。次回の起動から有効になり、既に起動している場合はそのまま接続します。読み上げ時だけ起動する場合は「必要なときに自動起動」をONにします。

「実行ファイル」を設定するには、「実行ファイル」の「参照」から、VOICEVOXのインストール先にある次のファイルを指定します。

```text
VOICEVOX/vv-engine/run.exe
```

VOICEVOX本体の画面を開かず、読み上げに必要なエンジンを起動します。最初の読み上げ時は、起動が完了するまで少し時間がかかる場合があります。インストール先やバージョンによって、フォルダー構成が異なる場合があります。

### 音声が出ない・キャラクターが見つからない場合

- VOICEVOXの起動が完了してから、キャラクター一覧を更新してください。
- 接続URLや、選択したキャラクター・スタイルを確認してください。
- 読み上げ対象のチャット種別と音量設定を確認してください。
- VOICEVOXに接続できない場合は、Windows標準音声に切り替えて読み上げます。

### 配信・動画などでの利用

VOICEVOXと各キャラクターの利用規約を確認し、必要なクレジットを記載してください。表記例は `VOICEVOX:ずんだもん` です。詳しくは[公式の利用規約](https://voicevox.hiroshiba.jp/term/)を参照してください。

## 更新・不具合報告

新しいRust版がある場合はアプリ内で通知します。配布ページからZIPをダウンロードし、展開して更新してください。起動時の確認は設定でOFFにできます。

不具合は[Issues](https://github.com/ochi3/PoEChatTool/issues)へ、再現手順と「このアプリについて」からコピーした診断情報を添えて報告してください。設定ファイル、APIキー、Webhook URL、個人情報を含むチャットログは添付しないでください。

## ソースからビルド

Windows用Rust MSVCツールチェーンとVisual Studio C++ビルドツールを用意し、PowerShellで実行します。

```powershell
cargo test --locked
cargo build --release --locked
```

実行ファイルは `target/release/poe-chat-rust.exe` に生成されます。生成されたexe・ZIP・個人設定はGitに含めません。旧Python版向けの更新情報 `update.json` は互換性のため維持しています。

## ライセンス

[MIT License](https://github.com/ochi3/PoEChatTool/blob/main/LICENSE) © 2025 ochi3。依存ライブラリの表記は配布ZIP内の `THIRD_PARTY_NOTICES.txt` に含まれます。VOICEVOX本体と音声ライブラリは同梱しません。使用するエンジン・キャラクターの利用規約も確認してください。
