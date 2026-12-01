mod audio;
mod config;
mod dict;
mod google;
mod models;
mod router;
mod tts;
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
use config::{Config, Route, Voice};
use tts::{Cmd, Job, Speaker, VoiceModel};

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
    message: Option<String>,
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
    text: String,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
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
}

impl AppState {
    fn set_connection(&self, state: ConnState, url: &str) {
        let c = Connection { state, url: url.to_owned() };
        *lock(&self.connection) = c.clone();
        let _ = self.app.emit("connection", c);
    }

    fn set_engine(&self, state: EngineState, message: Option<String>) {
        let e = Engine { state, message };
        *lock(&self.engine) = e.clone();
        let _ = self.app.emit("engine", e);
    }

    /// 終了状態 (done/skipped/error) になった項目は以後更新しない
    fn set_status(&self, id: u64, status: Status, error: Option<String>) {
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
                self.enqueue(r, pick.text, &pick.lang);
            }
        }
    }

    /// `lang` は VRCT の言語名。空 (手入力など) は日本語扱い。
    fn enqueue(&self, route: &Route, text: String, lang: &str) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let item = LogItem { id, route_id: route.id.clone(), text: text.clone(), status: Status::Queued, error: None };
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
        if let Some(old) = evicted.filter(|i| !i.status.is_terminal())
            && let Some(c) = lock(&self.cancels).remove(&old.id)
        {
            c.store(true, Ordering::Relaxed);
        }
        let _ = self.app.emit("log", item);
        if queued.len() > MAX_QUEUED {
            self.cancel(queued[..queued.len() - MAX_QUEUED].to_vec());
        }

        // 日本語は VOICEVOX、日本語以外と声が google のルートは Google
        let lang = if lang.is_empty() { "Japanese" } else { lang };
        let speaker = match route.voice {
            Voice::Voicevox { style_id } if lang == "Japanese" => Speaker::Voicevox(style_id),
            _ => match google::lang_code(lang) {
                Some(code) => Speaker::Google(code),
                None => return self.set_status(id, Status::Error, Some(format!("unsupported language: {lang}"))),
            },
        };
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
            self.set_status(id, Status::Error, Some("tts thread stopped".into()));
        }
    }

    fn cancel(&self, ids: Vec<u64>) {
        for id in ids {
            if let Some(c) = lock(&self.cancels).get(&id) {
                c.store(true, Ordering::Relaxed);
            }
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

    fn save_config(&self, f: impl FnOnce(&mut Config)) -> Result<(), String> {
        let mut c = lock(&self.config);
        let mut next = c.clone();
        f(&mut next);
        let path = self.config_path.as_ref().ok_or("config.json could not be read at startup; not saving to avoid overwriting it")?;
        next.save(path).map_err(|e| format!("{e:#}"))?;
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
    }
}

/// デバイス列挙・ファイル IO を伴う処理は同期 command (メインスレッド) で動かさない
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&AppState) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>())).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_connection(app: AppHandle, url: String, token: Option<String>) -> Result<(), String> {
    // TLS の feature を入れていないので ws:// のみ (VRCT はローカルの ws://)
    if !url.trim().starts_with("ws://") {
        return Err("url must start with ws://".into());
    }
    // URL に貼られた ?token= は設定の token として保存し、URL からは外す (表示に token を出さない)
    let (url, url_token) = ws::split_token(url.trim());
    blocking(app, |st| {
        st.save_config(|c| {
            c.ws_url = url;
            if let Some(t) = url_token.or(token) {
                c.ws_token = t;
            }
        })?;
        st.reconnect();
        Ok(())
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
async fn list_devices(app: AppHandle) -> Result<Vec<Device>, String> {
    blocking(app, |_| audio::list_devices().map_err(|e| format!("{e:#}"))).await
}

/// トーク用 VVM 全部 (未インストール含む)。README が取れなければ読み込み済みのみ。
#[tauri::command]
async fn list_voice_models(app: AppHandle) -> Result<Vec<VoiceModel>, String> {
    let st = app.state::<AppState>();
    let loaded = lock(&st.voice_models).clone();
    Ok(models::list(&st.vv_dir, loaded).await)
}

/// 足りないエンジン一式と指定 VVM を DL し、終わったら (失敗しても) エンジンを読み直す
#[tauri::command]
async fn download_voice_models(app: AppHandle, vvms: Vec<String>) -> Result<(), String> {
    let st = app.state::<AppState>();
    if st.downloading.swap(true, Ordering::SeqCst) {
        return Err("download already running".into());
    }
    st.set_engine(EngineState::Downloading, None);
    let r = models::download(&app, &st.vv_dir, &vvms).await.map_err(|e| format!("{e:#}"));
    st.downloading.store(false, Ordering::SeqCst);
    let _ = st.tts.send(Cmd::Reload);
    r
}

#[tauri::command]
fn reload_engine(st: State<'_, AppState>) {
    let _ = st.tts.send(Cmd::Reload);
}

#[tauri::command]
async fn get_terms(app: AppHandle) -> Result<models::Terms, String> {
    models::terms(&app.state::<AppState>().vv_dir).await.map_err(|e| format!("{e:#}"))
}

/// 規約などの外部リンクを既定のブラウザで開く (https のみ)
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://") || url.chars().any(char::is_whitespace) {
        return Err("only https URLs".into());
    }
    std::process::Command::new("explorer").arg(&url).spawn().map(drop).map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_route(app: AppHandle, route: Route) -> Result<(), String> {
    if route.id.is_empty() {
        return Err("route.id is empty".into());
    }
    let mut route = route;
    route.volume = route.volume.clamp(0.0, 1.0);
    route.speed = route.speed.clamp(0.5, 2.0);
    blocking(app, |st| {
        st.save_config(|c| match c.routes.iter_mut().find(|r| r.id == route.id) {
            Some(r) => *r = route,
            None => c.routes.push(route),
        })
    })
    .await
}

#[tauri::command]
async fn delete_route(app: AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |st| st.save_config(|c| c.routes.retain(|r| r.id != id))).await
}

/// `preview` = 試聴: ルートの声で既定デバイスへ出す (ボイチェンの仮想マイクへは流さない)
#[tauri::command]
fn speak(st: State<'_, AppState>, text: String, route_id: String, preview: Option<bool>) -> Result<(), String> {
    let route = lock(&st.config).routes.iter().find(|r| r.id == route_id).cloned();
    let mut route = route.ok_or_else(|| format!("unknown route {route_id}"))?;
    if preview == Some(true) {
        route.outputs.clear();
    }
    let text = text.trim().to_owned();
    if !text.is_empty() {
        st.enqueue(&route, text, "");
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
async fn test_tone(app: AppHandle, device_id: String) -> Result<(), String> {
    blocking(app, move |st| st.players.play(&device_id, audio::tone()).map_err(|e| format!("{e:#}"))).await
}

#[tauri::command]
async fn set_language(app: AppHandle, language: String) -> Result<(), String> {
    if !LANGUAGES.contains(&language.as_str()) {
        return Err(format!("unknown language {language}"));
    }
    blocking(app, |st| st.save_config(|c| c.language = language)).await
}

#[tauri::command]
fn get_dict(st: State<'_, AppState>) -> Vec<dict::Word> {
    lock(&st.dict).clone()
}

/// 辞書を書き換えて保存し、エンジンに適用する。新しい一覧を返す
fn edit_dict(st: &AppState, f: impl FnOnce(&mut Vec<dict::Word>) -> Result<(), String>) -> Result<Vec<dict::Word>, String> {
    let path = st.dict_path.as_ref().ok_or("user_dict.json could not be read at startup; not saving to avoid overwriting it")?;
    let mut words = lock(&st.dict);
    let mut next = words.clone();
    f(&mut next)?;
    dict::save(path, &next).map_err(|e| format!("{e:#}"))?;
    *words = next.clone();
    drop(words);
    let _ = st.tts.send(Cmd::ApplyDict);
    Ok(next)
}

/// `index` が None なら追加、あればその単語を置き換える
#[tauri::command]
async fn save_dict_word(app: AppHandle, index: Option<usize>, word: dict::Word) -> Result<Vec<dict::Word>, String> {
    word.to_core().map_err(|e| format!("{e:#}"))?;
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
async fn delete_dict_word(app: AppHandle, index: usize) -> Result<Vec<dict::Word>, String> {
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
            let (config, config_path) = match Config::load(&config_path, legacy, audio::find_cable_input()) {
                Ok(c) => (c, Some(config_path)),
                Err(e) => {
                    eprintln!("warning: {e:#}; starting with defaults and not saving config.json");
                    (Config::default(), None)
                }
            };
            if let Some(p) = config_path.as_ref().filter(|p| !p.exists())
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
            });
            tts::spawn(handle.clone(), tts::vv_dir(&data_dir), tts_rx, voice_models);
            app.state::<AppState>().reconnect();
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
            get_dict,
            save_dict_word,
            delete_dict_word,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
