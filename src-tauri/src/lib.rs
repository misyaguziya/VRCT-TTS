mod audio;
mod config;
mod dict;
mod error;
mod google;
mod models;
mod router;
mod speech;
mod supertonic;
mod tts;
mod update;
mod voices;
mod ws;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, State};

use audio::{Device, Players};
use config::{Config, MsgType, Route, Voice};
use error::{AppError, Code, coded, coded_arg};
use tts::{Cmd, Job, Speaker, VoiceModel};
use voices::RefVoice;

const LOG_CAP: usize = 200;
/// 合成待ち (queued) の上限。超えたら古いものから skipped にする (連投で読み上げが何分も遅れないように)
const MAX_QUEUED: usize = 10;
/// UI の表示言語 (VRCT と同じ)
const LANGUAGES: [&str; 5] = ["ja", "en", "ko", "zh-Hant", "zh-Hans"];

/// panic したスレッドがあっても音声・状態の処理は続ける
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum ConnState {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
    Forbidden,
}

#[derive(Serialize, Clone)]
pub struct Connection {
    state: ConnState,
    url: String,
}

#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum EngineState {
    NotInstalled,
    Downloading,
    Loading,
    Ready,
    Error,
}

#[derive(Serialize, Clone)]
pub struct Engine {
    state: EngineState,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<AppError>,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Queued,
    Synthesizing,
    Playing,
    Done,
    Skipped,
    Error,
}

impl Status {
    fn is_terminal(self) -> bool {
        matches!(self, Status::Done | Status::Skipped | Status::Error)
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LogItem {
    id: u64,
    route_id: String,
    /// VRCT の発話の種別。手入力・試聴は None
    #[serde(skip_serializing_if = "Option::is_none")]
    msg_type: Option<MsgType>,
    text: String,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<AppError>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSnapshot {
    connection: Connection,
    engine: Engine,
    routes: Vec<Route>,
    log: Vec<LogItem>,
    ws_url: String,
    has_token: bool,
    credits: Vec<String>,
    language: String,
    standalone_language: String,
    speech: speech::SpeechInfo,
}

pub struct AppState {
    app: AppHandle,
    /// None = 起動時に config.json を読めず退避もできなかった。上書きしないよう保存しない
    config_path: Option<PathBuf>,
    config: Mutex<Config>,
    /// None = 起動時に user_dict.json を読めず退避もできなかった。保存しない
    dict_path: Option<PathBuf>,
    /// 読み方辞書 (tts がロード時と Cmd::ApplyDict で適用する)
    dict: Mutex<Vec<dict::Word>>,
    connection: Mutex<Connection>,
    engine: Mutex<Engine>,
    log: Mutex<VecDeque<LogItem>>,
    next_id: AtomicU64,
    /// 未完了の LogItem の取り消しフラグ (合成キュー・再生キューが参照する)
    cancels: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    tts: Sender<Cmd>,
    voice_models: Arc<Mutex<Vec<VoiceModel>>>,
    /// models/TERMS.txt の本文 (クレジット表記の抽出用、tts がロード時に入れる)
    terms: Mutex<String>,
    /// onnxruntime / 辞書 / VVM の置き場所 (tts::vv_dir)
    vv_dir: PathBuf,
    downloading: AtomicBool,
    players: Players,
    ws_task: Mutex<Option<JoinHandle<()>>>,
    /// speech.cpp のローカル TTS (Qwen3-TTS / Irodori-TTS)
    speech: speech::Speech,
    /// Irodori の参照声 (voices.rs)
    voices_dir: PathBuf,
}

impl AppState {
    fn set_connection(&self, state: ConnState, url: &str) {
        let c = Connection { state, url: url.to_owned() };
        *lock(&self.connection) = c.clone();
        let _ = self.app.emit("connection", c);
    }

    fn set_engine(&self, state: EngineState, message: Option<AppError>) {
        let e = Engine { state, message };
        *lock(&self.engine) = e.clone();
        let _ = self.app.emit("engine", e);
    }

    /// 終了状態 (done/skipped/error) になった項目は以後更新しない
    fn set_status(&self, id: u64, status: Status, error: Option<AppError>) {
        let mut log = lock(&self.log);
        let Some(item) = log.iter_mut().find(|i| i.id == id) else { return };
        if item.status.is_terminal() {
            return;
        }
        item.status = status;
        item.error = error;
        #[cfg(debug_assertions)]
        eprintln!("log #{id} [{}] {status:?} {:?}", item.route_id, item.error);
        let _ = self.app.emit("log", item.clone());
        if status.is_terminal() {
            lock(&self.cancels).remove(&id);
        }
    }

    fn on_message(&self, raw: &str) {
        let routes = lock(&self.config).routes.clone();
        for pick in router::route(raw, &routes) {
            if let Some(r) = routes.iter().find(|r| r.id == pick.route_id) {
                self.enqueue(r, pick.text, &pick.lang, Some(pick.kind));
            }
        }
    }

    /// `lang` は VRCT の言語名。空 (受信メッセージで指定なし) は日本語扱い。`msg_type` は手入力・試聴なら None
    fn enqueue(&self, route: &Route, text: String, lang: &str, msg_type: Option<MsgType>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let item = LogItem { id, route_id: route.id.clone(), msg_type, text: text.clone(), status: Status::Queued, error: None };
        // 取り消しフラグは log に出る前に登録しておく (直後の stop_all / skip で取りこぼさない)
        let cancel = Arc::new(AtomicBool::new(false));
        lock(&self.cancels).insert(id, cancel.clone());
        let (evicted, queued) = {
            let mut log = lock(&self.log);
            let evicted = if log.len() >= LOG_CAP { log.pop_front() } else { None };
            log.push_back(item.clone());
            let queued: Vec<u64> = log.iter().filter(|i| i.status == Status::Queued).map(|i| i.id).collect();
            (evicted, queued)
        };
        // 溢れて捨てた未完了項目は再生もしない
        if let Some(old) = evicted.filter(|i| !i.status.is_terminal()) {
            if let Some(c) = lock(&self.cancels).remove(&old.id) {
                c.store(true, Ordering::Relaxed);
            }
            self.speech.cancel(old.id);
        }
        let _ = self.app.emit("log", item);
        if queued.len() > MAX_QUEUED {
            self.cancel(queued[..queued.len() - MAX_QUEUED].to_vec());
        }

        // 日本語はルートの声、日本語以外は Qwen (導入済みで準備できていれば) か Google (speech::choose)。
        // 読み込んでいない speech のモデルはここで読み込みを始め、準備できるまでは Google で読む
        let Some(speaker) = speech::choose(&route.voice, lang, |m| self.speech.usable(m)) else {
            return self.set_status(id, Status::Error, Some(coded_arg(Code::UnsupportedLanguage, lang, format!("unsupported language: {lang}")).into()));
        };
        // 削除した参照声 (読み込み済みのモデルには残っているので、ここで止める)
        if let Speaker::Speech(v) = &speaker
            && v.model.is_irodori()
            && v.voice != "none"
            && !voices::list(&self.voices_dir).iter().any(|r| r.id == v.voice)
        {
            return self.set_status(id, Status::Error, Some(coded(Code::RefNotFound, "reference voice not found").into()));
        }
        #[cfg(debug_assertions)]
        eprintln!("log #{id} speaker {speaker:?}");
        let job = Job {
            log_id: id,
            text,
            speaker,
            speed: route.speed,
            volume: route.volume,
            outputs: route.outputs.clone(),
            cancel,
        };
        if self.tts.send(Cmd::Synth(job)).is_err() {
            self.set_status(id, Status::Error, Some(coded(Code::ThreadStopped, "tts thread stopped").into()));
        }
    }

    fn cancel(&self, ids: Vec<u64>) {
        for id in ids {
            if let Some(c) = lock(&self.cancels).get(&id) {
                c.store(true, Ordering::Relaxed);
            }
            self.speech.cancel(id);
            self.set_status(id, Status::Skipped, None);
        }
    }

    fn credits(&self) -> Vec<String> {
        let terms = lock(&self.terms).clone();
        let models = lock(&self.voice_models);
        let mut out: Vec<String> = Vec::new();
        for r in &lock(&self.config).routes {
            let Voice::Voicevox { style_id } = r.voice else { continue };
            let name = models.iter().flat_map(|m| &m.characters).find(|c| c.styles.iter().any(|s| s.id == style_id));
            if let Some(c) = name {
                let credit = models::credit(&c.name, &terms);
                if !out.contains(&credit) {
                    out.push(credit);
                }
            }
        }
        out
    }

    fn save_config(&self, f: impl FnOnce(&mut Config)) -> Result<(), AppError> {
        let mut c = lock(&self.config);
        let mut next = c.clone();
        f(&mut next);
        let path = self.config_path.as_ref().ok_or("config.json could not be read at startup; not saving to avoid overwriting it")?;
        next.save(path)?;
        *c = next;
        Ok(())
    }

    fn reconnect(&self) {
        let mut task = lock(&self.ws_task);
        if let Some(t) = task.take() {
            t.abort();
        }
        *task = Some(ws::start(self.app.clone()));
    }
}

#[tauri::command]
fn get_state(st: State<'_, AppState>) -> AppSnapshot {
    let c = lock(&st.config).clone();
    AppSnapshot {
        connection: lock(&st.connection).clone(),
        engine: lock(&st.engine).clone(),
        log: lock(&st.log).iter().cloned().collect(),
        has_token: !c.ws_token.is_empty(),
        ws_url: ws::split_token(&c.ws_url).0,
        routes: c.routes,
        credits: st.credits(),
        language: c.language,
        standalone_language: c.standalone_language,
        speech: st.speech.info(),
    }
}

/// デバイス列挙・ファイル IO を伴う処理は同期 command (メインスレッド) で動かさない
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&AppState) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>())).await.map_err(|e| AppError::from(e.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SavedConnection {
    ws_url: String,
    has_token: bool,
}

#[tauri::command]
async fn set_connection(app: AppHandle, url: String, token: Option<String>) -> Result<SavedConnection, AppError> {
    // TLS の feature を入れていないので ws:// のみ (VRCT はローカルの ws://)
    ws::parse_endpoint(url.trim())?;
    // URL に貼られた ?token= は設定の token として保存し、URL からは外す (表示に token を出さない)
    let (url, url_token) = ws::split_token(url.trim());
    let token = url_token.or(token).map(|t| ws::normalize_token(&url, &t).map(|v| v.into_owned())).transpose()?;
    blocking(app, |st| {
        st.save_config(|c| {
            c.ws_url = url;
            if let Some(t) = token {
                c.ws_token = t;
            }
        })?;
        st.reconnect();
        let c = lock(&st.config);
        Ok(SavedConnection { ws_url: c.ws_url.clone(), has_token: !c.ws_token.is_empty() })
    })
    .await
}

#[tauri::command]
fn connect(st: State<'_, AppState>) {
    st.reconnect();
}

#[tauri::command]
fn disconnect(st: State<'_, AppState>) {
    if let Some(t) = lock(&st.ws_task).take() {
        t.abort();
    }
    let url = lock(&st.config).ws_url.clone();
    st.set_connection(ConnState::Disconnected, &url);
}

#[tauri::command]
async fn list_devices(app: AppHandle) -> Result<Vec<Device>, AppError> {
    blocking(app, |_| audio::list_devices().map_err(AppError::from)).await
}

/// トーク用 VVM 全部 (未インストール含む)。README が取れなければ読み込み済みのみ。
#[tauri::command]
async fn list_voice_models(app: AppHandle) -> Result<Vec<VoiceModel>, AppError> {
    let st = app.state::<AppState>();
    let loaded = lock(&st.voice_models).clone();
    Ok(models::list(&st.vv_dir, loaded).await)
}

/// 足りないエンジン一式と指定 VVM を DL し、終わったら (失敗しても) エンジンを読み直す
#[tauri::command]
async fn download_voice_models(app: AppHandle, vvms: Vec<String>) -> Result<(), AppError> {
    let st = app.state::<AppState>();
    if st.downloading.swap(true, Ordering::SeqCst) {
        return Err(coded(Code::DownloadRunning, "download already running").into());
    }
    st.set_engine(EngineState::Downloading, None);
    let r = models::download(&app, &st.vv_dir, &vvms).await.map_err(AppError::from);
    st.downloading.store(false, Ordering::SeqCst);
    let _ = st.tts.send(Cmd::Reload);
    r
}

#[tauri::command]
fn reload_engine(st: State<'_, AppState>) {
    let _ = st.tts.send(Cmd::Reload);
}

#[tauri::command]
async fn get_terms(app: AppHandle) -> Result<models::Terms, AppError> {
    models::terms(&app.state::<AppState>().vv_dir).await.map_err(AppError::from)
}

/// 規約などの外部リンクを既定のブラウザで開く (https のみ)
#[tauri::command]
fn open_url(url: String) -> Result<(), AppError> {
    if !url.starts_with("https://") || url.chars().any(char::is_whitespace) {
        return Err("only https URLs".into());
    }
    std::process::Command::new("explorer").arg(&url).spawn().map(drop).map_err(|e| e.to_string().into())
}

#[tauri::command]
async fn save_route(app: AppHandle, route: Route) -> Result<(), AppError> {
    if route.id.is_empty() {
        return Err("route.id is empty".into());
    }
    let mut route = route;
    route.volume = route.volume.clamp(0.0, 1.0);
    route.speed = route.speed.clamp(0.5, 2.0);
    if let Voice::Speech { model, voice, instructions } = &mut route.voice {
        if *model == speech::Model::Qwen && !speech::QWEN_SPEAKERS.contains(&voice.as_str()) {
            return Err(format!("unknown Qwen3-TTS speaker {voice}").into());
        }
        if *model == speech::Model::Supertonic && !supertonic::VOICES.contains(&voice.as_str()) {
            return Err(format!("unknown Supertonic 3 voice {voice}").into());
        }
        // Irodori の instructions は 512 トークンまで
        if let Some(s) = instructions {
            *s = s.trim().chars().take(300).collect();
        }
    }
    blocking(app, |st| {
        st.save_config(|c| match c.routes.iter_mut().find(|r| r.id == route.id) {
            Some(r) => *r = route,
            None => c.routes.push(route),
        })?;
        st.speech.sync();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn delete_route(app: AppHandle, id: String) -> Result<(), AppError> {
    blocking(app, move |st| {
        st.save_config(|c| c.routes.retain(|r| r.id != id))?;
        st.speech.sync();
        Ok(())
    })
    .await
}

/// speech.dll が無ければそれも DL し (LICENSE 本文は内蔵のものを書き出す)、指定モデルを DL する。終わったら (失敗しても) 導入状態を調べ直す
#[tauri::command]
async fn download_speech_model(app: AppHandle, model: speech::Model) -> Result<(), AppError> {
    let st = app.state::<AppState>();
    if st.speech.downloading.swap(true, Ordering::SeqCst) {
        return Err(coded(Code::DownloadRunning, "download already running").into());
    }
    st.speech.cancel_download.store(false, Ordering::SeqCst);
    st.speech.set_downloading(model, true);
    let r = speech::download(&app, model).await.map_err(AppError::from);
    st.speech.set_downloading(model, false);
    let ok = r.is_ok();
    // 導入状態の調べ直しと古い版の掃除が済むまで、次のダウンロード (取り消しの旗のリセット) を始めさせない
    let done = blocking(app.clone(), move |st| {
        st.speech.finish_download(model, ok);
        Ok(())
    })
    .await;
    st.speech.downloading.store(false, Ordering::SeqCst);
    done?;
    r
}

/// ローカル TTS で使うソフトウェア・モデルのライセンス (speech.cpp と ggml は本文つき)
#[tauri::command]
fn get_speech_licenses() -> &'static [speech::License] {
    &speech::LICENSES
}

#[tauri::command]
fn cancel_speech_download(st: State<'_, AppState>) {
    st.speech.cancel_download.store(true, Ordering::SeqCst);
}

#[tauri::command]
async fn delete_speech_model(app: AppHandle, model: speech::Model) -> Result<(), AppError> {
    blocking(app, move |st| st.speech.delete_model(model).map_err(AppError::from))
    .await
}

/// ロード失敗からの再試行 (speech.dll の読み直しも)
#[tauri::command]
async fn reload_speech(app: AppHandle) -> Result<(), AppError> {
    blocking(app, |st| {
        st.speech.reload();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn list_reference_voices(app: AppHandle) -> Result<Vec<RefVoice>, AppError> {
    blocking(app, |st| Ok(voices::list(&st.voices_dir))).await
}

/// 参照声の登録。body = WAV のバイト列 (JSON の配列にすると数十 MB になるので raw で受ける)、
/// header `x-name` = 名前 (encodeURIComponent)、`x-consent: 1` = 「自分の声、または本人の許可がある声です」に同意
#[tauri::command]
async fn add_reference_voice(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<Vec<RefVoice>, AppError> {
    let tauri::ipc::InvokeBody::Raw(wav) = request.body() else {
        return Err(coded(Code::WavInvalid, "expected WAV bytes").into());
    };
    // 複製する前に大きさだけ見る (中身の検証は voices::add)
    if wav.len() > voices::MAX_BYTES {
        return Err(coded(Code::WavLarge, format!("the file is larger than {} MB", voices::MAX_BYTES / 1024 / 1024)).into());
    }
    let header = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let name = voices::percent_decode(&header("x-name")).ok_or("bad name")?;
    let consent = header("x-consent") == "1";
    let wav = wav.clone();
    blocking(app, move |st| {
        let v = voices::add(&st.voices_dir, &name, &wav, consent)?;
        // 読み込み中の Irodori で読めない WAV なら登録しない
        if let Err(e) = st.speech.add_voice(&v.id, &voices::wav_path(&st.voices_dir, &v.id)) {
            let _ = voices::delete(&st.voices_dir, &v.id);
            return Err(e.into());
        }
        Ok(voices::list(&st.voices_dir))
    })
    .await
}

#[tauri::command]
async fn delete_reference_voice(app: AppHandle, id: String) -> Result<Vec<RefVoice>, AppError> {
    blocking(app, move |st| {
        voices::delete(&st.voices_dir, &id)?;
        Ok(voices::list(&st.voices_dir))
    })
    .await
}

/// `preview` = 試聴: ルートの声で既定デバイスへ出す (ボイチェンの仮想マイクへは流さない)
#[tauri::command]
fn speak(st: State<'_, AppState>, text: String, route_id: String, preview: Option<bool>, language: Option<String>) -> Result<(), AppError> {
    let config = lock(&st.config);
    let language = language.unwrap_or_else(|| config.standalone_language.clone());
    let route = config.routes.iter().find(|r| r.id == route_id).cloned();
    drop(config);
    let mut route = route.ok_or_else(|| format!("unknown route {route_id}"))?;
    if preview == Some(true) {
        route.outputs.clear();
    }
    let text = text.trim().to_owned();
    if !text.is_empty() {
        st.enqueue(&route, text, &language, None);
    }
    Ok(())
}

/// 再生中のうち最も古い1件を飛ばす。再生中が無ければ最も古い未完了の項目。
#[tauri::command]
fn skip(st: State<'_, AppState>) {
    let id = {
        let log = lock(&st.log);
        let playing = log.iter().find(|i| i.status == Status::Playing);
        playing.or_else(|| log.iter().find(|i| !i.status.is_terminal())).map(|i| i.id)
    };
    st.cancel(id.into_iter().collect());
}

#[tauri::command]
fn stop_all(st: State<'_, AppState>) {
    let ids = lock(&st.cancels).keys().copied().collect();
    st.cancel(ids);
}

#[tauri::command]
async fn test_tone(app: AppHandle, device_id: String) -> Result<(), AppError> {
    blocking(app, move |st| st.players.play(&device_id, audio::tone()).map_err(AppError::from)).await
}

#[tauri::command]
async fn set_standalone_language(app: AppHandle, language: String) -> Result<(), AppError> {
    let (name, _) = google::language(&language)
        .ok_or_else(|| coded_arg(Code::UnsupportedLanguage, &language, format!("unsupported language: {language}")))?;
    blocking(app, move |st| st.save_config(|c| c.standalone_language = name.into())).await
}

#[tauri::command]
async fn set_language(app: AppHandle, language: String) -> Result<(), AppError> {
    if !LANGUAGES.contains(&language.as_str()) {
        return Err(format!("unknown language {language}").into());
    }
    blocking(app, |st| st.save_config(|c| c.language = language)).await
}

#[tauri::command]
fn get_dict(st: State<'_, AppState>) -> Vec<dict::Word> {
    lock(&st.dict).clone()
}

/// 辞書を書き換えて保存し、エンジンに適用する。新しい一覧を返す
fn edit_dict(st: &AppState, f: impl FnOnce(&mut Vec<dict::Word>) -> Result<(), AppError>) -> Result<Vec<dict::Word>, AppError> {
    let path = st.dict_path.as_ref().ok_or("user_dict.json could not be read at startup; not saving to avoid overwriting it")?;
    let mut words = lock(&st.dict);
    let mut next = words.clone();
    f(&mut next)?;
    dict::save(path, &next)?;
    *words = next.clone();
    drop(words);
    let _ = st.tts.send(Cmd::ApplyDict);
    Ok(next)
}

/// `index` が None なら追加、あればその単語を置き換える
#[tauri::command]
async fn save_dict_word(app: AppHandle, index: Option<usize>, word: dict::Word) -> Result<Vec<dict::Word>, AppError> {
    word.to_core()?;
    let word = dict::Word { surface: word.surface.trim().to_owned(), pronunciation: word.pronunciation.trim().to_owned(), ..word };
    blocking(app, move |st| {
        edit_dict(st, |words| {
            match index {
                None => words.push(word),
                Some(i) => *words.get_mut(i).ok_or("word not found")? = word,
            }
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn delete_dict_word(app: AppHandle, index: usize) -> Result<Vec<dict::Word>, AppError> {
    blocking(app, move |st| {
        edit_dict(st, |words| {
            if index >= words.len() {
                return Err("word not found".into());
            }
            words.remove(index);
            Ok(())
        })
    })
    .await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle().clone();
            let data_dir = app.path().app_data_dir()?;
            let config_path = data_dir.join("config.json");
            // 旧 Python 版は exe と同じフォルダの config.json
            let legacy = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("config.json")));
            let (mut config, config_path) = match Config::load(&config_path, legacy, audio::find_cable_input()) {
                Ok(c) => (c, Some(config_path)),
                Err(e) => {
                    eprintln!("warning: {e:#}; starting with defaults and not saving config.json");
                    (Config::default(), None)
                }
            };
            let repaired = if let Ok(std::borrow::Cow::Owned(token)) = ws::normalize_token(&config.ws_url, &config.ws_token) {
                config.ws_token = token;
                true
            } else {
                false
            };
            if let Some(p) = config_path.as_ref().filter(|p| repaired || !p.exists())
                && let Err(e) = config.save(p)
            {
                eprintln!("warning: config.json save failed: {e:#}");
            }

            let dict_path = data_dir.join("user_dict.json");
            let (dict, dict_path) = match dict::load(&dict_path) {
                Ok(d) => (d, Some(dict_path)),
                Err(e) => {
                    eprintln!("warning: {e:#}; starting without the user dictionary and not saving it");
                    (vec![], None)
                }
            };

            let (tts_tx, tts_rx) = std::sync::mpsc::channel();
            let voice_models = Arc::<Mutex<Vec<VoiceModel>>>::default();
            let ev_handle = handle.clone();
            let players = Players::new(move |e| {
                let st = ev_handle.state::<AppState>();
                match e {
                    audio::PlayEvent::Started(id) => st.set_status(id, Status::Playing, None),
                    audio::PlayEvent::Finished(id) => st.set_status(id, Status::Done, None),
                    audio::PlayEvent::Failed(id, why) => {
                        if let Some(c) = lock(&st.cancels).get(&id) {
                            c.store(true, Ordering::Relaxed); // 残りの文も鳴らさない
                        }
                        st.set_status(id, Status::Error, Some(why));
                    }
                }
            });
            let url = config.ws_url.clone();
            app.manage(AppState {
                app: handle.clone(),
                config_path,
                config: Mutex::new(config),
                dict_path,
                dict: Mutex::new(dict),
                connection: Mutex::new(Connection { state: ConnState::Disconnected, url }),
                engine: Mutex::new(Engine { state: EngineState::Loading, message: None }),
                log: Mutex::default(),
                next_id: AtomicU64::new(1),
                cancels: Mutex::default(),
                tts: tts_tx,
                voice_models: voice_models.clone(),
                terms: Mutex::default(),
                vv_dir: tts::vv_dir(&data_dir),
                downloading: AtomicBool::new(false),
                players,
                ws_task: Mutex::default(),
                speech: speech::Speech::new(handle.clone(), &data_dir),
                voices_dir: data_dir.join("voices"),
            });
            tts::spawn(handle.clone(), tts::vv_dir(&data_dir), tts_rx, voice_models);
            app.state::<AppState>().reconnect();
            // speech.dll の読み込み・手で置いた gguf の SHA-256 確認に数秒かかるのでバックグラウンドで
            std::thread::spawn(move || handle.state::<AppState>().speech.startup());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            set_connection,
            connect,
            disconnect,
            list_devices,
            list_voice_models,
            download_voice_models,
            reload_engine,
            get_terms,
            open_url,
            save_route,
            delete_route,
            speak,
            skip,
            stop_all,
            test_tone,
            set_language,
            set_standalone_language,
            get_dict,
            save_dict_word,
            delete_dict_word,
            download_speech_model,
            get_speech_licenses,
            cancel_speech_download,
            delete_speech_model,
            reload_speech,
            list_reference_voices,
            add_reference_voice,
            delete_reference_voice,
            update::check_update,
            update::install_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
