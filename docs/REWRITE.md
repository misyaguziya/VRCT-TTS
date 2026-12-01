# VRCT-TTS Tauri 2 + Rust 作り直し — 設計メモ

作業ブランチ: `feature/tauri-rewrite`。Python 版 (`main.py` ほか) と spike/ は P3b で削除済み (必要なら f64d382 以前の履歴を参照)。
UI モック: https://claude.ai/artifact/TLod71pmUne3m2i6tjjQn9 (メイン / 初回セットアップ / 設定)

## 決定事項
- Tauri 2 + Rust。UI は React 18 + Vite + jotai、VRCT 本体 (`D:\WORKSPACE\WORK\VRChatProject\VRCT`) の
  `src-ui/views/app/_index_css/{variables,root,reset}.css` と `locales/` の i18n 方式を流用し見た目を揃える。
- STT は VRCT 本体。VRCT-TTS は VRCT の WebSocket (既定 `ws://127.0.0.1:2231` = VRCT config.py の WEBSOCKET_PORT、`?token=`) を購読する TTS 専用。
- VOICEVOX は voicevox_core 0.17.1 を内蔵 (git 依存, `load-onnxruntime`)。onnxruntime / 辞書 / VVM は初回にダウンロード
  してアプリデータフォルダへ。クレジット「VOICEVOX:キャラ名」を常時表示 (規約上必須)。
- 多言語 (日本語以外) は Google translate_tts を reqwest で取得し symphonia でデコード (P3)。
- 「ボイチェン」= 読み上げ型: 自分の発話 (SENT) を VOICEVOX の声で仮想マイク (VB-Cable 等) へ出す。

## P0 で確認済み (spike/、P3b で削除)
- `voicevox_core = { git = "https://github.com/VOICEVOX/voicevox_core", tag = "0.17.1", features = ["load-onnxruntime"] }`
  cold build 約13分。rubato 5.1 は `audioadapter-buffers = "5"` を直接依存に要追加。
- 同梱物: voicevox_onnxruntime.dll 12.3MB / open_jtalk 辞書 103MB / 1 VVM 約60MB。
- ロード ~1.5s (起動時に1回、バックグラウンド)。合成は音声長の 0.27〜0.4 倍 (CPU)。2回目以降も速くならない。
- `blocking::Synthesizer<OpenJtalk>` / `VoiceModelFile` / `cpal::Device` は Send+Sync。`Onnxruntime::load_once` はプロセス内1回。
- 全デバイス既定 48kHz/2ch/F32。合成は 24kHz mono → rubato で出力先レートへ (~1ms)。cpal `Stream` は専用スレッドで所有。
- デバイスは `id()` で保存 (名前部分一致は "CABLE Input" と "CABLE In 16ch" を取り違える)。

## アーキテクチャ (src-tauri/src)
| module | 役割 |
|---|---|
| `ws.rs` | tokio-tungstenite で VRCT に接続、指数バックオフ自動再接続 (1→30s)、状態を event 通知 |
| `router.rs` | 受信 JSON → 各 Route に一致すればテキスト+言語を決めて合成キューへ |
| `tts.rs` | voicevox_core。合成専用スレッド1本 (同一モデルは同時合成不可)。文単位で分割合成し最初の音を早める |
| `audio.rs` | 出力デバイスごとの再生スレッド。再生キュー、音量、skip/stop、rubato 変換 |
| `models.rs` | 初回ダウンロード (GitHub Releases 固定 URL + SHA-256 検証: onnxruntime/dict/VVM) + 進捗 event、VVM カタログ |
| `config.rs` | `config.json` (アプリデータフォルダ)。旧 Python 版 config.json からの移行 |
| `google.rs` | 日本語以外: Google translate_tts (gTTS と同じ非公式エンドポイント) を取得し symphonia で mp3 デコード。VRCT 言語名→コード表 |
| `dict.rs` | 読み方辞書 `user_dict.json` (アプリデータフォルダ) の読み書きと voicevox_core UserDict への変換 |

パイプライン: 受信 → router → [合成キュー] → tts スレッド → [再生キュー per route] → audio。
合成と再生を分け、再生中に次の文を合成する。

## データ型 (Rust serde ⇔ TS は camelCase)
```ts
type MsgType = "SENT" | "RECEIVED" | "CHAT";
type Voice = { engine: "voicevox"; styleId: number } | { engine: "google" };
type Route = {
  id: string;               // "voice_changer" | "reader" | 任意
  name: string;
  enabled: boolean;
  types: MsgType[];         // voice_changer=["SENT"], reader=["RECEIVED"]
  text: "source" | "translation";  // source=message, translation=translation[0]
  voice: Voice;             // 日本語テキスト用。日本語以外は google にフォールバック (voice=google なら全言語 Google)
  outputs: string[];        // cpal device id。[0]=主出力, [1]=モニター(任意)。空配列 = OS の既定デバイス (変更に追従)
  volume: number;           // 0..1
  speed: number;            // 0.5..2.0 (voicevox speedScale)
};
type Device = { id: string; name: string; isVirtual: boolean; sampleRate: number; isDefault: boolean };
type LogItem = { id: number; routeId: string; text: string; status: "queued"|"synthesizing"|"playing"|"done"|"skipped"|"error"; error?: string };
type Connection = { state: "disconnected"|"connecting"|"connected"|"reconnecting"|"forbidden"; url: string };
type Engine = { state: "notInstalled"|"downloading"|"loading"|"ready"|"error"; message?: string };
type DictWord = { surface: string; pronunciation: string; accentType: number; priority: number }; // 読みはカタカナ、priority 0..10
type VoiceModel = { vvm: string; installed: boolean; sizeBytes?: number;
  characters: { name: string; styles: { id: number; name: string }[] }[] };
```

## Tauri commands (invoke)
| command | 引数 → 戻り値 |
|---|---|
| `get_state` | → `{ connection, engine, routes, log, wsUrl, hasToken, credits: string[], language }` (language 空 = UI が OS ロケールから ja/en) |
| `set_language` | `{ language }` → () (ja / en / ko / zh-Hant / zh-Hans) |
| `get_dict` | → `DictWord[]` |
| `save_dict_word` | `{ index?, word }` → `DictWord[]` (index 無し=追加。core の検証エラー文をそのまま返す。保存後エンジンへ適用) |
| `delete_dict_word` | `{ index }` → `DictWord[]` |
| `set_connection` | `{ url, token? }` → () (保存して再接続。ws:// のみ (TLS feature 無し)。URL 内の `?token=` は ws_token へ移して URL から外す) |
| `connect` / `disconnect` | → () |
| `list_devices` | → `Device[]` |
| `list_voice_models` | → `VoiceModel[]` |
| `download_voice_models` | `{ vvms: string[] }` → () (進捗は event。足りないエンジン一式も DL。完了/失敗後にエンジン再ロード) |
| `reload_engine` | → () (エンジン読み直し。ロード失敗からの再試行) |
| `get_terms` | → `{ models, onnxruntime }` (規約本文) |
| `open_url` | `{ url }` → () (https のみ、既定ブラウザ) |
| `save_route` / `delete_route` | `Route` / `{ id }` → () |
| `speak` | `{ text, routeId, preview? }` → () (手入力読み上げ。preview=true は試聴: ルートの声で既定デバイスへ) |
| `skip` / `stop_all` | → () |
| `test_tone` | `{ deviceId }` → () |

## Events (emit, payload)
`connection` Connection / `engine` Engine / `log` LogItem (upsert by id) / `download_progress` `{ file, done, total }`

`devices_changed` は発行しない (P2 で不要と判断): UI が設定画面・メインを開いたときとウィンドウ focus 時に `list_devices` を取り直す。
抜き差しの即時反映が要るなら Rust 側で IMMNotificationClient 等を購読して足す。

## VRCT メッセージ (受信)
`{"type":"SENT|RECEIVED|CHAT","message":"原文","translation":["訳文",...],"src_languages":{"1":{"language":"Japanese",...}},"dst_languages":{"1":{...}},"transliteration":...}`
html エスケープされているので unescape し、1000 文字で切る。言語: text=source → src_languages["1"].language。
text=translation → dst_languages "1".."3" と translation[0..3] が対応。声が voicevox なら Japanese の位置を優先 (旧 main.py と同じ)、無ければ "1"/translation[0]。
WebSocket は 1 MiB を超えるメッセージ/フレームを受けない。

## フェーズ
- P0 ✅ リスク検証 (spike/。P3b で削除)
- P1 Tauri 雛形 + Rust コア (ws/router/tts/audio/config) + 最小 UI で end-to-end
  - モデル類は環境変数 `VRCT_TTS_VV_DIR` (無ければ `<app_data>/voicevox`) から読む。`list_voice_models` は読み込み済みモデルのみ返す。
    `download_voice_models` は未実装エラー、`devices_changed` は未発行 (P2)。日本語以外・google は LogItem error "P3" (P3a で実装)。
  - 旧 Python 版 config.json は exe と同じフォルダにあれば移行 (ws_url/ws_token/speaker_id/volume/speed/play_source。デバイス index は移さない)。
- P2 ✅ UI 本実装 (モック準拠) + 初回セットアップ + models.rs ダウンロード
  - UI: `src-ui/views/{main,settings,setup,common}/*.jsx` + `*.module.css` (sass は入れず Vite 標準の CSS Modules + ネイティブ nesting)。
    文言は `src-ui/texts.js` に集約 (P3a で5言語化)。設定は 接続 / 声とエンジン / 出力デバイス / クレジット・規約 (辞書・表示言語は P3a)。
    手入力「話す」は voice_changer ルート (無ければ先頭) で読む。ルート追加 UI は P3a。
  - セットアップは Engine.state = notInstalled で自動表示。1 接続 → 2 VVM 選択 + 規約2つ同意 → DL → ready で 3 出力先。
    3 で、ルートの声がインストール済みに無ければ最初の声へ寄せる。
  - DL (models.rs): 公式ダウンローダ exe は使わず、voicevox_core 0.17.1 crates/downloader と同じ版・配置を GitHub Releases の直 URL から取る。
    | 対象 | URL | bytes |
    |---|---|---|
    | onnxruntime | onnxruntime-builder `voicevox_onnxruntime-1.17.3/voicevox_onnxruntime-win-x64-1.17.3.tgz` → `onnxruntime/` (先頭ディレクトリを剥がす) | 4,650,448 |
    | 辞書 | r9y9/open_jtalk `v1.11.1/open_jtalk_dic_utf_8-1.11.tar.gz` → `dict/` | 23,646,843 |
    | VVM | voicevox_vvm `0.17.1/{0..25}.vvm` → `models/vvms/` (トーク用のみ。s0=ソング・n0=Nemo は対象外) | 57.6〜67.3MB |
    | README/TERMS | voicevox_vvm `0.17.1/README.txt`, `TERMS.txt` → `models/` | 27,621 / 15,990 |
    すべて SHA-256 を定数で持ち検証 (VVM・README・TERMS は Releases API の `digest`、ORT/辞書は digest が無いので実 DL の sha256)。
    `.part` に書いて検証後 rename、tgz は `<dest>.part/` に展開してから rename。失敗時は中途ファイルを消す。キャンセル無し。
    VVM→キャラ名は README.txt のトーク表をパース (DL 前は直 URL から取得してメモリにキャッシュ)。サイズは定数表。GitHub API は叩かない。
    ONNX Runtime の規約本文は Releases 本文から写した定数 (`models::ORT_TERMS`)。
  - tts スレッドは `Cmd::{Synth, Reload}` を受ける。is_installed でなければ engine=notInstalled。DL 完了 (失敗含む) 後に Reload。
  - P1 レビュー対応 (P2 範囲): CSP 設定 (`csp` / dev 用 `devCsp`)、デバイス列挙・ファイル IO を伴う command (set_connection / list_devices /
    save_route / delete_route / test_tone) は async + spawn_blocking、DL は async。
  - P1 レビュー対応 (P2 後):
    - 再生失敗は LogItem error: デバイスが開けない (5s タイムアウト) / resample 失敗 / cpal ストリームエラーで再生スレッド終了時、
      再生キューと未処理 Clip を全部 error にする (`PlayEvent::Failed`)。終了スレッドは自分の map エントリを先に外す (世代番号で判定)。
    - tts: run_job の panic は catch_unwind で項目 error、スレッド自体が死んだら engine=error。途中の文で失敗したら cancel を立てて前の文も止める。
    - 合成待ち (queued) は 10 件まで、超えたら古いものから skipped。LOG_CAP (200) で捨てる未完了項目は cancel。skip は再生中の最古1件。
    - config.json: 欠損フィールドは既定値 (`#[serde(default)]`)、壊れていたら `config.json.<unix秒>.bak` へ退避、退避も読みもできなければ
      既定値で起動して保存しない。保存は tmp に write_all→sync_all→rename。setup での保存失敗は警告のみ。
    - 旧版移行は旧挙動を保つ: voice_changer 相当ルートを types=[SENT,CHAT]、enabled=play_source||play_dest、text は play_source 優先、reader は off。
    - URL: 貼り付け URL に非空 token があれば設定の token は付けない。token は #fragment の前に付け、表示 (UI/event/ログ) からは除く。
    - クレジットは models/TERMS.txt の `## キャラ名` 節の「VOICEVOX:…」表記 (もち子さん等は名前と違う)。TERMS が無ければ既知の差分表。
- P3a ✅ Google TTS、読み方辞書、ルート追加/削除、試聴、i18n 5言語
  - 声の決定 (lib.rs enqueue): 言語が空 (手入力) は日本語扱い。voicevox の声 かつ 日本語 → VOICEVOX、それ以外 → Google (`google::lang_code`、
    表に無い言語は LogItem error "unsupported language")。Google は VOICEVOX エンジン未導入でも読める。速さ (speed) は Google に効かない。
  - Google: `https://translate.google.com/translate_tts?ie=UTF-8&client=tw-ob&tl=..&q=..`。文分割 → 100 文字超は最後の空白/読点 (無ければ文字数) で切り、
    1チャンクずつ tts スレッドで取得 (async を block_on、接続 10s/全体 20s)。mp3 は 24kHz mono を実レートのまま Clip に渡す。
    429 / ネットワーク / 400・404 (言語非対応の可能性) は項目 error に明示。symphonia `=0.5.5` (mp3 のみ)。
    将来案: Google が使えない環境向けに Windows OneCore (SAPI) へのフォールバック (未実装)。
  - 読み方辞書: `user_dict.json` は独自の配列 JSON (`DictWord[]`、UUID なし・index で編集)。保存は config と同じ tmp→fsync→rename、壊れていたら `.bak` 退避。
    適用は `UserDict` を毎回組み直して `synth.text_analyzer().use_user_dict()` (エンジンロード時と `Cmd::ApplyDict`)。品詞は固有名詞固定。
    表記の空・制御文字は自前で弾き、読み (カタカナ・捨て仮名) / アクセント (≤ モーラ数) / 優先度 (≤10) は core の検証文を UI に出す。
  - ルート: メイン「＋ ルートを追加」で名前・types を選んで作成 (id `route_<base36 時刻>`、声・音量・速さは reader から引き継ぐ)。既定2本以外は削除可。
  - i18n: `src-ui/texts.js` に5言語の辞書、`store.js` の `langAtom` (config.language、空なら navigator.language が ja→ja、他→en) と `useT()`。
    既定2ルートの名前は config に日本語で入っているので、名前を変えていなければ表示言語の名前で出す (`routeName`)。キャラ名・クレジットは翻訳しない。
  - 設定は 接続 / 声とエンジン / 読み方辞書 / 出力デバイス / 表示・言語 / クレジット・規約。声選択に「Google (すべての言語)」と試聴ボタン、
    下に「日本語: キャラ名 / 他言語: Google」。試聴の定型文は表示言語によらず日本語。
- P3b ✅ NSIS + GitHub Actions、Python 版と spike/ 削除、README
  - バージョン 2.0.0 (package.json / src-tauri/Cargo.toml / tauri.conf.json の3箇所)。
  - bundle は NSIS のみ、`installMode: currentUser` (管理者権限不要、`%LOCALAPPDATA%\VRCT-TTS` へ)、言語 Japanese/English。
    旧版 config.json の自動移行は exe と同じフォルダにある場合のみなので、インストーラー版では手でコピーしない限り移行されない (README に記載)。
  - `.github/workflows/release.yml`: `v*` タグ push → windows-latest、Node 22 + Rust stable、Swatinem/rust-cache、npm ci → tauri build →
    `bundle/nsis/*-setup.exe` を softprops/action-gh-release@v2 で Release に添付。タグと version 3箇所の一致を先に検査。
    voicevox_core の git 取得は `CARGO_NET_GIT_FETCH_WITH_CLI=true`。
  - fonts/ (旧 UI 用 Noto Sans JP) は新 UI で未使用のため削除。img/ はアイコン元として残す。
