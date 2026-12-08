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

## 更新・不具合報告

新しいRust版がある場合はアプリ内で通知します。配布ページからZIPをダウンロードし、展開して更新してください。起動時の確認は設定でOFFにできます。

不具合は[Issues](https://github.com/ochi3/PoEChatTool/issues)へ、再現手順と「このアプリについて」からコピーした診断情報を添えて報告してください。設定ファイル、APIキー、Webhook URL、個人情報を含むチャットログは添付しないでください。

## ソースからビルド

Windows用Rust MSVCツールチェーンとVisual Studio C++ビルドツールを用意し、PowerShellで実行します。

```powershell
.\build.ps1 -Test
```

公開用ZIPの作成は `.\package.ps1`。生成されたexe・ZIP・個人設定はGitに含めません。旧Python版向けの更新情報 `update.json` は互換性のため維持しています。

## ライセンス

[MIT License](https://github.com/ochi3/PoEChatTool/blob/main/LICENSE) © 2025 ochi3。依存ライブラリの表記は配布ZIP内の `THIRD_PARTY_NOTICES.txt` に含まれます。VOICEVOX本体と音声ライブラリは同梱しません。使用するエンジン・キャラクターの利用規約も確認してください。