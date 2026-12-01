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
| `speech.rs` | speech.cpp (speech.dll) のローカル TTS: Qwen3-TTS 0.6B / Irodori-TTS。libloading で実行時ロード、モデルごとのワーカー、声の決定 (`choose`)、DL |
| `voices.rs` | Irodori の参照声 (アプリデータ `voices/`): WAV 検証・同意日時つきの保存・削除 |

パイプライン: 受信 → router → [合成キュー] → tts スレッド → [再生キュー per route] → audio。
合成と再生を分け、再生中に次の文を合成する。

## データ型 (Rust serde ⇔ TS は camelCase)
```ts
type MsgType = "SENT" | "RECEIVED" | "CHAT";
type Voice = { engine: "voicevox"; styleId: number } | { engine: "google" }
  | { engine: "speech"; model: "qwen3-0.6b" | "irodori-mf"; voice: string; instructions?: string };
  // speech: voice = Qwen の話者名 / Irodori は "none" (声質お任せ) か参照声の id。instructions は Irodori の声質の文章指定
type Route = {
  id: string;               // "voice_changer" | "reader" | 任意
  name: string;
  enabled: boolean;
  types: MsgType[];         // voice_changer=["SENT"], reader=["RECEIVED"]
  text: "source" | "translation";  // source=message, translation=translation[0]
  voice: Voice;             // 日本語テキスト用。日本語以外は Qwen (導入済み・準備OK) か Google (voice=google なら全言語 Google)
  outputs: string[];        // cpal device id。[0]=主出力, [1]=モニター(任意)。空配列 = OS の既定デバイス (変更に追従)
  volume: number;           // 0..1
  speed: number;            // 0.5..2.0 (voicevox speedScale)
};
type Device = { id: string; name: string; isVirtual: boolean; sampleRate: number; isDefault: boolean };
type LogItem = { id: number; routeId: string; msgType?: MsgType; text: string; status: "queued"|"synthesizing"|"playing"|"done"|"skipped"|"error"; error?: AppError };
  // msgType = VRCT の発話の種別 (手入力・試聴は無し)
type AppError = { code: string; message: string; arg?: string };
  // code = error.rs の Code (snake_case、UI は texts.js の errors で表示言語に引く。未知・"unknown" は message)。message = 英語原文、arg = 埋める値 (言語名・声の名前)
type Connection = { state: "disconnected"|"connecting"|"connected"|"reconnecting"|"forbidden"; url: string };
type Engine = { state: "notInstalled"|"downloading"|"loading"|"ready"|"error"; message?: AppError };
type DictWord = { surface: string; pronunciation: string; accentType: number; priority: number }; // 読みはカタカナ、priority 0..10
type SpeechEngine = { model: "qwen3-0.6b" | "irodori-mf";
  state: "notInstalled"|"downloading"|"idle"|"loading"|"warming"|"ready"|"unavailable"|"error"; message?: AppError };
type SpeechInfo = { gpu?: string; runtimeInstalled: boolean; engines: SpeechEngine[]; qwenSpeakers: string[] };
type RefVoice = { id: string; name: string; consentAt: number };  // consentAt = 同意した UNIX 秒
type VoiceModel = { vvm: string; installed: boolean; sizeBytes?: number;
  characters: { name: string; styles: { id: number; name: string }[] }[] };
```

## Tauri commands (invoke)
エラーはすべて `AppError` で reject する (コードを付けたものは `error::coded()`、それ以外は code "unknown")。
| command | 引数 → 戻り値 |
|---|---|
| `get_state` | → `{ connection, engine, routes, log, wsUrl, hasToken, credits: string[], language, speech: SpeechInfo }` (language 空 = UI が OS ロケールから ja/en) |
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
| `download_speech_model` | `{ model }` → () (speech.dll が無ければそれも。LICENSE 本文は内蔵のものを書き出す。進捗は download_progress。終わったら導入状態を調べ直してロード) |
| `get_speech_licenses` | → `{ name, license, url, text? }[]` (speech.cpp・ggml (nyosegawa/ggml@2e03212)・Qwen3-TTS・Irodori・Semantic-DACVAE-Japanese-32dim・DACVAE。text = 内蔵の本文) |
| `cancel_speech_download` | → () (DL 中のファイルを消して中断) |
| `delete_speech_model` | `{ model }` → () (ワーカーで解放してから gguf を消す) |
| `reload_speech` | → () (解放して読み直す。speech.dll の読み直しも) |
| `list_reference_voices` | → `RefVoice[]` |
| `add_reference_voice` | raw body = WAV bytes、header `x-name` (encodeURIComponent) / `x-consent: 1` → `RefVoice[]` |
| `delete_reference_voice` | `{ id }` → `RefVoice[]` |

## Events (emit, payload)
`connection` Connection / `engine` Engine / `log` LogItem (upsert by id) / `download_progress` `{ file, done, total }` / `speech` SpeechInfo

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
- P4 ✅ speech.cpp によるローカル TTS (Qwen3-TTS 0.6B / Irodori-TTS v4.1-Small-MF、GPU)
  - 構成: `speech.rs` が `<app_data>/speech/speech.dll` を **libloading で実行時ロード** (`#[link]` は禁止: speech.dll / vulkan-1.dll が無い PC でも
    アプリは起動し、ローカル TTS だけ unavailable になる)。C API 4.x (`speech_api_version_major() == 4`) と GPU/iGPU デバイスがあることを確認し、
    無ければ unavailable + 理由。FFI は speech.h から必要な関数だけ手書き (マクロで関数ポインタ表)。文字列・パスは UTF-8。
  - モデルごとにワーカースレッド1本 + チャネル (`Load` / `Unload(ack)` / `Synth` / `AddVoice`)。ロード・合成・解放はワーカーだけが行い、
    free は request → model の順。tts スレッドは `Speaker::Speech` の文ごとに `Speech::synth` でワーカーの結果を待つ (ストリーミング再生はしない)。
  - 配布物 (URL・サイズ・SHA-256 固定、`.part` → 検証 → rename、失敗・中断時は中途ファイルを消す。
    `*.part` の掃除は起動時だけ (DL 中の `.part` を消さないよう refresh ではしない)):
    | 対象 | URL | bytes | SHA-256 |
    |---|---|---|---|
    | speech.cpp v0.11.3 | nyosegawa/speech.cpp `releases/download/v0.11.3/speech-0.11.3-windows-x64-vulkan.zip` → `speech.dll` だけ取り出す | 29,738,369 (dll 45,548,032) | `a62eb1f1…f865` (dll `d1be90b9…0225`) |
    | Qwen3-TTS 0.6B Q8_0 (Apache-2.0) | `huggingface.co/sakasegawa/Qwen3-TTS-12Hz-0.6B-CustomVoice-GGUF/resolve/fd9df936…/Qwen3-TTS-12Hz-0.6B-CustomVoice-Q8_0.gguf` → `models/` | 1,213,534,464 | `f606ea39…8cc6` |
    | Irodori v4.1-Small-MF Q8_0 (MIT + 倫理条件) | `huggingface.co/sakasegawa/Irodori-TTS-v4.1-Small-MF-GGUF/resolve/9db7da1b…/Irodori-TTS-866M-MF-v4.1-Q8_0.gguf` → `models/` | 1,207,133,984 | `2d161b0b…086a` |
    HF は `resolve/main` ではなく repo のコミットに固定 (HF API の `sha`。X-Linked-ETag が上の SHA-256 と一致することを確認済み)。
    ライセンス本文 (speech.cpp v0.11.3 と nyosegawa/ggml@2e03212 の LICENSE。配布 zip に無い) は `src-tauri/licenses/` に置いて `include_str!` し、
    DL 時に `speech/LICENSE-*.txt` に書き出す (ネットからは取らない)。Irodori の gguf には音声コーデック Semantic-DACVAE-Japanese-32dim (MIT、
    facebookresearch/dacvae (Apache-2.0) 由来) も入っている。一覧は `speech::LICENSES` / `get_speech_licenses`。
    完全な値は `speech.rs` の定数。zip は中央ディレクトリを読む最小実装 (`zip_entry`、stored/deflate のみ。zip crate 2.4 は deflate の展開だけを選べず zopfli まで入るので見送り)。展開は `take(dll サイズ+1)` で打ち切る。
    導入済み = サイズ一致 + `<file>.sha256` の印。DL したものは検証済みなので印を書くだけ。印が無い (開発時に spike の gguf を手で置いた) ファイルは
    起動時に一度だけ SHA-256 を取って印を書く (debug ビルドだと 1.2GB で約 1.5 分)。印が無いと起動のたびに 2.4GB をハッシュすることになるので残している。
    speech.dll だけが消えた・壊れたときは unavailable になり、DL ボタンで dll だけを取り直せる。
  - 声の決定 (`speech::choose`、lib.rs enqueue): 声が Google → 全言語 Google。日本語 (空含む) → ルートの声 (VOICEVOX / Irodori / Qwen、
    speech のモデルが使えなければ Google)。日本語以外 → Qwen が使え、Qwen の言語 (de/en/es/fr/it/ja/ko/pt/ru/zh。VRCT の Chinese Simplified/Traditional → zh、
    Cantonese は対象外) なら Qwen、話者はルートで Qwen の話者を選んでいればそれ、無ければ en→ryan / zh→serena / ko→sohee / ja→ono_anna / 他→ryan。それ以外は Google。
    「使える」= ready のときだけ。ロード中 (loading/warming)・未準備は、ルート自身の声でも Google で読む (ワーカーのキューで待たせると
    tts スレッドごと最大 ~67 秒止まり、他ルートの VOICEVOX / Google も stop_all も効かなくなるため)。
    削除済みの参照声 (モデルには残る) は enqueue で error。訳文の日本語優先 (router) は VOICEVOX と Irodori (`Voice::japanese_only`)。
    save_route は Qwen の話者名を `QWEN_SPEAKERS` で検証する。
  - ライフサイクル: `speech::needed` = 有効なルートが声として選んでいるモデル (常に読み込む)。VOICEVOX だけの人には Qwen を読み込まない
    (VRAM 1.2〜1.5GB と起動ごとの warm-up が VRChat の GPU と競合するため)。日本語以外の自動切り替え (VOICEVOX / Irodori のルートの Qwen) や
    オフのルートの試聴は、`choose` がそのモデルを使おうとした時点 (`Speech::usable`) で Load を送り、その発話は Google で読む (以後 ready ならそのモデル)。
    選ばれていないモデルは最後に使ってから 10 分 (`IDLE_UNLOAD`) で Unload。ルートから外れたときもそこから 10 分待つ (オン/オフの往復で解放→再 warm-up しない)。
    `sync` は起動時 (バックグラウンド)・save_route / delete_route・DL 後・削除後と、1 分ごとのタイマーで呼ぶ。ルートは呼んだ時点の config を
    `sync_lock` の中で読む (古いルートのスナップショットで後から上書きしない)。
    ロードは device="gpu" 固定 (失敗は unavailable。黙って CPU にしない: CPU は RTF 4〜28)、温めは短文1回の自前合成 (Qwen "Hello."・ryan・en / Irodori "こんにちは。") だけ
    (`set_warmup(1)` は同じ目的の短いリクエストなので二重になる。自前のほうが実際の経路を通り、その間を warming として出せる)。
    `speech_model_load` の失敗理由 (last_error) は `load_params_free` の前に読む。
    Irodori はロード時に `voices/` の参照声を全部 `speech_voice_add` (足せなかったものは ready の `message` に出す)。足した id はワーカーが覚え、
    ロード中に登録した声の `AddVoice` は二重登録せず成功扱い。状態は `speech` event、UI はロード中に「準備中 (初回は1分ほど…)」。
    SpeechEngine.state の `idle` = 導入済みだが使うルートが無く読み込んでいない (依頼時の状態一覧に追加)。
  - 合成: 文分割は Google と同じ `google::chunks` (Irodori は ~100 文字超で崩れる)。seed 42 固定 (Irodori の none は seed ごとに声が変わる)。
    Qwen は language と max_seconds=30 (1文の暴走防止)、speed は効かない (0.6B は speed を受けない)。Irodori は instructions (≤300 文字に切る) と speed (0.5〜2)。
    後処理 (`postprocess`): ピーク -30dB を初めて超えた所の 50ms 手前より前を捨て (Qwen の冒頭 0.45〜0.69s の無音)、RMS -20dBFS に揃える (ピーク -1dBFS・+20dB まで)。
    skip / stop_all (とログ溢れで捨てた項目) は取り消しフラグに加えて合成中の request を `speech_request_cancel` (実測: 次の文の合成が止まり、ワーカーはそのまま次を処理できる)。
    tts スレッドは結果を `recv_timeout` で待ちながら取り消しフラグを見る (GPU がハングしても stop が効く)。90 秒 (`SYNTH_TIMEOUT`) を超えたら項目を error にする。
  - 参照声 (`voices.rs`): webview の `<input type=file>` で読んだ bytes を raw body で受け (JSON 配列だと数十 MB)、Rust 側でも
    同意必須・名前 1〜40 文字・RIFF/WAVE (PCM/float/extensible)・1〜120 秒・50MB 以下を検証 (大きさは body を複製する前にも見る)。
    `<id>.wav` → `<id>.json` (`{id,name,consentAt}`) の順に保存。id は `v` + 16進のみで、一覧・削除は json の id がこの形かつファイル名と一致するものだけ (パスに使うため)。
    Irodori を読み込み中なら即 `speech_voice_add` し、失敗したら登録を取り消す。外部には送らない。speech.cpp に voice の削除 API は無いので、
    削除はファイルだけ (読み込み済みモデルには次のアンロードまで残る → enqueue で弾く)。
  - 実測 (spike + 実アプリ, RTX 2080 Ti): 初回だけシェーダコンパイルで Qwen ~67s / Irodori ~28s (ドライバのキャッシュ後はロード+warmup で数秒〜数十秒)。
    VRAM +1.2〜1.5GB/モデル (実アプリで Irodori のアンロードにより -1.46GB)。Qwen RTF 0.2〜1.27 (GPU 競合でぶれる)、Irodori RTF 0.05〜0.1。
    voicevox_onnxruntime と同一プロセスで共存 OK。1 モデル同時 1 リクエスト。
  - 制約・未対応: VRChat 実行中の GPU 競合は未計測。ストリーミング再生なし (Qwen は 0.08s ずつ返せる)。合成中は tts スレッドも待つ
    (ready のモデルにしか回さないので1文の合成時間だけ)。読み込んでいないモデルの最初の発話 (日本語以外の初回・オフのルートの試聴) は Google で鳴る。
    Qwen 1.7B (instructions 対応) は未対応。
