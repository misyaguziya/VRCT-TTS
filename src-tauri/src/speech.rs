//! speech.cpp (speech.dll、C API 4.x。版は `speech_version!`) によるローカル TTS (GPU / Vulkan):
//! Qwen3-TTS 0.6B (10 言語・プリセット話者) と Irodori-TTS v4.1 / v5 Small MF (日本語・参照声)。
//! speech.dll は libloading で実行時に読む (#[link] だと speech.dll / vulkan-1.dll が無い PC でアプリが起動しない)。
//! モデルごとに専用ワーカースレッド1本 (1モデルは同時に1リクエスト)。ロード・合成・解放はすべてワーカーで行う。
//! Supertonic 3 (CPU・ONNX Runtime、supertonic.rs) も同じ仕組みに載せる (speech.dll / GPU は要らない)。

use std::collections::HashSet;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::{Route, Voice};
use crate::error::{AppError, Code, coded, coded_arg};
use crate::models::{self, Asset};
use crate::tts::Speaker;
use crate::{AppState, lock};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    #[serde(rename = "qwen3-0.6b")]
    Qwen,
    #[serde(rename = "irodori-mf")]
    Irodori,
    #[serde(rename = "supertonic-3")]
    Supertonic,
    #[serde(rename = "irodori-v5-mf")]
    IrodoriV5,
}

impl Model {
    pub const ALL: [Model; 4] = [Model::Qwen, Model::Irodori, Model::Supertonic, Model::IrodoriV5];

    pub fn is_irodori(self) -> bool {
        matches!(self, Self::Irodori | Self::IrodoriV5)
    }

    fn idx(self) -> usize {
        self as usize
    }

    /// speech.dll (GPU) で動くか
    fn gpu(self) -> bool {
        self != Model::Supertonic
    }

    /// speech.dll のモデル (gguf 1ファイル)
    fn asset(self) -> &'static Asset<'static> {
        match self {
            Model::Qwen => &QWEN,
            Model::Irodori => &IRODORI,
            Model::IrodoriV5 => &IRODORI_V5,
            Model::Supertonic => unreachable!("Supertonic 3 is a set of files (supertonic::FILES)"),
        }
    }

    /// `models/` の下のファイル名 (Supertonic はディレクトリ名)
    fn file(self) -> &'static str {
        if self == Model::Supertonic {
            return "supertonic-3";
        }
        let url = self.asset().url;
        url.rsplit('/').next().unwrap_or(url)
    }
}

// ---- 配布物 (URL・サイズ・SHA-256 固定) ----

// speech.cpp の版・配布物はここ (speech_version! / ZIP / RUNTIME_DLLS) と licenses/ だけで決まる。
// 上げる手順は docs/speech-runtime.md
macro_rules! speech_version {
    () => {
        "0.20.0"
    };
}
/// speech.cpp の Windows x64 Vulkan 版。speech.dll と同じディレクトリに ggml のバックエンドを展開する
const ZIP: Asset<'static> = Asset {
    url: concat!(
        "https://github.com/nyosegawa/speech.cpp/releases/download/v",
        speech_version!(),
        "/speech-",
        speech_version!(),
        "-windows-x64-vulkan.zip"
    ),
    size: 21_198_547,
    sha256: "cf375bfb105aa46ec982c041cd03826d7ff8aff98e31d2cc5cb103bafa3f30c2",
};
const RUNTIME_DLLS: &[(&str, u64, &str)] = &[
    ("ggml-base.dll", 906_752, "3329a7a8663d449446838387cd104c6080b6585fda2b99d6aa434f6dfd5d4c8a"),
    ("ggml-cpu-alderlake.dll", 1_181_696, "c9b178b9122a6b4d3ae3c1a8d558b9659f93ede8f483e937e77db4e008fb3f70"),
    ("ggml-cpu-cannonlake.dll", 1_225_216, "79bc65e77f826b2771dedfb1eaf6feaf81d73c1181474565e61c2178948fd3f7"),
    ("ggml-cpu-cascadelake.dll", 1_232_384, "18fb2b0806ffd894595b4e614ac8f4da28cbb1c97ea0b498a7da404a24035b4b"),
    ("ggml-cpu-haswell.dll", 1_183_232, "81a29e216edd88d2e8999473472ee2ea994000099a11a2ea3c62678630ebc6b3"),
    ("ggml-cpu-icelake.dll", 1_232_384, "8ee1f03110723876aaf8efe2ddc9029d9d008b1b60466bab565ea87ae2f09230"),
    ("ggml-cpu-sandybridge.dll", 1_224_192, "4fad157dcdc7e77a097987292120dcf2b8688a41d808ca3be9d3c3cdbcaaf483"),
    ("ggml-cpu-skylakex.dll", 1_225_216, "a6d3741f94e5321c4a59a3c7e22e91b801b9980aa8149868d1e2db685a759a30"),
    ("ggml-cpu-sse42.dll", 1_026_048, "e795bdbc6da423d031d4bebbb829502aba15782be3ffdac921210987569f74ea"),
    ("ggml-cpu-x64.dll", 1_032_192, "716613751e8eef9f1af0fd86f8ddac219e6a2c930ed7836651b9559cf4929935"),
    ("ggml-vulkan.dll", 41_857_536, "fa2a696e1e0683fff3b735e0e27f57632ff1dc9cf460968f3954afd1732bb4b0"),
    ("ggml.dll", 177_664, "cdcb2607487b50c45b54e9568202cc1e1cd7adbfbe28c3ee8dd3d9ae32f44883"),
    ("speech.dll", 3_169_280, "7a5fe06359b6e7e3c06aee60c57faa1ffa87f7cd5ad330f5a8b8df320d9543df"),
];
/// HF のファイルは repo のコミットに固定 (main が差し替わっても SHA-256 で落ちるだけにならないように)。Apache-2.0
const QWEN: Asset<'static> = Asset {
    url: "https://huggingface.co/sakasegawa/Qwen3-TTS-12Hz-0.6B-CustomVoice-GGUF/resolve/fd9df9364613a92a86b4137074bc281204823033/Qwen3-TTS-12Hz-0.6B-CustomVoice-Q8_0.gguf",
    size: 1_213_534_464,
    sha256: "f606ea3981aa42762b16db9a94826d2d560eb60f0b102001618f40d5a2f78cc6",
};
/// MIT + 倫理条件 (本人の同意のない声のクローン禁止など)
const IRODORI: Asset<'static> = Asset {
    url: "https://huggingface.co/sakasegawa/Irodori-TTS-v4.1-Small-MF-GGUF/resolve/9db7da1bec3d1069ef8e29732e0497be60c7b047/Irodori-TTS-866M-MF-v4.1-Q8_0.gguf",
    size: 1_207_133_984,
    sha256: "2d161b0bbcd74f906f6b07e03d031075f8ae916db1b8bd4daf16cb37b451086a",
};

const IRODORI_V5: Asset<'static> = Asset {
    url: "https://huggingface.co/sakasegawa/Irodori-TTS-v5-Small-MF-GGUF/resolve/6b7f6db8ff613a2c176af66abca74abef3164246/Irodori-TTS-1.3B-MF-v5-Q8_0.gguf",
    size: 1_647_491_296,
    sha256: "4f490910588f6ca63165a397c822f7435d438830bbcbb68b36682c96b163d507",
};

/// speech.dll に入っているもの (zip に LICENSE が無いのでリポジトリの licenses/ に置いた) とモデル。
/// 本文は DL 時に `<app_data>/speech/` にも書き出す
#[derive(Serialize)]
pub struct License {
    name: &'static str,
    license: &'static str,
    url: &'static str,
    /// ライセンス本文 (リポジトリに置いたもの)
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<&'static str>,
    /// DL 時に本文を書き出すファイル名
    #[serde(skip)]
    file: Option<&'static str>,
}

pub const LICENSES: [License; 8] = [
    License {
        name: concat!("speech.cpp v", speech_version!(), " (© 2026 Sakasegawa)"),
        license: "MIT",
        url: concat!("https://github.com/nyosegawa/speech.cpp/blob/v", speech_version!(), "/LICENSE"),
        text: Some(include_str!("../licenses/LICENSE-speech.cpp.txt")),
        file: Some("LICENSE-speech.cpp.txt"),
    },
    License {
        // speech.cpp の版のタグで submodule が指す fork のコミット (`git ls-tree v<版> ggml`)
        name: "ggml (© 2023-2026 The ggml authors; nyosegawa/ggml@2e03212)",
        license: "MIT",
        url: "https://github.com/nyosegawa/ggml/blob/2e0321200c448d94b3528ff69e432125967a8430/LICENSE",
        text: Some(include_str!("../licenses/LICENSE-ggml.txt")),
        file: Some("LICENSE-ggml.txt"),
    },
    License {
        name: "Qwen3-TTS-12Hz-0.6B-CustomVoice",
        license: "Apache-2.0",
        url: "https://huggingface.co/Qwen/Qwen3-TTS-12Hz-0.6B-CustomVoice",
        text: None,
        file: None,
    },
    License {
        name: "Irodori-TTS v4.1 Small MF",
        license: "MIT + ethical restrictions",
        url: "https://huggingface.co/Aratako/Irodori-TTS-v4.1-Small-MF",
        text: None,
        file: None,
    },
    License {
        name: "Irodori-TTS v5 Small MF",
        license: "MIT + ethical restrictions",
        url: "https://huggingface.co/Aratako/Irodori-TTS-v5-Small-MF",
        text: None,
        file: None,
    },
    License {
        // Irodori の gguf に入っている音声コーデック
        name: "Semantic-DACVAE-Japanese-32dim",
        license: "MIT",
        url: "https://huggingface.co/Aratako/Semantic-DACVAE-Japanese-32dim",
        text: None,
        file: None,
    },
    License {
        name: "DACVAE (base of Semantic-DACVAE-Japanese)",
        license: "Apache-2.0",
        url: "https://github.com/facebookresearch/dacvae",
        text: None,
        file: None,
    },
    License {
        // 本文 (用途制限 Attachment A を含む) はモデルと一緒に DL する (models/supertonic-3/LICENSE)
        name: "Supertonic 3 (© Supertone Inc.)",
        license: "BigScience OpenRAIL-M",
        url: "https://huggingface.co/supertone-oss-archive/supertonic-3/blob/main/LICENSE",
        text: None,
        file: None,
    },
];

/// Qwen3-TTS 0.6B のプリセット話者
pub const QWEN_SPEAKERS: [&str; 9] = ["aiden", "dylan", "eric", "ono_anna", "ryan", "serena", "sohee", "uncle_fu", "vivian"];

/// VRCT の言語名 → Qwen3-TTS の language。表に無い言語は Google で読む
pub fn qwen_lang(vrct_name: &str) -> Option<&'static str> {
    Some(match vrct_name {
        "German" => "de",
        "English" => "en",
        "Spanish" => "es",
        "French" => "fr",
        "Italian" => "it",
        "Japanese" => "ja",
        "Korean" => "ko",
        "Portuguese" => "pt",
        "Russian" => "ru",
        "Chinese Simplified" | "Chinese Traditional" => "zh",
        _ => return None,
    })
}

/// ルートで Qwen の話者を指定していないときの、言語ごとの既定の話者
pub fn default_speaker(code: &str) -> &'static str {
    match code {
        "zh" => "serena",
        "ko" => "sohee",
        "ja" => "ono_anna",
        _ => "ryan",
    }
}

/// 合成に渡す声
#[derive(Clone, Debug, PartialEq)]
pub struct SpeechVoice {
    pub model: Model,
    /// Qwen: 話者名 / Irodori: "none" (声質お任せ) か登録した参照声の id
    pub voice: String,
    /// Qwen の language
    pub lang: &'static str,
    /// Irodori: 声質・話し方の文章指定
    pub instructions: String,
}

/// 声の決定。`lang` は VRCT の言語名 (空 = 日本語)。`usable(model)` はそのモデルで今読めるか (ready のときだけ true。
/// ロード中は待たせない: 待つと tts スレッドごと止まる)。そのモデルを使いたいときだけ呼ぶ。None = 対応言語が無い。
/// - 声が Google → 全言語 Google
/// - 日本語 → ルートの声 (VOICEVOX / Irodori / Qwen / Supertonic)。speech のモデルが使えなければ Google
/// - 日本語以外 → Qwen (GPU・導入した人だけ) → Supertonic 3 (CPU・標準) → Google の順に、使えて対応している最初のもの。
///   ルートの声が Supertonic なら Supertonic を先に。話者はルートで指定したもの、無ければ既定
pub fn choose(voice: &Voice, lang: &str, usable: impl Fn(Model) -> bool) -> Option<Speaker> {
    let lang = if lang.is_empty() { "Japanese" } else { lang };
    let google = || crate::google::lang_code(lang).map(Speaker::Google);
    let own = match voice {
        Voice::Google => return google(),
        Voice::Voicevox { style_id } if lang == "Japanese" => return Some(Speaker::Voicevox(*style_id)),
        Voice::Voicevox { .. } => None,
        Voice::Speech { model, voice, instructions } => Some((*model, voice, instructions)),
    };
    if lang == "Japanese"
        && let Some((model, voice, instructions)) = own
    {
        if !usable(model) {
            return google();
        }
        return Some(Speaker::Speech(SpeechVoice {
            model,
            voice: voice.clone(),
            lang: "ja",
            instructions: instructions.clone().unwrap_or_default(),
        }));
    }
    let own_voice = |m: Model| own.and_then(|(om, v, _)| (om == m).then(|| v.clone()));
    let voice = |model, lang, default: &str| SpeechVoice {
        model,
        voice: own_voice(model).unwrap_or_else(|| default.to_owned()),
        lang,
        instructions: String::new(),
    };
    let qwen = || qwen_lang(lang).filter(|_| usable(Model::Qwen)).map(|code| voice(Model::Qwen, code, default_speaker(code)));
    let supertonic = || {
        crate::supertonic::lang(lang)
            .filter(|_| usable(Model::Supertonic))
            .map(|code| voice(Model::Supertonic, code, crate::supertonic::DEFAULT_VOICE))
    };
    let picked = match own {
        Some((Model::Supertonic, ..)) => supertonic().or_else(qwen),
        _ => qwen().or_else(supertonic),
    };
    picked.map(Speaker::Speech).or_else(google)
}

/// 常に読み込んでおくモデル = 有効なルートが声として選んでいるもの。
/// 日本語以外の自動切り替え (VOICEVOX / Irodori のルートの Qwen) は初めて使うときに読み込み (`Speech::usable`)、アイドルで解放する
pub fn needed(routes: &[Route]) -> [bool; Model::ALL.len()] {
    let mut need = [false; Model::ALL.len()];
    for r in routes.iter().filter(|r| r.enabled) {
        if let Voice::Speech { model, .. } = &r.voice {
            need[model.idx()] = true;
        }
    }
    need
}

/// 選んでいるルートが無いモデルは、最後に使ってからこれだけ経ったら解放する
/// (ルートのオン/オフを往復しても解放→再 warm-up しない)
const IDLE_UNLOAD: Duration = Duration::from_secs(10 * 60);
/// 1文の合成を待つ上限 (Qwen の max_seconds 30 秒 × RTF ~1.3 + GPU 競合の余裕)。超えたら Vulkan のハングとみて項目を error にする
const SYNTH_TIMEOUT: Duration = Duration::from_secs(90);

// ---- FFI (speech.h より必要な分だけ) ----

type Status = c_int; // 0 OK, 1 CANCELLED, <0 エラー
const CANCELLED: Status = 1;
const OPT_VOICE: c_int = 0;
const OPT_LANGUAGE: c_int = 1;
const OPT_SEED: c_int = 2;
const OPT_SPEED: c_int = 3;
const OPT_MAX_SECONDS: c_int = 7;
const OPT_INSTRUCTIONS: c_int = 20;
const DEVICE_GPU: c_int = 1;
const DEVICE_IGPU: c_int = 2;
type AudioCb = unsafe extern "C" fn(*const f32, usize, *mut c_void) -> c_int;
type P = *mut c_void;

macro_rules! api {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            _lib: libloading::Library,
        }
        impl Api {
            /// # Safety
            /// speech.dll (C API 4.x) を読み、関数の型は speech.h に合わせてあること
            unsafe fn open(path: &Path) -> anyhow::Result<Self> {
                unsafe {
                    #[cfg(windows)]
                    let lib: libloading::Library = {
                        use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR};
                        // DLL_LOAD_DIR では Win32 形式の絶対パスが必要 (/ 区切りでは隣の DLL が見つからない)。
                        let path = path.canonicalize().context("resolve speech.dll path")?;
                        Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)?.into()
                    };
                    #[cfg(not(windows))]
                    let lib = libloading::Library::new(path)?;
                    Ok(Api {
                        $($name: *lib.get(concat!(stringify!($name), "\0").as_bytes())?,)*
                        _lib: lib,
                    })
                }
            }
        }
    };
}

api! {
    speech_api_version_major: fn() -> c_int;
    speech_status_name: fn(Status) -> *const c_char;
    speech_last_error: fn() -> *const c_char;
    speech_device_count: fn() -> usize;
    speech_device_description: fn(usize) -> *const c_char;
    speech_device_get_kind: fn(usize, *mut c_int) -> Status;
    speech_load_params_new: fn(*mut P) -> Status;
    speech_load_params_free: fn(P);
    speech_load_params_set_device: fn(P, *const c_char) -> Status;
    speech_model_load: fn(*const c_char, P, *mut P) -> Status;
    speech_model_free: fn(P);
    speech_model_get_info: fn(P, *mut P) -> Status;
    speech_model_info_sample_rate: fn(P) -> c_int;
    speech_model_info_free: fn(P);
    speech_voice_add: fn(P, *const c_char, *const c_char) -> Status;
    speech_request_new: fn(P, *mut P) -> Status;
    speech_request_free: fn(P);
    speech_request_set_text: fn(P, *const c_char) -> Status;
    speech_request_set_string: fn(P, c_int, *const c_char) -> Status;
    speech_request_set_int: fn(P, c_int, i64) -> Status;
    speech_request_set_float: fn(P, c_int, f64) -> Status;
    speech_request_cancel: fn(P);
    speech_synthesize: fn(P, AudioCb, *mut c_void) -> Status;
}

fn cstr(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

fn c(s: &str) -> anyhow::Result<CString> {
    CString::new(s).context("NUL in string")
}

impl Api {
    /// 失敗の理由は呼んだスレッドの speech_last_error (直後に読む)
    fn check(&self, st: Status, what: &str) -> anyhow::Result<()> {
        if st < 0 {
            unsafe { bail!("{what}: {} ({})", cstr((self.speech_last_error)()), cstr((self.speech_status_name)(st))) }
        }
        Ok(())
    }
}

unsafe extern "C" fn on_audio(p: *const f32, n: usize, user: *mut c_void) -> c_int {
    let out = unsafe { &mut *(user as *mut Vec<f32>) };
    out.extend_from_slice(unsafe { std::slice::from_raw_parts(p, n) });
    0
}

/// speech.dll を読み、C API 4.x と GPU (Vulkan) があることを確かめる → (Api, GPU 名)
fn open_lib(dll: &Path) -> Result<(Arc<Api>, String), AppError> {
    // Safety: SHA-256 を確かめた speech.dll (C API 4.x) で、関数の型は speech.h に合わせてある
    let api = unsafe { Api::open(dll) }
        .map_err(|e| coded(Code::DllLoad, format!("speech.dll could not be loaded; the GPU driver (Vulkan runtime) may be missing: {e:#}")))?;
    let major = unsafe { (api.speech_api_version_major)() };
    if major != 4 {
        return Err(coded(Code::DllApi, format!("speech.dll C API {major}.x is not supported (expected 4.x)")).into());
    }
    // ponytail: 最初のデバイス列挙は speech.cpp が環境変数を設定する (他スレッドの環境変数読み出しと競合しうる)。
    // 問題が出たら起動直後の他スレッドが動く前に済ませる。
    let gpu = (0..unsafe { (api.speech_device_count)() }).find_map(|i| {
        let mut kind = -1;
        let ok = unsafe { (api.speech_device_get_kind)(i, &mut kind) } == 0;
        (ok && (kind == DEVICE_GPU || kind == DEVICE_IGPU)).then(|| cstr(unsafe { (api.speech_device_description)(i) }))
    });
    let gpu = gpu.ok_or_else(|| coded(Code::NoGpu, "no GPU (Vulkan) found; local TTS needs a GPU"))?;
    Ok((Arc::new(api), gpu))
}

// ---- 状態 ----

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum SpeechState {
    NotInstalled,
    Downloading,
    /// 導入済みで、使うルートが無いので読み込んでいない
    Idle,
    Loading,
    Warming,
    Ready,
    Unavailable,
    Error,
}

#[derive(Serialize, Clone)]
pub struct SpeechEngine {
    model: Model,
    state: SpeechState,
    /// error / unavailable の理由、ready の警告 (読めなかった参照声)
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<AppError>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SpeechInfo {
    /// speech.dll が使える GPU の名前
    gpu: Option<String>,
    /// この版の全ランタイム DLL が導入済み (旧版・欠損は false → DL で更新)
    runtime_installed: bool,
    /// speech.dll の zip のサイズ (表示用)
    runtime_bytes: u64,
    engines: Vec<SpeechEngine>,
    qwen_speakers: &'static [&'static str],
    supertonic_voices: &'static [&'static str],
}

enum Cmd {
    /// GPU のモデルは speech.dll が要る (Supertonic は None)
    Load(Option<Arc<Api>>),
    /// 解放し終えたら ack (ファイルを消す前に待つ)
    Unload(Option<Sender<()>>),
    Synth(Job),
    AddVoice { id: String, path: PathBuf, reply: Sender<anyhow::Result<()>> },
}

/// (サンプルレート, mono)。None = 取り消された
type Synthesized = Option<(u32, Vec<f32>)>;

struct Job {
    text: String,
    voice: SpeechVoice,
    speed: f32,
    log_id: u64,
    cancel: Arc<AtomicBool>,
    reply: Sender<anyhow::Result<Synthesized>>,
}

/// 実行中のリクエスト (別スレッドから speech_request_cancel するため)
struct Running {
    log_id: u64,
    req: usize,
    api: Arc<Api>,
}

struct Slot {
    tx: Sender<Cmd>,
    installed: AtomicBool,
    downloading: AtomicBool,
    /// Load を送った (Unload を送るまで)
    wanted: AtomicBool,
    /// 有効なルートが選んでいる (`needed`)。外れたらそこからアイドルの計測を始める
    pinned: AtomicBool,
    last_used: Mutex<Instant>,
    /// ワーカーの状態 (導入済みで lib が使えるときに表に出る)
    state: Mutex<(SpeechState, Option<AppError>)>,
    running: Mutex<Option<Running>>,
}

pub struct Speech {
    app: AppHandle,
    /// `<app_data>/speech`: speech.dll, LICENSE-*.txt, models/*.gguf
    dir: PathBuf,
    /// Err = 使えない理由 (未導入なら not_installed)
    lib: Mutex<Result<Arc<Api>, AppError>>,
    gpu: Mutex<Option<String>>,
    slots: [Slot; Model::ALL.len()],
    /// config の読み出しから Load/Unload の送信までを1つずつ (古いルートで後から上書きしない)
    sync_lock: Mutex<()>,
    runtime_installed: AtomicBool,
    pub downloading: AtomicBool,
    pub cancel_download: AtomicBool,
}

impl Speech {
    pub fn new(app: AppHandle, data_dir: &Path) -> Self {
        let slots = Model::ALL.map(|m| {
            let (tx, rx) = channel();
            let app = app.clone();
            std::thread::Builder::new()
                .name(format!("speech {m:?}"))
                .spawn(move || worker(app, m, rx))
                .expect("spawn speech thread");
            Slot {
                tx,
                installed: AtomicBool::new(false),
                downloading: AtomicBool::new(false),
                wanted: AtomicBool::new(false),
                pinned: AtomicBool::new(false),
                last_used: Mutex::new(Instant::now()),
                state: Mutex::new((SpeechState::Idle, None)),
                running: Mutex::default(),
            }
        });
        // アイドルになったモデルの解放
        let timer = app.clone();
        std::thread::Builder::new()
            .name("speech idle".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(60));
                    if let Some(st) = timer.try_state::<AppState>() {
                        st.speech.sync();
                    }
                }
            })
            .expect("spawn speech idle thread");
        Speech {
            app,
            dir: data_dir.join("speech"),
            lib: Mutex::new(Err(coded(Code::NotInstalled, "not installed").into())),
            gpu: Mutex::default(),
            slots,
            sync_lock: Mutex::default(),
            runtime_installed: AtomicBool::new(false),
            downloading: AtomicBool::new(false),
            cancel_download: AtomicBool::new(false),
        }
    }

    fn runtime_dir(&self) -> PathBuf {
        self.dir.join(concat!("runtime-", speech_version!()))
    }

    fn model_path(&self, m: Model) -> PathBuf {
        self.dir.join("models").join(m.file())
    }

    fn engine(&self, m: Model) -> SpeechEngine {
        let s = &self.slots[m.idx()];
        let (state, message) = if s.downloading.load(Ordering::SeqCst) {
            (SpeechState::Downloading, None)
        } else if !s.installed.load(Ordering::SeqCst) {
            (SpeechState::NotInstalled, None)
        } else if let (true, Err(e)) = (m.gpu(), &*lock(&self.lib)) {
            (SpeechState::Unavailable, Some(e.clone()))
        } else {
            lock(&s.state).clone()
        };
        SpeechEngine { model: m, state, message }
    }

    pub fn info(&self) -> SpeechInfo {
        SpeechInfo {
            gpu: lock(&self.gpu).clone(),
            runtime_installed: self.runtime_installed.load(Ordering::Acquire),
            runtime_bytes: ZIP.size,
            engines: Model::ALL.map(|m| self.engine(m)).into(),
            qwen_speakers: &QWEN_SPEAKERS,
            supertonic_voices: &crate::supertonic::VOICES,
        }
    }

    fn emit(&self) {
        let _ = self.app.emit("speech", self.info());
    }

    fn set_state(&self, m: Model, state: SpeechState, message: Option<AppError>) {
        #[cfg(debug_assertions)]
        eprintln!("speech {m:?}: {state:?} {message:?}");
        *lock(&self.slots[m.idx()].state) = (state, message);
        self.emit();
    }

    pub fn set_downloading(&self, m: Model, on: bool) {
        self.slots[m.idx()].downloading.store(on, Ordering::SeqCst);
        self.emit();
    }

    /// このモデルで読みたい: 使った時刻を記録し、読み込んでいなければ読み込みを始める。
    /// 今 ready か (ロード中は false: その発話は Google で読み、ready になってからの発話をこのモデルで読む)
    pub fn usable(&self, m: Model) -> bool {
        // sync (アイドルの解放) と同時に走らないように: 使った直後に Unload されないよう時刻の記録も中で
        let _g = lock(&self.sync_lock);
        let s = &self.slots[m.idx()];
        *lock(&s.last_used) = Instant::now();
        let api = lock(&self.lib).as_ref().ok().cloned();
        if s.installed.load(Ordering::SeqCst)
            && (api.is_some() || !m.gpu())
            && !s.wanted.swap(true, Ordering::SeqCst)
        {
            self.set_state(m, SpeechState::Loading, None);
            let _ = s.tx.send(Cmd::Load(api));
        }
        ready(self.engine(m).state)
    }

    /// 起動時: 前回の中途ファイル (`.part`) を消してから `refresh`。
    /// ダウンロード中の `.part` を消さないよう、掃除は DL が始まりうる前の起動時だけ
    pub fn startup(&self) {
        let st = self.model_path(Model::Supertonic);
        remove_parts(&[self.dir.clone(), self.runtime_dir(), self.dir.join("models"), st.clone(), st.join("onnx"), st.join("voice_styles")]);
        self.refresh();
    }

    /// ダウンロード操作の最後に呼ぶ (`finish_download`)。`refresh` と古い版の掃除が済むまで、呼び出し側は次のダウンロードを始めさせない
    pub fn finish_download(&self, m: Model, download_ok: bool) {
        let (dir, runtime) = (&self.dir, self.runtime_dir());
        let cancel = &self.cancel_download;
        finish_download(
            m,
            download_ok,
            || self.refresh(),
            || lock(&self.lib).is_ok(),
            cancel,
            || remove_old_runtimes(dir, &runtime, RUNTIME_DLLS, &OLD_RELEASES, cancel),
        );
    }

    /// 導入状態を調べ直し (SHA-256 確認)、speech.dll を読み、ルートに合わせてロード/アンロードする。
    /// 初回は手で置いた gguf の SHA-256 を取るので数秒かかる (呼び出し側はバックグラウンドで)。
    pub fn refresh(&self) {
        for m in Model::ALL {
            let ok = match m {
                Model::Supertonic => crate::supertonic::installed(&self.model_path(m)),
                _ => verified(&self.model_path(m), m.asset().size, m.asset().sha256),
            };
            self.slots[m.idx()].installed.store(ok, Ordering::SeqCst);
        }
        let dir = self.runtime_dir();
        let installed = runtime_verified(&dir, RUNTIME_DLLS);
        self.runtime_installed.store(installed, Ordering::Release);
        if !installed || lock(&self.lib).is_err() {
            let r = if installed { open_lib(&dir.join("speech.dll")) } else { Err(runtime_absent(&self.dir, &dir)) };
            *lock(&self.gpu) = r.as_ref().ok().map(|(_, gpu)| gpu.clone());
            *lock(&self.lib) = r.map(|(api, _)| api);
        }
        self.emit();
        self.sync();
    }

    /// 有効なルートが選んでいるモデルを読み込み、選ばれていないモデルは最後に使ってから IDLE_UNLOAD 経ったら解放する。
    /// ルートは呼んだ時点の config から読む
    pub fn sync(&self) {
        let _g = lock(&self.sync_lock);
        let need = needed(&lock(&self.app.state::<AppState>().config).routes);
        let api = lock(&self.lib).as_ref().ok().cloned();
        for m in Model::ALL {
            let s = &self.slots[m.idx()];
            let pinned = need[m.idx()];
            if s.pinned.swap(pinned, Ordering::SeqCst) && !pinned {
                *lock(&s.last_used) = Instant::now();
            }
            let wanted = s.wanted.load(Ordering::SeqCst);
            let idle = lock(&s.last_used).elapsed() >= IDLE_UNLOAD;
            let want = s.installed.load(Ordering::SeqCst) && (api.is_some() || !m.gpu()) && (pinned || (wanted && !idle));
            if want == wanted {
                continue;
            }
            s.wanted.store(want, Ordering::SeqCst);
            let cmd = if want {
                // ワーカーが受け取る前の enqueue でも「ロード中」と分かるように先に出す
                self.set_state(m, SpeechState::Loading, None);
                Cmd::Load(api.clone())
            } else {
                Cmd::Unload(None)
            };
            let _ = s.tx.send(cmd);
        }
    }

    /// エラーからの再試行: いったん解放してから読み直す
    pub fn reload(&self) {
        for s in &self.slots {
            s.wanted.store(false, Ordering::SeqCst);
            let _ = s.tx.send(Cmd::Unload(None));
        }
        self.refresh();
    }

    /// モデルを解放してからファイルを消す
    pub fn delete_model(&self, m: Model) -> anyhow::Result<()> {
        let s = &self.slots[m.idx()];
        s.wanted.store(false, Ordering::SeqCst);
        let (ack, done) = channel();
        s.tx.send(Cmd::Unload(Some(ack))).map_err(|_| coded(Code::ThreadStopped, "speech thread stopped"))?;
        done.recv().map_err(|_| coded(Code::ThreadStopped, "speech thread stopped"))?;
        let path = self.model_path(m);
        let _ = std::fs::remove_file(marker(&path));
        if path.is_dir() {
            std::fs::remove_dir_all(&path).with_context(|| format!("remove {}", path.display()))?;
        } else if path.exists() {
            std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
        }
        s.installed.store(false, Ordering::SeqCst);
        self.emit();
        self.sync();
        Ok(())
    }

    /// 1文を合成する (tts スレッドから呼び、ワーカーの結果を待つ)。Ok(None) = 取り消された。
    /// 待つ間も取り消しを見る (GPU がハングしても skip / stop_all で tts スレッドが戻る)。SYNTH_TIMEOUT を超えたら error。
    /// ponytail: 文ごとに全サンプルを受けてから再生する。Qwen は 0.08 秒ずつ音を返すので、
    /// 最初の音を早めたくなったらチャンクを Clip にして流す (ストリーミング再生)。
    pub fn synth(
        &self,
        voice: &SpeechVoice,
        text: &str,
        speed: f32,
        log_id: u64,
        cancel: &Arc<AtomicBool>,
    ) -> anyhow::Result<Synthesized> {
        let (reply, rx) = channel();
        let job = Job { text: text.to_owned(), voice: voice.clone(), speed, log_id, cancel: cancel.clone(), reply };
        self.slots[voice.model.idx()].tx.send(Cmd::Synth(job)).map_err(|_| coded(Code::ThreadStopped, "speech thread stopped"))?;
        let deadline = Instant::now() + SYNTH_TIMEOUT;
        let r = loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(r) => break r,
                Err(RecvTimeoutError::Disconnected) => bail!(coded(Code::ThreadStopped, "speech thread stopped")),
                // ワーカーはまだ合成中でも戻る (結果は捨てられる)
                Err(RecvTimeoutError::Timeout) if cancel.load(Ordering::Relaxed) => return Ok(None),
                Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    self.cancel(log_id);
                    bail!(coded(Code::SpeechTimeout, format!("local TTS did not finish in {} s (the GPU may be stuck)", SYNTH_TIMEOUT.as_secs())));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        Ok(r?.map(|(rate, mut pcm)| {
            postprocess(&mut pcm, rate);
            (rate, pcm)
        }))
    }

    /// skip / stop_all: その項目を合成中なら止める (~0.5 秒で止まる)
    pub fn cancel(&self, log_id: u64) {
        for s in &self.slots {
            if let Some(r) = lock(&s.running).as_ref().filter(|r| r.log_id == log_id) {
                // Safety: running はワーカーが request を free する前に外すので、ここで見えている間は有効
                unsafe { (r.api.speech_request_cancel)(r.req as P) };
            }
        }
    }

    /// 読み込み中の Irodori に参照声を足す (読み込んでいなければ次のロード時に voices/ から読む)
    pub fn add_voice(&self, id: &str, path: &Path) -> anyhow::Result<()> {
        for model in Model::ALL.into_iter().filter(|m| m.is_irodori()) {
            let (reply, rx) = channel();
            let cmd = Cmd::AddVoice { id: id.to_owned(), path: path.to_owned(), reply };
            self.slots[model.idx()].tx.send(cmd).map_err(|_| coded(Code::ThreadStopped, "speech thread stopped"))?;
            rx.recv().map_err(|_| coded(Code::ThreadStopped, "speech thread stopped"))??;
        }
        Ok(())
    }
}

/// 合成に回してよい状態か (ロード中は待たせない)
fn ready(state: SpeechState) -> bool {
    state == SpeechState::Ready
}

/// 前回の中途ファイル (`*.part`) を消す
fn remove_parts(dirs: &[PathBuf]) {
    for d in dirs {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "part") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

// ---- ワーカー ----

/// 読み込んだモデル。ワーカースレッドの外に出さない
struct Loaded {
    api: Arc<Api>,
    model: P,
    rate: u32,
    /// 足した参照声の id (speech.cpp は同じ名前の2回目の voice_add をエラーにする)
    voices: HashSet<String>,
    /// ロード時に足せなかった参照声 (SpeechEngine.message に出す)
    warning: Option<AppError>,
}

impl Drop for Loaded {
    fn drop(&mut self) {
        unsafe { (self.api.speech_model_free)(self.model) };
    }
}

/// request はモデルより先に free する (synth の中で必ず落ちる)
struct Request<'a>(&'a Api, P);

impl Drop for Request<'_> {
    fn drop(&mut self) {
        unsafe { (self.0.speech_request_free)(self.1) };
    }
}

/// ワーカーが持つ読み込み済みのモデル
enum Backend {
    Speech(Loaded),
    Supertonic(Box<crate::supertonic::Tts>),
}

impl Backend {
    fn warning(&self) -> Option<AppError> {
        match self {
            Backend::Speech(l) => l.warning.clone(),
            Backend::Supertonic(_) => None,
        }
    }
}

fn worker(app: AppHandle, m: Model, rx: Receiver<Cmd>) {
    let run = || {
        let mut loaded: Option<Backend> = None;
        for cmd in rx {
            let sp = &app.state::<AppState>().speech;
            match cmd {
                Cmd::Load(api) => {
                    if let Some(l) = &loaded {
                        sp.set_state(m, SpeechState::Ready, l.warning());
                        continue;
                    }
                    sp.set_state(m, SpeechState::Loading, None);
                    let r = match (m, api) {
                        (Model::Supertonic, _) => load_supertonic(&app, &sp.model_path(m)).map(|t| Backend::Supertonic(Box::new(t))),
                        (_, Some(api)) => load(&app, &api, m, &sp.model_path(m)).map(Backend::Speech),
                        (_, None) => Err((SpeechState::Unavailable, anyhow!("speech.dll is not loaded"))),
                    };
                    match r {
                        Ok(l) => {
                            sp.set_state(m, SpeechState::Ready, l.warning());
                            loaded = Some(l);
                        }
                        Err((state, e)) => sp.set_state(m, state, Some(e.into())),
                    }
                }
                Cmd::Unload(ack) => {
                    drop(loaded.take());
                    sp.set_state(m, SpeechState::Idle, None);
                    if let Some(a) = ack {
                        let _ = a.send(());
                    }
                }
                Cmd::Synth(job) => {
                    let r = match &mut loaded {
                        _ if job.cancel.load(Ordering::Relaxed) => Ok(None),
                        Some(Backend::Speech(l)) => synth(l, &job, &sp.slots[m.idx()].running).map(|o| o.map(|pcm| (l.rate, pcm))),
                        Some(Backend::Supertonic(t)) => {
                            let rate = t.sample_rate();
                            t.synth(&job.text, job.voice.lang, &job.voice.voice, job.speed, &job.cancel).map(|o| o.map(|pcm| (rate, pcm)))
                        }
                        None => Err(coded(Code::SpeechNotLoaded, "local TTS model is not loaded").into()),
                    };
                    let _ = job.reply.send(r);
                }
                Cmd::AddVoice { id, path, reply } => {
                    // ロード時に voices/ から足し済みなら成功扱い (ロード中に登録したとき)
                    let r = match &mut loaded {
                        Some(Backend::Speech(l)) => voice_add(l, &id, &path),
                        _ => Ok(()),
                    };
                    let _ = reply.send(r);
                }
            }
        }
    };
    if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned());
        app.state::<AppState>().speech.set_state(m, SpeechState::Error, Some(coded(Code::ThreadStopped, format!("speech thread died: {msg:?}")).into()));
    }
}

/// device="gpu" 固定で読み (失敗は unavailable: 黙って CPU にしない。CPU は RTF 4〜28 で実用外)、
/// 参照声を足し、短文を1回合成して温める (初回はシェーダのコンパイルで Qwen ~67 秒 / Irodori ~28 秒)。
/// 温めは自前の1回だけ (set_warmup は使わない): 実際と同じ経路 (Qwen は en・ryan) を通し、その間を warming として出せる
fn load(app: &AppHandle, api: &Arc<Api>, m: Model, path: &Path) -> Result<Loaded, (SpeechState, anyhow::Error)> {
    let mut l = load_model(api, path)?;
    let st = app.state::<AppState>();
    if m.is_irodori() {
        let failed: Vec<(String, String)> = crate::voices::list(&st.voices_dir)
            .into_iter()
            .filter_map(|v| {
                let e = voice_add(&mut l, &v.id, &crate::voices::wav_path(&st.voices_dir, &v.id)).err()?;
                Some((v.name.clone(), format!("reference voice \"{}\" could not be loaded: {e:#}", v.name)))
            })
            .collect();
        if !failed.is_empty() {
            let (names, messages): (Vec<_>, Vec<_>) = failed.into_iter().unzip();
            l.warning = Some(coded_arg(Code::RefLoadFailed, names.join("、"), messages.join("; ")).into());
        }
    }
    st.speech.set_state(m, SpeechState::Warming, None);
    warm_up(&l, m).map_err(|e| (SpeechState::Error, e))?;
    Ok(l)
}

/// GPU に読み、サンプルレートを取る
fn load_model(api: &Arc<Api>, path: &Path) -> Result<Loaded, (SpeechState, anyhow::Error)> {
    let err = |e| (SpeechState::Error, e);
    let path = c(path.to_str().ok_or_else(|| err(anyhow!("model path is not UTF-8")))?).map_err(err)?;
    let mut lp: P = std::ptr::null_mut();
    let mut model: P = std::ptr::null_mut();
    unsafe {
        api.check((api.speech_load_params_new)(&mut lp), "load_params_new").map_err(err)?;
        // last_error は次の呼び出しで消えるので、load_params_free の前に check する
        let r = api.check((api.speech_load_params_set_device)(lp, c"gpu".as_ptr()), "set_device").map_err(err).and_then(|()| {
            api.check((api.speech_model_load)(path.as_ptr(), lp, &mut model), "model_load")
                .map_err(|e| (SpeechState::Unavailable, e))
        });
        (api.speech_load_params_free)(lp);
        r?;
    }
    let mut l = Loaded { api: api.clone(), model, rate: 0, voices: HashSet::new(), warning: None };
    unsafe {
        let mut info: P = std::ptr::null_mut();
        api.check((api.speech_model_get_info)(model, &mut info), "model_get_info").map_err(err)?;
        l.rate = (api.speech_model_info_sample_rate)(info).max(0) as u32;
        (api.speech_model_info_free)(info);
    }
    Ok(l)
}

/// 実際と同じ経路で短文を1回合成する
fn warm_up(l: &Loaded, m: Model) -> anyhow::Result<()> {
    let (text, voice, lang) = match m {
        Model::Qwen => ("Hello.", "ryan", "en"),
        Model::Irodori | Model::IrodoriV5 | Model::Supertonic => ("こんにちは。", "none", ""),
    };
    let (reply, _rx) = channel();
    let voice = SpeechVoice { model: m, voice: voice.into(), lang, instructions: String::new() };
    let job = Job { text: text.into(), voice, speed: 1.0, log_id: 0, cancel: Arc::default(), reply };
    synth(l, &job, &Mutex::default())?;
    Ok(())
}

/// VOICEVOX の onnxruntime で読み、短文を1回合成して温める (初回の合成だけ遅い)
fn load_supertonic(app: &AppHandle, dir: &Path) -> Result<crate::supertonic::Tts, (SpeechState, anyhow::Error)> {
    let st = app.state::<AppState>();
    let err = |e| (SpeechState::Error, e);
    let mut t = crate::supertonic::Tts::load(dir, &models::ort_dll(&st.vv_dir)).map_err(err)?;
    st.speech.set_state(Model::Supertonic, SpeechState::Warming, None);
    t.synth("Hello.", "en", crate::supertonic::DEFAULT_VOICE, 1.0, &AtomicBool::new(false)).map_err(err)?;
    Ok(t)
}

/// 足し済みの id は何もしない
fn voice_add(l: &mut Loaded, id: &str, path: &Path) -> anyhow::Result<()> {
    if l.voices.contains(id) {
        return Ok(());
    }
    let path = c(path.to_str().context("voice path is not UTF-8")?)?;
    l.api.check(unsafe { (l.api.speech_voice_add)(l.model, c(id)?.as_ptr(), path.as_ptr()) }, "voice_add")?;
    l.voices.insert(id.to_owned());
    Ok(())
}

/// Ok(None) = 取り消された
fn synth(l: &Loaded, job: &Job, running: &Mutex<Option<Running>>) -> anyhow::Result<Option<Vec<f32>>> {
    let api = &*l.api;
    let mut req: P = std::ptr::null_mut();
    api.check(unsafe { (api.speech_request_new)(l.model, &mut req) }, "request_new")?;
    let req = Request(api, req);
    let v = &job.voice;
    unsafe {
        api.check((api.speech_request_set_text)(req.1, c(&job.text)?.as_ptr()), "text")?;
        api.check((api.speech_request_set_string)(req.1, OPT_VOICE, c(&v.voice)?.as_ptr()), "voice")?;
        // 同じ声質で読ませる (Irodori の none は seed ごとに声が変わる)
        api.check((api.speech_request_set_int)(req.1, OPT_SEED, 42), "seed")?;
        match v.model {
            // ponytail: Qwen3-TTS 0.6B は speed を受けない (ルートの速さは効かない)。要るなら合成後にタイムストレッチ
            Model::Qwen => {
                api.check((api.speech_request_set_string)(req.1, OPT_LANGUAGE, c(v.lang)?.as_ptr()), "language")?;
                // 1文の上限 (モデルの上限 655 秒まで喋り続けないように)
                api.check((api.speech_request_set_float)(req.1, OPT_MAX_SECONDS, 30.0), "max_seconds")?;
            }
            Model::Irodori | Model::IrodoriV5 => {
                if !v.instructions.trim().is_empty() {
                    api.check((api.speech_request_set_string)(req.1, OPT_INSTRUCTIONS, c(v.instructions.trim())?.as_ptr()), "instructions")?;
                }
                if (job.speed - 1.0).abs() > 0.01 {
                    api.check((api.speech_request_set_float)(req.1, OPT_SPEED, job.speed.clamp(0.5, 2.0) as f64), "speed")?;
                }
            }
            Model::Supertonic => bail!("Supertonic 3 does not run on speech.dll"),
        }
    }
    *lock(running) = Some(Running { log_id: job.log_id, req: req.1 as usize, api: l.api.clone() });
    let mut out: Vec<f32> = Vec::new();
    // 登録の直後に立った取り消しも拾う (cancel() は running を見てから request_cancel する)
    let st = if job.cancel.load(Ordering::Relaxed) {
        CANCELLED
    } else {
        unsafe { (api.speech_synthesize)(req.1, on_audio, &mut out as *mut Vec<f32> as *mut c_void) }
    };
    *lock(running) = None; // request を free する前に外す
    if st == CANCELLED {
        #[cfg(debug_assertions)]
        eprintln!("speech: request for log #{} cancelled", job.log_id);
        return Ok(None);
    }
    api.check(st, "synthesize")?;
    Ok(Some(out))
}

// ---- 音量・無音 ----

/// 冒頭の無音を切り (Qwen 0.6B は 0.45〜0.69 秒の無音から始まる)、音量を揃える (Qwen は RMS -30dBFS と小さい)。
/// 目標は RMS -20dBFS、ピークは -1dBFS まで、増幅は 20dB まで (無音に近い文でノイズを持ち上げない)。
pub fn postprocess(pcm: &mut Vec<f32>, rate: u32) {
    let peak = pcm.iter().fold(0f32, |a, x| a.max(x.abs()));
    if peak <= 1e-4 {
        return;
    }
    // ピークから -30dB を初めて超えた所の 50ms 手前から
    let start = pcm.iter().position(|x| x.abs() > peak * 0.0316).unwrap_or(0);
    pcm.drain(..start.saturating_sub(rate as usize / 20));
    let rms = (pcm.iter().map(|x| x * x).sum::<f32>() / pcm.len() as f32).sqrt();
    let gain = (0.1 / rms).min(0.891 / peak).min(10.0);
    pcm.iter_mut().for_each(|x| *x *= gain);
}

// ---- 導入確認・ダウンロード ----

/// SHA-256 を確かめた印 (`<file>.sha256`)
pub(crate) fn marker(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".sha256");
    PathBuf::from(s)
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// サイズが合い SHA-256 の印があれば導入済み。印が無ければ (手で置いたファイル) 一度だけ SHA-256 を取って印を書く
pub(crate) fn verified(path: &Path, size: u64, sha256: &str) -> bool {
    if std::fs::metadata(path).map(|m| m.len()).ok() != Some(size) {
        return false;
    }
    let mark = marker(path);
    if std::fs::read_to_string(&mark).is_ok_and(|s| s.trim() == sha256) {
        return true;
    }
    let ok = sha256_file(path).is_ok_and(|h| h == sha256);
    if ok {
        let _ = std::fs::write(&mark, sha256);
    } else {
        eprintln!("{}: size/sha256 mismatch", path.display());
    }
    ok
}

/// 足りないもの (speech.dll・指定モデル) だけ DL し、LICENSE 本文 (アプリに内蔵) を書き出す。各ファイルは `.part` に書いて SHA-256 を確かめてから rename。
pub async fn download(app: &AppHandle, m: Model) -> anyhow::Result<()> {
    let st = app.state::<AppState>();
    let sp = &st.speech;
    let cancel = &sp.cancel_download;
    if m == Model::Supertonic {
        return crate::supertonic::download(app, &sp.model_path(m), &st.vv_dir, cancel).await;
    }
    let client = models::client()?;
    std::fs::create_dir_all(sp.dir.join("models"))?;
    let runtime = sp.runtime_dir();
    if !runtime_verified(&runtime, RUNTIME_DLLS) {
        fetch_runtime(app, &client, &sp.dir, &runtime, cancel).await.context("speech.cpp runtime")?;
    }
    for l in &LICENSES {
        if let (Some(file), Some(text)) = (l.file, l.text) {
            std::fs::write(sp.dir.join(file), text)?;
        }
    }
    let dest = sp.model_path(m);
    if !verified(&dest, m.asset().size, m.asset().sha256) {
        // エラー文にはファイル名が入っている
        models::fetch(app, &client, m.asset(), &dest, cancel).await?;
        std::fs::write(marker(&dest), m.asset().sha256)?;
    }
    Ok(())
}

/// モデル用の .sha256 キャッシュは DLL には使わない。同じサイズの破損もロード前に検出する。
fn runtime_verified(dir: &Path, dlls: &[(&str, u64, &str)]) -> bool {
    dlls.iter().all(|&(name, size, sha)| dll_verified(&dir.join(name), size, sha))
}

fn dll_verified(path: &Path, size: u64, sha: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == size) && sha256_file(path).is_ok_and(|h| h == sha)
}

/// 版ごとのディレクトリに導入する。旧版の DLL・モデルは更新失敗や中断の影響を受けない。
fn install_runtime(bytes: &[u8], dir: &Path, dlls: &[(&str, u64, &str)]) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    for &(name, size, sha) in dlls {
        let dest = dir.join(name);
        if dll_verified(&dest, size, sha) {
            continue;
        }
        let part = dest.with_extension("dll.part");
        let result = (|| -> anyhow::Result<()> {
            let entry = zip_entry(bytes, name)?;
            let mut file = std::fs::File::create(&part)?;
            let written = std::io::copy(&mut entry.take(size + 1), &mut file)?;
            file.sync_all()?;
            drop(file);
            ensure!(written == size && sha256_file(&part)? == sha, "{name}: size/sha256 mismatch ({written} bytes)");
            std::fs::rename(&part, &dest)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result.with_context(|| name.to_owned())?;
    }
    Ok(())
}

/// リンク (シンボリックリンク・ジャンクションなどの再解析ポイント) ではない
fn is_plain(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if meta.file_attributes() & 0x400 != 0 {
            return false; // FILE_ATTRIBUTE_REPARSE_POINT
        }
    }
    !meta.file_type().is_symlink()
}

/// 「更新が必要」の判定用 (削除してよいかの判定ではない): speech フォルダー直下の `runtime-<数字>.<数字>.<数字>` で、
/// 今の版 (`current`) でない、本物のフォルダー。ファイル・リンク・形の違う名前 (`runtime-0.19.0.bak` など) は含めない
fn old_runtime_dirs(speech_dir: &Path, current: &Path) -> Vec<PathBuf> {
    let is_version = |v: &str| v.split('.').count() == 3 && v.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    std::fs::read_dir(speech_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().and_then(|n| n.strip_prefix("runtime-")).is_some_and(is_version))
        .filter(|e| Some(e.file_name().as_os_str()) != current.file_name())
        .filter(|e| e.path().symlink_metadata().is_ok_and(|m| m.is_dir() && is_plain(&m)))
        .map(|e| e.path())
        .collect()
}

/// (ファイル名, サイズ, SHA-256)
type Dll<'a> = (&'a str, u64, &'a str);

/// アプリが過去に配った古い版の表。**消してよいのは、中身がこの表と一致するものだけ** (名前が合うだけの利用者のファイルは消さない)。
/// 新しい版が出ても増やさない (公開版 v2.1.0 の旧配置と、未公開の開発版 `a143d49` の 0.19.0 の 2 つだけ)。
struct OldReleases<'a> {
    /// (`runtime-<版>` のフォルダー名, その版の DLL の表)
    runtimes: &'a [(&'a str, &'a [Dll<'a>])],
    /// 旧配置の speech.dll (公開版 v2.1.0 の speech.cpp 0.16.0)。`speech.dll.sha256` はこの SHA-256 の文字列だけを持つファイル
    legacy: Dll<'a>,
}

/// 開発版 (`a143d49`) の speech.cpp 0.19.0 の DLL 13 本 (その時点の `RUNTIME_DLLS`)
const RUNTIME_0_19_0: &[Dll] = &[
    ("ggml-base.dll", 906_752, "9e8a04cf184567ec2eeba8742bbd4b908a00521e84e06d29bed5a3269cd4b371"),
    ("ggml-cpu-alderlake.dll", 1_181_696, "d2770874cb4635cb42811d14609ac2815fa00771036bb7074dc8a796ca7ac888"),
    ("ggml-cpu-cannonlake.dll", 1_225_216, "0795664960fbd2e71ffa648152c1271ef3474faf408c39c97abc0c9c9e942177"),
    ("ggml-cpu-cascadelake.dll", 1_232_384, "9aec2716cc2d4b7972fbe82134f3ce51e35cc62334b304694de47dd23994ee7a"),
    ("ggml-cpu-haswell.dll", 1_183_232, "2daeca18c8f8875f604e0f94dec9148cf88bff9082e8eafcf0b29799d894ad1c"),
    ("ggml-cpu-icelake.dll", 1_232_384, "1575a6a175a44dfd14575ec7a641cdb455f9746e2b43fb46679a5d0fe74d46b6"),
    ("ggml-cpu-sandybridge.dll", 1_224_192, "c7a94eca99fa42553d41ee45558c4e10672f5bbca8183dc73546e243008fbeff"),
    ("ggml-cpu-skylakex.dll", 1_225_216, "aed935724909704ea206eeea2cd284b6b7b6a121104a5e927ec2f9b9a8ebda25"),
    ("ggml-cpu-sse42.dll", 1_026_048, "db843d808ba7be9279be3259488cf41bb2fb512354aefdfe1c319dc458e62a73"),
    ("ggml-cpu-x64.dll", 1_032_192, "ea5098ca3320cdb161ec38c0f6f76d105f156880b19300e5ed78a62bb0ad0fa9"),
    ("ggml-vulkan.dll", 41_857_536, "34de8ca1e9e404db70648adbcc96bd8d6e2856b18a6869df3095ad876cd1436f"),
    ("ggml.dll", 177_664, "640e978f21a6c2be58ab60137a936640d14a647135d36eb39a09bfefc959d28d"),
    ("speech.dll", 3_011_072, "bcbccb609f85ef9c6215ba0d361da4f749b8299dc489ca8381e58ab472c9d535"),
];

const OLD_RELEASES: OldReleases = OldReleases {
    runtimes: &[("runtime-0.19.0", RUNTIME_0_19_0)],
    // v2.1.0 の `DLL_SIZE` / `DLL_SHA256`
    legacy: ("speech.dll", 45_921_792, "ed6f66f4f3aae4000c6cca018b1144a4480372bc89b0f4d61941e9a207a02caf"),
};
const LEGACY_MARKER: &str = "speech.dll.sha256";
/// 別プロセス (旧版のアプリ) が使っている・導入しているかもしれないとみなす、最後の更新からの時間 (目安。実行中かどうかを確かめるものではない)
const RECENT: Duration = Duration::from_secs(10 * 60);

/// 最近更新された (時刻が読めない・未来のときも、安全側で最近とみなす)
fn recently_touched(meta: &std::fs::Metadata) -> bool {
    meta.modified().ok().and_then(|t| t.elapsed().ok()).is_none_or(|e| e < RECENT)
}

/// リンクでない本物のフォルダー
fn is_plain_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir() && is_plain(&m))
}

/// 候補のファイルが、表のとおりの (ふつうの・最近更新されていない・サイズが合い SHA-256 が合う) 配布物か。
/// SHA-256 はサイズが合うときだけ計算する
fn is_known_file(path: &Path, size: u64, sha: &str) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file() && is_plain(&m) && !recently_touched(&m) && m.len() == size) && sha256_file(path).is_ok_and(|h| h == sha)
}

/// 古い `runtime-<版>` の削除計画。フォルダーが本物で最近更新されておらず、中の**すべて**が表の名前で内容も表と一致するときだけ、
/// そのファイルを返す (1 つでも違うもの・未知のもの・リンク・`.part` があれば None、空のフォルダーも None)
fn plan_old_runtime_dir(dir: &Path, table: &[Dll]) -> Option<Vec<PathBuf>> {
    let meta = dir.symlink_metadata().ok()?;
    if !meta.is_dir() || !is_plain(&meta) || recently_touched(&meta) {
        return None;
    }
    let mut files = Vec::new();
    for e in std::fs::read_dir(dir).ok()? {
        let e = e.ok()?;
        let name = e.file_name();
        let &(_, size, sha) = table.iter().find(|d| Some(d.0) == name.to_str())?;
        if !is_known_file(&e.path(), size, sha) {
            return None;
        }
        files.push(e.path());
    }
    (!files.is_empty()).then_some(files)
}

/// 旧配置の `speech.dll.sha256`: 中身が既知の SHA-256 の文字列 (前後の空白・改行は無視) のときだけ
fn is_known_marker(path: &Path, sha: &str) -> bool {
    let ok = |m: &std::fs::Metadata| m.is_file() && is_plain(m) && !recently_touched(m) && m.len() <= 256;
    path.symlink_metadata().is_ok_and(|m| ok(&m)) && std::fs::read_to_string(path).is_ok_and(|t| t.trim() == sha)
}

/// 掃除でやること (計画)。確かめた中身がそのまま消す対象
#[derive(Debug, Default, PartialEq)]
struct Plan {
    /// 消すファイル
    files: Vec<PathBuf>,
    /// 中身を全部消した後に、空なら `remove_dir` (再帰でない) で消すフォルダー
    dirs: Vec<PathBuf>,
}

/// 掃除全体を見送る条件を確かめ、消してよいものを選ぶ。何も見送れなくても、確かめた中身が表と合うものだけを返す。
/// 掃除全体を見送る (空の計画): データのフォルダーから `speech` までの経路 (ルートまで全部) のどれかがリンク・再解析ポイントか確認できない、
/// 今の版の全 DLL が (リンクでなく) SHA-256 まで通らない、`speech` の一覧が取れない・1 つでも項目が読めない、
/// `speech` 直下に `*.part` がある (別のアプリが取得中かもしれない)。
/// 候補ごとに残す: 10 分以内に更新された・名前か中身が表と違う・リンクのもの
fn plan_cleanup(speech_dir: &Path, runtime: &Path, dlls: &[Dll], old: &OldReleases) -> Plan {
    let none = Plan::default();
    if speech_dir.ancestors().filter(|a| !a.as_os_str().is_empty()).any(|a| !is_plain_dir(a)) || !is_plain_dir(runtime) {
        return none;
    }
    let runtime_plain = dlls.iter().all(|d| runtime.join(d.0).symlink_metadata().is_ok_and(|m| m.is_file() && is_plain(&m)));
    if !runtime_plain || !runtime_verified(runtime, dlls) {
        return none;
    }
    let Ok(read) = std::fs::read_dir(speech_dir) else { return none };
    let mut entries = Vec::new();
    for e in read {
        let Ok(e) = e else { return none };
        entries.push(e);
    }
    if entries.iter().any(|e| e.path().extension().is_some_and(|x| x == "part")) {
        return none;
    }
    let mut plan = Plan::default();
    for e in entries {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(&(_, table)) = old.runtimes.iter().find(|r| r.0 == name).filter(|_| Some(e.file_name().as_os_str()) != runtime.file_name()) {
            if let Some(files) = plan_old_runtime_dir(&e.path(), table) {
                plan.files.extend(files);
                plan.dirs.push(e.path());
            }
        } else if (name == old.legacy.0 && is_known_file(&e.path(), old.legacy.1, old.legacy.2)) || (name == LEGACY_MARKER && is_known_marker(&e.path(), old.legacy.2)) {
            plan.files.push(e.path());
        }
    }
    plan
}

/// 計画を実行する。**最初の削除の直前に**取り消しをもう一度見る。使用中などで消せなくても無視する
fn run_plan(plan: &Plan, cancel: &AtomicBool) {
    if plan.files.is_empty() || cancel.load(Ordering::SeqCst) {
        return;
    }
    for f in &plan.files {
        let _ = std::fs::remove_file(f);
    }
    // 空になったときだけ消える (計画のあとに入った未知の項目があれば、消さない)
    for d in &plan.dirs {
        let _ = std::fs::remove_dir(d);
    }
}

/// 古い版のファイルを消す (計画 → 実行)。消すのは、アプリが過去に配った物と内容が一致するものだけ。
/// models・参照声・設定・リンク・利用者のファイルには触れず、リンクの先もたどらない
fn remove_old_runtimes(speech_dir: &Path, runtime: &Path, dlls: &[Dll], old: &OldReleases, cancel: &AtomicBool) {
    run_plan(&plan_cleanup(speech_dir, runtime, dlls, old), cancel);
}

/// ダウンロード操作の完了: 導入状態を調べ直し (`refresh` = 新しい版を読み込む)、そのあとで、次の条件がそろえば掃除する (最後に 1 回)。
/// speech.cpp を使うモデル (Supertonic は対象外) のダウンロードが最後まで成功し、新しい版が読み込めて (`open_lib` まで成功)、
/// 取り消されていない。取り消しは、掃除に入る直前と、最初の削除の直前にも見る
fn finish_download(m: Model, download_ok: bool, refresh: impl FnOnce(), loaded: impl FnOnce() -> bool, cancel: &AtomicBool, clean: impl FnOnce()) {
    refresh();
    if download_ok && m.gpu() && loaded() && !cancel.load(Ordering::SeqCst) {
        clean();
    }
}

/// runtime が使えない理由。何も入っていなければ「無い」(ダウンロード)、旧版 (旧配置の speech.dll・古い `runtime-<版>`) や
/// 現行版の欠け・破損は「更新が必要」
fn runtime_absent(speech_dir: &Path, runtime: &Path) -> AppError {
    if runtime.exists() || speech_dir.join("speech.dll").exists() || !old_runtime_dirs(speech_dir, runtime).is_empty() {
        coded(Code::DllDamaged, "the speech.cpp runtime is outdated, incomplete or damaged; press Download in the Local TTS settings to update it").into()
    } else {
        coded(Code::DllMissing, "speech.dll is missing; press Download in the Local TTS settings to get it again").into()
    }
}

async fn fetch_runtime(app: &AppHandle, client: &reqwest::Client, speech_dir: &Path, runtime: &Path, cancel: &AtomicBool) -> anyhow::Result<()> {
    let zip = speech_dir.join("speech.zip.part");
    let r = async {
        models::fetch_inner(app, client, &ZIP, &zip, cancel).await?;
        let (zip, runtime) = (zip.clone(), runtime.to_owned());
        tauri::async_runtime::spawn_blocking(move || install_runtime(&std::fs::read(zip)?, &runtime, RUNTIME_DLLS)).await?
    }
    .await;
    let _ = std::fs::remove_file(&zip);
    r
}

/// zip (SHA-256 を確かめた speech.cpp の配布物) から1ファイルを読む。中央ディレクトリで場所を引き、stored / deflate のみ。
/// ponytail: zip64・暗号化は非対応 (この配布物には無い)。配布物の形式が変わったら zip crate を入れる。
fn zip_entry<'a>(zip: &'a [u8], name: &str) -> anyhow::Result<Box<dyn std::io::Read + 'a>> {
    let u16_at = |i: usize| zip.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).context("truncated zip");
    let u32_at = |i: usize| zip.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).context("truncated zip");
    let eocd = (0..zip.len().saturating_sub(21)).rev().find(|&i| zip[i..].starts_with(b"PK\x05\x06")).context("not a zip")?;
    let mut p = u32_at(eocd + 16)?;
    for _ in 0..u16_at(eocd + 10)? {
        ensure!(zip.get(p..p + 4) == Some(b"PK\x01\x02"), "bad zip central directory");
        let (method, size, name_len) = (u16_at(p + 10)?, u32_at(p + 20)?, u16_at(p + 28)?);
        let (extra, comment, local) = (u16_at(p + 30)?, u16_at(p + 32)?, u32_at(p + 42)?);
        if zip.get(p + 46..p + 46 + name_len) == Some(name.as_bytes()) {
            ensure!(zip.get(local..local + 4) == Some(b"PK\x03\x04"), "bad zip local header");
            let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let data = zip.get(start..start + size).context("truncated zip")?;
            return match method {
                0 => Ok(Box::new(data)),
                8 => Ok(Box::new(flate2::read::DeflateDecoder::new(data))),
                m => bail!("unsupported zip compression {m}"),
            };
        }
        p += 46 + name_len + extra + comment;
    }
    bail!("{name} not found in zip")
}

#[cfg(test)]
mod benchmark;

#[cfg(test)]
mod tests {
    use super::*;

    /// (名前, 圧縮方式 0=stored 8=deflate, 中身 (圧縮済み)) を持つ最小の zip を組み立てる
    fn build_zip(entries: &[(&str, u16, &[u8])]) -> Vec<u8> {
        let mut z = Vec::new();
        let mut cd = Vec::new();
        for &(name, method, data) in entries {
            let off = z.len() as u32;
            let mut local = b"PK\x03\x04".to_vec();
            local.extend_from_slice(&[20, 0, 0, 0]);
            local.extend_from_slice(&method.to_le_bytes());
            local.extend_from_slice(&[0; 16]);
            local.extend_from_slice(&(name.len() as u16).to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(name.as_bytes());
            z.extend_from_slice(&local);
            z.extend_from_slice(data);
            let mut c = b"PK\x01\x02".to_vec();
            c.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
            c.extend_from_slice(&method.to_le_bytes());
            c.extend_from_slice(&[0; 8]);
            c.extend_from_slice(&(data.len() as u32).to_le_bytes());
            c.extend_from_slice(&[0; 4]);
            c.extend_from_slice(&(name.len() as u16).to_le_bytes());
            c.extend_from_slice(&[0; 12]);
            c.extend_from_slice(&off.to_le_bytes());
            c.extend_from_slice(name.as_bytes());
            cd.extend_from_slice(&c);
        }
        let cd_off = z.len() as u32;
        z.extend_from_slice(&cd);
        z.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        z.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        z.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        z.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        z.extend_from_slice(&cd_off.to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z
    }

    #[test]
    fn reads_zip_entry() {
        // stored の "a.txt" と deflate の "b.txt" を持つ最小の zip
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut enc, b"world world world").unwrap();
        let z = build_zip(&[("a.txt", 0, b"hello"), ("b.txt", 8, &enc.finish().unwrap())]);
        let read = |n: &str| {
            let mut s = String::new();
            zip_entry(&z, n).map(|mut r| r.read_to_string(&mut s).map(|_| s)).map(|r| r.unwrap())
        };
        assert_eq!(read("a.txt").unwrap(), "hello");
        assert_eq!(read("b.txt").unwrap(), "world world world");
        assert!(read("c.txt").is_err());
        assert!(zip_entry(b"not a zip at all, no eocd here", "a").is_err());
    }

    fn speech(voice: &str) -> Voice {
        Voice::Speech { model: Model::Qwen, voice: voice.into(), instructions: None }
    }

    fn sv(model: Model, voice: &str, lang: &'static str) -> Option<Speaker> {
        Some(Speaker::Speech(SpeechVoice { model, voice: voice.into(), lang, instructions: String::new() }))
    }

    #[test]
    fn routing_rules() {
        let all = |_: Model| true;
        let none = |_: Model| false;
        let vv = Voice::Voicevox { style_id: 3 };
        let iro = Voice::Speech { model: Model::Irodori, voice: "none".into(), instructions: Some("低い声".into()) };
        // 日本語はルートの声
        assert_eq!(choose(&vv, "Japanese", all), Some(Speaker::Voicevox(3)));
        assert_eq!(choose(&vv, "", all), Some(Speaker::Voicevox(3)), "空 = 日本語");
        assert_eq!(
            choose(&iro, "Japanese", all),
            Some(Speaker::Speech(SpeechVoice { model: Model::Irodori, voice: "none".into(), lang: "ja", instructions: "低い声".into() }))
        );
        assert_eq!(choose(&speech("aiden"), "Japanese", all), sv(Model::Qwen, "aiden", "ja"));
        // 日本語以外: Qwen が使えれば言語の既定の話者、ルートで Qwen の話者を指定していればそれ
        assert_eq!(choose(&vv, "English", all), sv(Model::Qwen, "ryan", "en"));
        assert_eq!(choose(&iro, "Chinese Traditional", all), sv(Model::Qwen, "serena", "zh"));
        assert_eq!(choose(&vv, "Korean", all), sv(Model::Qwen, "sohee", "ko"));
        assert_eq!(choose(&vv, "French", all), sv(Model::Qwen, "ryan", "fr"));
        assert_eq!(choose(&speech("vivian"), "English", all), sv(Model::Qwen, "vivian", "en"));
        // Qwen 非対応言語・Qwen が使えない → Google。声が Google なら全部 Google
        assert_eq!(choose(&vv, "Thai", all), Some(Speaker::Google("th")));
        assert_eq!(choose(&vv, "English", none), Some(Speaker::Google("en")));
        assert_eq!(choose(&iro, "Japanese", none), Some(Speaker::Google("ja")));
        assert_eq!(choose(&Voice::Google, "English", all), Some(Speaker::Google("en")));
        assert_eq!(choose(&Voice::Google, "Japanese", all), Some(Speaker::Google("ja")));
        assert_eq!(choose(&vv, "Klingon", all), None);
        // ロード中 (loading / warming) は自分の声でも待たずに Google
        for st in [SpeechState::Loading, SpeechState::Warming, SpeechState::Idle, SpeechState::Error] {
            let loading = |_: Model| ready(st);
            assert_eq!(choose(&iro, "Japanese", loading), Some(Speaker::Google("ja")));
            assert_eq!(choose(&vv, "English", loading), Some(Speaker::Google("en")));
            assert_eq!(choose(&speech("ryan"), "German", loading), Some(Speaker::Google("de")));
        }
        // usable は使いたいモデルについてだけ聞く (ロードのきっかけになる)
        let asked = std::cell::RefCell::new(vec![]);
        let spy = |m: Model| {
            asked.borrow_mut().push(m);
            false
        };
        choose(&vv, "Japanese", spy);
        choose(&vv, "Thai", spy);
        choose(&Voice::Google, "English", spy);
        assert!(asked.borrow().is_empty());
        choose(&vv, "English", spy);
        choose(&iro, "Japanese", spy);
        assert_eq!(*asked.borrow(), [Model::Qwen, Model::Supertonic, Model::Irodori]);
    }

    #[test]
    fn routing_supertonic() {
        let all = |_: Model| true;
        let only_st = |m: Model| m == Model::Supertonic;
        let vv = Voice::Voicevox { style_id: 3 };
        let st = |v: &str| Voice::Speech { model: Model::Supertonic, voice: v.into(), instructions: None };
        // Qwen が使えなければ Supertonic (既定の声)、Qwen 非対応の言語も Supertonic
        assert_eq!(choose(&vv, "English", only_st), sv(Model::Supertonic, "F1", "en"));
        assert_eq!(choose(&vv, "Vietnamese", all), sv(Model::Supertonic, "F1", "vi"));
        // Qwen が使えれば Qwen が先 (GPU を入れた人)。ルートの声が Supertonic なら Supertonic が先
        assert_eq!(choose(&vv, "English", all), sv(Model::Qwen, "ryan", "en"));
        assert_eq!(choose(&st("M2"), "English", all), sv(Model::Supertonic, "M2", "en"));
        assert_eq!(choose(&st("M2"), "Japanese", all), sv(Model::Supertonic, "M2", "ja"));
        // 中国語・タイ語は Supertonic に無い → Qwen か Google
        assert_eq!(choose(&st("M2"), "Chinese Simplified", all), sv(Model::Qwen, "serena", "zh"));
        assert_eq!(choose(&st("M2"), "Chinese Simplified", only_st), Some(Speaker::Google("zh-CN")));
        assert_eq!(choose(&vv, "Thai", all), Some(Speaker::Google("th")));
        let mut routes = crate::config::Config::default_with(None).routes;
        routes[1].voice = st("F3");
        assert_eq!(needed(&routes), [false, false, true, false]);
    }

    #[test]
    fn needed_models() {
        let mut routes = crate::config::Config::default_with(None).routes; // reader (有効, VOICEVOX)
        assert_eq!(needed(&routes), [false; 4], "VOICEVOX だけなら Qwen も常駐させない (日本語以外は使うときに読む)");
        routes[0].voice = Voice::Speech { model: Model::Irodori, voice: "none".into(), instructions: None };
        assert_eq!(needed(&routes), [false; 4], "無効なルートは数えない");
        routes[0].enabled = true;
        assert_eq!(needed(&routes), [false, true, false, false], "Irodori を選んでも Qwen は常駐させない");
        routes[1].voice = speech("ryan");
        assert_eq!(needed(&routes), [true, true, false, false]);
        routes[1].voice = Voice::Speech { model: Model::IrodoriV5, voice: "none".into(), instructions: None };
        assert_eq!(needed(&routes), [false, true, false, true]);
    }

    #[test]
    fn removes_only_part_files() {
        let dir = std::env::temp_dir().join(format!("vrct-tts-parts-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        for f in ["speech.dll", "speech.zip.part", "models/a.gguf", "models/a.part", "models/a.gguf.sha256"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        remove_parts(&[dir.clone(), dir.join("models"), dir.join("missing")]);
        assert!(dir.join("speech.dll").exists() && dir.join("models/a.gguf").exists() && dir.join("models/a.gguf.sha256").exists());
        assert!(!dir.join("speech.zip.part").exists() && !dir.join("models/a.part").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn incomplete_or_damaged_runtime_is_not_installed() {
        let dir = std::env::temp_dir().join(format!("vrct-tts-runtime-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("speech.dll"), b"old").unwrap();
        assert!(!runtime_verified(&dir, RUNTIME_DLLS));
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let dlls = [("speech.dll", 3, sha), ("ggml.dll", 3, sha)];
        std::fs::write(dir.join("speech.dll"), b"abc").unwrap();
        assert!(!runtime_verified(&dir, &dlls), "ggml.dll is missing");
        let ggml = dir.join("ggml.dll");
        std::fs::write(&ggml, b"abc").unwrap();
        assert!(runtime_verified(&dir, &dlls));
        std::fs::write(&ggml, b"bad").unwrap();
        std::fs::write(marker(&ggml), sha).unwrap();
        assert!(!runtime_verified(&dir, &dlls), "same-size corruption with a stale marker");
        assert!(install_runtime(b"invalid ZIP", &dir, RUNTIME_DLLS).is_err());
        assert_eq!(std::fs::read(dir.join("speech.dll")).unwrap(), b"abc");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // ---- 旧版の判定・掃除 ----

    use std::collections::BTreeMap;
    use std::sync::atomic::AtomicBool;

    const ABC_SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const TEST_DLLS: [Dll; 2] = [("speech.dll", 3, ABC_SHA), ("ggml.dll", 3, ABC_SHA)];
    /// 試験用の偽の配布物の表: 0.19.0 の DLL 2 本と旧配置の speech.dll は、どれも中身が `abc`
    const TEST_OLD: OldReleases = OldReleases { runtimes: &[("runtime-0.19.0", &TEST_DLLS as &[Dll])], legacy: ("speech.dll", 3, ABC_SHA) };
    const OLD_AGE: &[u8] = b"abc";

    /// データのフォルダー (`<tmp>/vrct-tts-<name>-<pid>`)。中に `speech` を作る
    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vrct-tts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("speech")).unwrap();
        d
    }

    fn put(p: &Path, body: &[u8]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    /// 更新時刻を 1 時間前にする (掃除は 10 分以内に更新されたものを避けるので、古いものとして置く)
    fn age(p: &Path) {
        let mut o = std::fs::OpenOptions::new();
        o.write(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut o, 0x0200_0000); // フォルダーも開く (FILE_FLAG_BACKUP_SEMANTICS)
        o.open(p).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
    }

    /// 古い時刻で置く
    fn put_aged(p: &Path, body: &[u8]) {
        put(p, body);
        age(p);
    }

    /// 中身ごとの一覧 (リンクはたどらず名前だけ)。保護するものが「存在」だけでなく中身も同じことを比べる
    fn snapshot(dir: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let m = e.path().symlink_metadata().unwrap();
                let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned();
                if m.is_file() && is_plain(&m) {
                    out.insert(rel, Some(std::fs::read(e.path()).unwrap()));
                } else {
                    out.insert(rel.clone(), None);
                    if m.is_dir() && is_plain(&m) {
                        walk(root, &e.path(), out);
                    }
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    /// ジャンクション (Windows。管理者権限が要らない)
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        let st = std::process::Command::new("cmd").arg("/C").arg("mklink").arg("/J").arg(link).arg(target).output().unwrap();
        assert!(st.status.success(), "mklink {link:?}: {}{}", String::from_utf8_lossy(&st.stdout), String::from_utf8_lossy(&st.stderr));
    }

    /// リンクだけを外す (先は消さない)
    #[cfg(windows)]
    fn unlink(link: &Path) {
        std::fs::remove_dir(link).unwrap();
    }

    fn good_zip() -> Vec<u8> {
        build_zip(&[("speech.dll", 0, b"abc"), ("ggml.dll", 0, b"abc")])
    }

    /// 今の版を導入する (本番と同じ install_runtime)
    fn install_current(speech: &Path) -> PathBuf {
        let cur = speech.join("runtime-0.20.0");
        install_runtime(&good_zip(), &cur, &TEST_DLLS).unwrap();
        assert!(runtime_verified(&cur, &TEST_DLLS));
        cur
    }

    /// 掃除 (計画 → 実行)
    fn clean(speech: &Path, cur: &Path) {
        remove_old_runtimes(speech, cur, &TEST_DLLS, &TEST_OLD, &AtomicBool::new(false));
    }

    /// 古い版 (アプリが配った `runtime-0.19.0` の DLL と旧配置)。中身は表のとおりで、時刻は古い
    fn put_old(speech: &Path) -> Vec<PathBuf> {
        for o in ["runtime-0.19.0/speech.dll", "runtime-0.19.0/ggml.dll", "speech.dll"] {
            put_aged(&speech.join(o), OLD_AGE);
        }
        put_aged(&speech.join("speech.dll.sha256"), format!("  {ABC_SHA}\r\n").as_bytes());
        age(&speech.join("runtime-0.19.0"));
        ["runtime-0.19.0", "speech.dll", "speech.dll.sha256"].iter().map(|o| speech.join(o)).collect()
    }

    /// 消してはいけないもの (データのフォルダー全体)
    fn put_keepers(data: &Path) {
        let s = data.join("speech");
        for k in ["models/a.gguf", "models/a.gguf.sha256", "models/a.part", "LICENSE-speech.cpp.txt", "runtime-0.19.0.bak/speech.dll", "runtime-latest/speech.dll", "runtime-/x"] {
            put(&s.join(k), k.as_bytes());
        }
        // 名前の形は合うが、アプリが配った版と確認できない (将来の版・知らない版・同じ形のユーザーのフォルダー)。中身が `abc` でも残る
        for k in ["runtime-0.21.0/speech.dll", "runtime-0.16.0/speech.dll", "runtime-0.16.0/ggml.dll", "runtime-9.9.9/ref.wav"] {
            put_aged(&s.join(k), OLD_AGE);
        }
        for d in ["runtime-0.21.0", "runtime-0.16.0", "runtime-9.9.9"] {
            age(&s.join(d));
        }
        put(&s.join("runtime-0.18.0"), b"a file, not a folder");
        put(&data.join("voices/ref.wav"), b"RIFF ref voice");
        put(&data.join("config.json"), b"{}");
    }

    #[test]
    fn old_runtime_is_update_needed() {
        let data = temp("absent");
        let dir = data.join("speech");
        let cur = dir.join("runtime-0.20.0");
        let code = |d: &Path| runtime_absent(d, &cur).code;
        assert_eq!(code(&dir), Code::DllMissing, "何も入っていない");
        // 形の違う名前・ファイルは旧版ではない
        for n in ["runtime-0.19.0.bak", "runtime-latest", "runtime-", "runtime-1.2", "runtime-1.2.x", "runtime-1..2", "xruntime-0.19.0", "models"] {
            std::fs::create_dir_all(dir.join(n)).unwrap();
        }
        put(&dir.join("runtime-0.18.0"), b"x"); // 名前は合うがファイル
        put(&dir.join("speech.dll.sha256"), b"x"); // マーカーだけでは旧版と言わない
        assert_eq!(code(&dir), Code::DllMissing);
        // 旧配置の speech.dll
        put(&dir.join("speech.dll"), b"x");
        assert_eq!(code(&dir), Code::DllDamaged);
        std::fs::remove_file(dir.join("speech.dll")).unwrap();
        assert_eq!(code(&dir), Code::DllMissing);
        // 前の版 (v0.19.0) の runtime
        std::fs::create_dir_all(dir.join("runtime-0.19.0")).unwrap();
        assert_eq!(code(&dir), Code::DllDamaged);
        std::fs::remove_dir_all(dir.join("runtime-0.19.0")).unwrap();
        assert_eq!(code(&dir), Code::DllMissing);
        // 欠けた・壊れた現行版は今まで通り
        std::fs::create_dir_all(&cur).unwrap();
        assert_eq!(code(&dir), Code::DllDamaged);
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn runtime_link_is_not_old_version() {
        let data = temp("absent-link");
        let target = temp("absent-link-target");
        let dir = data.join("speech");
        junction(&dir.join("runtime-0.19.0"), &target);
        assert_eq!(runtime_absent(&dir, &dir.join("runtime-0.20.0")).code, Code::DllMissing);
        unlink(&dir.join("runtime-0.19.0"));
        std::fs::remove_dir_all(&data).unwrap();
        std::fs::remove_dir_all(&target).unwrap();
    }

    #[test]
    fn old_release_tables_are_sane() {
        let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        assert!(OLD_RELEASES.runtimes.iter().all(|r| r.0 != concat!("runtime-", speech_version!())), "今の版は旧版に入れない");
        assert_eq!(OLD_RELEASES.runtimes.len(), 1, "新しい版が出ても増やさない (0.19.0 だけ)");
        assert_eq!(RUNTIME_0_19_0.len(), 13);
        assert!(RUNTIME_0_19_0.iter().all(|d| d.0.ends_with(".dll") && d.1 > 0 && hex(d.2)));
        assert!(RUNTIME_0_19_0.iter().all(|d| RUNTIME_DLLS.iter().any(|c| c.0 == d.0)), "名前は今の表と同じ");
        assert!(hex(OLD_RELEASES.legacy.2) && OLD_RELEASES.legacy.1 == 45_921_792);
    }

    #[test]
    fn cleans_only_files_matching_known_releases() {
        let data = temp("clean");
        let speech = data.join("speech");
        put_keepers(&data);
        let old = put_old(&speech);
        let cur = install_current(&speech);
        let before = snapshot(&data);
        clean(&speech, &cur);
        assert!(runtime_verified(&cur, &TEST_DLLS), "今の版は残る");
        assert!(old.iter().all(|p| !p.exists()), "表と一致する古い版 (フォルダーごと)・旧配置・sha256 は消える");
        // 消えたのは古い版の 4 ファイルとフォルダーだけ。残りは中身まで同じ
        let mut expect = before.clone();
        expect.retain(|k, _| !(k == "speech\\runtime-0.19.0" || k.starts_with("speech\\runtime-0.19.0\\") || k == "speech\\speech.dll" || k == "speech\\speech.dll.sha256"));
        assert_eq!(snapshot(&data), expect);
        clean(&speech, &cur); // 2 回目も同じ
        assert_eq!(snapshot(&data), expect);
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn same_name_with_other_content_is_left_alone() {
        // 名前は同じでも、中身が配布物と違う (利用者が置いた別のファイル) ものは消さない
        let data = temp("content");
        let speech = data.join("speech");
        let cur = install_current(&speech);
        // 旧版のフォルダー: 1 本でも中身が違えば、フォルダー全体 (中身が合う DLL も) 触れない
        put_aged(&speech.join("runtime-0.19.0/speech.dll"), OLD_AGE);
        put_aged(&speech.join("runtime-0.19.0/ggml.dll"), b"xyz"); // サイズは合うが SHA-256 が違う
        age(&speech.join("runtime-0.19.0"));
        // 旧配置: 同じサイズの別の中身・サイズが違う中身・別の SHA-256 の文字列
        put_aged(&speech.join("speech.dll"), b"xyz");
        put_aged(&speech.join("speech.dll.sha256"), b"0000");
        let before = snapshot(&data);
        clean(&speech, &cur);
        assert_eq!(snapshot(&data), before, "同サイズ・別の中身");
        put_aged(&speech.join("speech.dll"), b"abcd"); // サイズが違う
        let before = snapshot(&data);
        clean(&speech, &cur);
        assert_eq!(snapshot(&data), before, "別のサイズ");
        // 中身が配布物と同じものだけが消える (sha256 の文字列は前後の空白・改行を無視)
        put_aged(&speech.join("speech.dll"), OLD_AGE);
        put_aged(&speech.join("speech.dll.sha256"), format!("\n{ABC_SHA}  \n").as_bytes());
        clean(&speech, &cur);
        assert!(!speech.join("speech.dll").exists() && !speech.join("speech.dll.sha256").exists());
        assert!(speech.join("runtime-0.19.0").exists(), "旧版のフォルダーは中身が違うまま残る");
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn empty_same_name_folder_is_left_alone() {
        let data = temp("empty");
        let speech = data.join("speech");
        let cur = install_current(&speech);
        std::fs::create_dir_all(speech.join("runtime-0.19.0")).unwrap();
        age(&speech.join("runtime-0.19.0"));
        let before = snapshot(&data);
        clean(&speech, &cur);
        assert_eq!(snapshot(&data), before);
        assert!(speech.join("runtime-0.19.0").is_dir(), "空の同名フォルダーは消さない");
        // ほかに消すものがある掃除 (旧配置) と一緒でも、空の同名フォルダーは消さない
        put_aged(&speech.join("speech.dll"), OLD_AGE);
        clean(&speech, &cur);
        assert!(!speech.join("speech.dll").exists(), "旧配置は消える");
        assert!(speech.join("runtime-0.19.0").is_dir(), "空の同名フォルダーは残る");
        // 既知の中身を消した結果、空になったときだけ消える
        put_aged(&speech.join("runtime-0.19.0/ggml.dll"), OLD_AGE);
        age(&speech.join("runtime-0.19.0"));
        clean(&speech, &cur);
        assert!(!speech.join("runtime-0.19.0").exists());
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn old_runtime_with_unknown_content_is_left_alone() {
        // 知らないファイル・フォルダー・参照音声が 1 つでもあれば、そのフォルダーは (DLL も) 触れない
        for (i, extra) in ["ref.wav", "notes/readme.txt", "ggml.dll.bak", "SPEECH.DLL.part", "speech.dll.sha256"].into_iter().enumerate() {
            let data = temp(&format!("unknown{i}"));
            let speech = data.join("speech");
            let cur = install_current(&speech);
            put_aged(&speech.join("runtime-0.19.0/speech.dll"), OLD_AGE);
            put_aged(&speech.join("runtime-0.19.0").join(extra), b"user data");
            age(&speech.join("runtime-0.19.0"));
            let before = snapshot(&data);
            clean(&speech, &cur);
            assert_eq!(snapshot(&data), before, "{extra}");
            std::fs::remove_dir_all(&data).unwrap();
        }
    }

    #[test]
    fn current_runtime_must_be_verified_and_plain() {
        let data = temp("gates");
        let speech = data.join("speech");
        put_keepers(&data);
        put_old(&speech);
        let cur = speech.join("runtime-0.20.0");
        let before = snapshot(&data);
        clean(&speech, &cur); // 今の版が無い
        assert_eq!(snapshot(&data), before);
        // 導入が失敗した (壊れた zip・DLL 不足・ハッシュ違い・サイズ違い): 中途ファイルが残っても、今の版の照合が通らず何も消えない
        for zip in [
            b"invalid ZIP".to_vec(),
            build_zip(&[("speech.dll", 0, b"abc")]),
            build_zip(&[("speech.dll", 0, b"abc"), ("ggml.dll", 0, b"bad")]),
            build_zip(&[("speech.dll", 0, b"abc"), ("ggml.dll", 0, b"abcd")]),
        ] {
            assert!(install_runtime(&zip, &cur, &TEST_DLLS).is_err() && !runtime_verified(&cur, &TEST_DLLS));
            let partial = snapshot(&data);
            clean(&speech, &cur);
            assert_eq!(snapshot(&data), partial);
        }
        std::fs::remove_dir_all(&cur).unwrap();
        // 今の版の欠け・同じサイズの破損
        install_current(&speech);
        std::fs::remove_file(cur.join("ggml.dll")).unwrap();
        clean(&speech, &cur);
        put(&cur.join("ggml.dll"), b"bad");
        let broken = snapshot(&data);
        clean(&speech, &cur);
        assert_eq!(snapshot(&data), broken);
        // 全部そろえば消える
        put(&cur.join("ggml.dll"), b"abc");
        clean(&speech, &cur);
        assert!(!speech.join("runtime-0.19.0").exists() && !speech.join("speech.dll").exists());
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn finish_download_cleans_last_and_only_when_everything_succeeded() {
        use std::cell::RefCell;
        let run = |m: Model, ok: bool, loaded: bool, cancel: bool| {
            let log = RefCell::new(Vec::new());
            finish_download(
                m,
                ok,
                || log.borrow_mut().push("refresh"),
                || {
                    log.borrow_mut().push("loaded?");
                    loaded
                },
                &AtomicBool::new(cancel),
                || log.borrow_mut().push("clean"),
            );
            log.into_inner()
        };
        // 成功 (speech.cpp を使うモデルならどれも): 調べ直し (読み込み) → 読めたか → 掃除、の順
        for m in [Model::Qwen, Model::Irodori, Model::IrodoriV5] {
            assert_eq!(run(m, true, true, false), ["refresh", "loaded?", "clean"]);
        }
        // ダウンロードの失敗・中断 / 読み込めない / 取り消された / Supertonic (speech.cpp ではない) は、調べ直しだけで掃除しない
        for (m, ok, loaded, cancel) in [(Model::Qwen, false, true, false), (Model::Qwen, true, false, false), (Model::Qwen, true, true, true), (Model::Supertonic, true, true, false)] {
            let log = run(m, ok, loaded, cancel);
            assert_eq!(log[0], "refresh");
            assert!(!log.contains(&"clean"), "{m:?} ok={ok} loaded={loaded} cancel={cancel}: {log:?}");
        }
    }

    #[test]
    fn cancel_is_checked_right_before_the_first_deletion() {
        let data = temp("cancel");
        let speech = data.join("speech");
        put_keepers(&data);
        put_old(&speech);
        let cur = install_current(&speech);
        let before = snapshot(&data);
        // 計画 (検証と列挙) が終わったあとで取り消されたら、何も消えない
        let plan = plan_cleanup(&speech, &cur, &TEST_DLLS, &TEST_OLD);
        assert!(plan.files.len() == 4 && plan.dirs.len() == 1);
        let cancel = AtomicBool::new(false);
        cancel.store(true, Ordering::SeqCst);
        run_plan(&plan, &cancel);
        assert_eq!(snapshot(&data), before);
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn folder_is_removed_non_recursively() {
        // 計画のあと (検査後・削除前) に旧版のフォルダーへ未知の項目が足されても、フォルダーごと消さない
        let data = temp("race");
        let speech = data.join("speech");
        put_old(&speech);
        let cur = install_current(&speech);
        let plan = plan_cleanup(&speech, &cur, &TEST_DLLS, &TEST_OLD);
        put(&speech.join("runtime-0.19.0/ref.wav"), b"user data added after the check");
        run_plan(&plan, &AtomicBool::new(false));
        assert!(!speech.join("runtime-0.19.0/speech.dll").exists(), "計画した既知のファイルは消える");
        assert_eq!(std::fs::read(speech.join("runtime-0.19.0/ref.wav")).unwrap(), b"user data added after the check");
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn busy_old_versions_are_left_alone() {
        // 最近更新された (別のアプリが展開中かもしれない)・.part がある (導入の途中) 旧版は触れない
        let data = temp("busy");
        let speech = data.join("speech");
        let cur = install_current(&speech);
        put_old(&speech);
        let old_dir = speech.join("runtime-0.19.0");

        // speech フォルダー直下の .part (別のアプリの ZIP / DLL の取得中) は、掃除全体を見送る
        put(&speech.join("speech.zip.part"), b"half");
        let snap = snapshot(&data);
        clean(&speech, &cur);
        assert_eq!(snapshot(&data), snap, "speech.zip.part がある");
        std::fs::remove_file(speech.join("speech.zip.part")).unwrap();

        // 旧版のファイルが今書かれた。その旧版のフォルダーだけ残る (旧配置は消える)
        put(&old_dir.join("ggml.dll"), OLD_AGE);
        let snap = snapshot(&old_dir);
        clean(&speech, &cur);
        assert_eq!(snapshot(&old_dir), snap, "旧版のファイルが最近更新された");
        assert!(!speech.join("speech.dll").exists(), "旧配置は消える");

        // 旧版のフォルダーに .part がある
        age(&old_dir.join("ggml.dll"));
        put_aged(&old_dir.join("speech.dll.part"), b"half");
        age(&old_dir);
        let snap = snapshot(&old_dir);
        clean(&speech, &cur);
        assert_eq!(snapshot(&old_dir), snap, "旧版のフォルダーに .part がある");
        std::fs::remove_file(old_dir.join("speech.dll.part")).unwrap();
        age(&old_dir); // フォルダー自体の更新時刻も最近でなくす

        // ファイルは古くても、フォルダー自体が最近更新された (ファイルを足して消した直後など)
        put(&old_dir.join("tmp"), b"x");
        std::fs::remove_file(old_dir.join("tmp")).unwrap();
        let snap = snapshot(&old_dir);
        clean(&speech, &cur);
        assert_eq!(snapshot(&old_dir), snap, "旧版のフォルダーが最近更新された");
        age(&old_dir);

        // 旧配置の speech.dll が最近更新された (v2.1.0 が今書いた)。ほかの古い版は消える
        put(&speech.join("speech.dll"), OLD_AGE);
        clean(&speech, &cur);
        assert!(speech.join("speech.dll").exists(), "最近更新された旧配置は残る");
        assert!(!old_dir.exists(), "ほかの古い版は消える");
        std::fs::remove_dir_all(&data).unwrap();
    }

    /// 使用中で消せない (Windows: 削除の共有なしで開いているファイル) ときも続け、消せるものだけ消える。呼び出しは何も返さない
    #[cfg(windows)]
    #[test]
    fn locked_old_file_is_ignored() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let data = temp("inuse");
        let speech = data.join("speech");
        put_keepers(&data);
        put_old(&speech);
        let cur = install_current(&speech);
        let locked = std::fs::OpenOptions::new().read(true).share_mode(1).open(speech.join("runtime-0.19.0/speech.dll")).unwrap();
        clean(&speech, &cur);
        assert!(runtime_verified(&cur, &TEST_DLLS));
        assert_eq!(std::fs::read(speech.join("runtime-0.19.0/speech.dll")).unwrap(), b"abc", "使用中のものは残る (フォルダーも)");
        assert!(!speech.join("runtime-0.19.0/ggml.dll").exists() && !speech.join("speech.dll").exists(), "消せるものは消える");
        assert_eq!(std::fs::read(data.join("voices/ref.wav")).unwrap(), b"RIFF ref voice");
        drop(locked);
        std::fs::remove_dir_all(&data).unwrap();
    }

    /// `speech` 自体・データのフォルダー・さらに上・旧版のフォルダー・旧配置・旧版の中がリンクのとき、リンクも先も触れない
    #[cfg(windows)]
    #[test]
    fn never_follows_links() {
        // speech 自体がジャンクション
        let data = temp("links-speech");
        let real = temp("links-speech-real");
        let real_speech = real.join("speech");
        put_old(&real_speech);
        let cur = install_current(&real_speech);
        std::fs::remove_dir_all(data.join("speech")).unwrap();
        junction(&data.join("speech"), &real_speech);
        let before = snapshot(&real);
        clean(&data.join("speech"), &data.join("speech").join("runtime-0.20.0"));
        assert_eq!(snapshot(&real), before, "speech がジャンクション");
        unlink(&data.join("speech"));
        std::fs::remove_dir_all(&data).unwrap();
        // データのフォルダーがジャンクション (その下の speech は本物のフォルダーに見える)
        let link = std::env::temp_dir().join(format!("vrct-tts-links-data-{}", std::process::id()));
        let _ = std::fs::remove_dir(&link);
        junction(&link, &real);
        clean(&link.join("speech"), &link.join("speech").join("runtime-0.20.0"));
        assert_eq!(snapshot(&real), before, "データのフォルダーがジャンクション");
        unlink(&link);
        assert!(cur.exists());
        std::fs::remove_dir_all(&real).unwrap();

        // データのフォルダーのさらに上がジャンクション (<上のリンク>/<アプリ>/data/speech)。データも speech も本物のフォルダーに見える
        let top = temp("links-top-real");
        std::fs::remove_dir_all(top.join("speech")).unwrap();
        let app_speech = top.join("app").join("data").join("speech");
        std::fs::create_dir_all(&app_speech).unwrap();
        put_old(&app_speech);
        install_current(&app_speech);
        let before = snapshot(&top);
        let toplink = std::env::temp_dir().join(format!("vrct-tts-links-top-{}", std::process::id()));
        let _ = std::fs::remove_dir(&toplink);
        junction(&toplink, &top);
        let via = toplink.join("app").join("data").join("speech");
        clean(&via, &via.join("runtime-0.20.0"));
        assert_eq!(snapshot(&top), before, "さらに上がジャンクション");
        // 同じものを実パスで呼べば消える (上のリンクの確認だけが理由で見送ったこと)
        clean(&app_speech, &app_speech.join("runtime-0.20.0"));
        assert!(!app_speech.join("runtime-0.19.0").exists());
        unlink(&toplink);
        std::fs::remove_dir_all(&top).unwrap();

        // 旧版のフォルダー自体・旧配置の名前がジャンクション / 旧版の中のジャンクション
        let data = temp("links-inner");
        let target = temp("links-inner-target");
        let speech = data.join("speech");
        put(&target.join("keep.txt"), b"keep");
        put(&target.join("speech.dll"), b"keep");
        let cur = install_current(&speech);
        junction(&speech.join("runtime-0.19.0"), &target);
        junction(&speech.join("speech.dll"), &target);
        put_aged(&speech.join("speech.dll.sha256"), ABC_SHA.as_bytes());
        junction(&speech.join("runtime-0.18.0"), &target);
        clean(&speech, &cur);
        assert!(target.join("keep.txt").exists() && target.join("speech.dll").exists(), "リンクの先は残る");
        assert!(speech.join("runtime-0.19.0").join("keep.txt").exists(), "リンクそのものも触れずに残す");
        assert!(speech.join("speech.dll").join("keep.txt").exists());
        assert!(!speech.join("speech.dll.sha256").exists(), "中身が既知のふつうのファイルは消える");
        unlink(&speech.join("runtime-0.19.0"));
        unlink(&speech.join("speech.dll"));
        // 旧版の中のジャンクション (知らないエントリー): 旧版ごと触れない
        std::fs::create_dir_all(speech.join("runtime-0.19.0")).unwrap();
        put_aged(&speech.join("runtime-0.19.0/speech.dll"), OLD_AGE);
        junction(&speech.join("runtime-0.19.0").join("inner"), &target);
        age(&speech.join("runtime-0.19.0"));
        clean(&speech, &cur);
        assert!(speech.join("runtime-0.19.0/speech.dll").exists() && target.join("keep.txt").exists());
        unlink(&speech.join("runtime-0.19.0").join("inner"));
        unlink(&speech.join("runtime-0.18.0"));
        std::fs::remove_dir_all(&data).unwrap();
        std::fs::remove_dir_all(&target).unwrap();
    }

    /// 旧配置は列挙した実際の名前で比べる (大文字小文字違いは別のもの。中身が配布物と同じでも消さない)。
    /// ファイルへのシンボリックリンクは触れない (作るのに権限が要る環境では、その部分だけ飛ばす)
    #[cfg(windows)]
    #[test]
    fn legacy_names_are_exact_and_plain() {
        let data = temp("legacy");
        let speech = data.join("speech");
        let cur = install_current(&speech);
        put_aged(&speech.join("SPEECH.DLL"), OLD_AGE);
        put_aged(&speech.join("Speech.Dll.SHA256"), ABC_SHA.as_bytes());
        let before = snapshot(&data);
        clean(&speech, &cur);
        assert_eq!(snapshot(&data), before, "名前の大文字小文字が違うものは消さない");
        std::fs::remove_dir_all(&data).unwrap();

        let data = temp("legacy-symlink");
        let speech = data.join("speech");
        let cur = install_current(&speech);
        put_aged(&data.join("real.dll"), OLD_AGE);
        if std::os::windows::fs::symlink_file(data.join("real.dll"), speech.join("speech.dll")).is_ok() {
            clean(&speech, &cur);
            assert!(speech.join("speech.dll").symlink_metadata().is_ok(), "ファイルのシンボリックリンクは残る");
            assert_eq!(std::fs::read(data.join("real.dll")).unwrap(), b"abc");
        } else {
            eprintln!("symlink_file needs a privilege here; skipped that part");
        }
        std::fs::remove_dir_all(&data).unwrap();
    }

    /// 公開 ZIP をアプリと同じ経路で指定の検証用ディレクトリに導入する。
    #[test]
    #[ignore]
    fn extracts_dll_from_release_zip() -> anyhow::Result<()> {
        let zip = std::fs::read(std::env::var("VRCT_TTS_SPEECH_ZIP")?)?;
        ensure!(zip.len() as u64 == ZIP.size, "ZIP size mismatch");
        models::verify(&zip, ZIP.sha256)?;
        let dir = PathBuf::from(std::env::var("VRCT_TTS_TEST_RUNTIME_DIR")?);
        println!("Runtime verified before installation: {}", runtime_verified(&dir, RUNTIME_DLLS));
        install_runtime(&zip, &dir, RUNTIME_DLLS)?;
        assert!(runtime_verified(&dir, RUNTIME_DLLS));
        println!("Verified {} runtime DLLs", RUNTIME_DLLS.len());
        Ok(())
    }

    #[test]
    fn qwen_langs_and_speakers() {
        assert_eq!(qwen_lang("English"), Some("en"));
        assert_eq!(qwen_lang("Chinese Simplified"), Some("zh"));
        assert_eq!(qwen_lang("Cantonese"), None);
        assert_eq!(qwen_lang("Thai"), None);
        for (code, spk) in [("en", "ryan"), ("zh", "serena"), ("ko", "sohee"), ("ja", "ono_anna"), ("de", "ryan")] {
            assert_eq!(default_speaker(code), spk);
            assert!(QWEN_SPEAKERS.contains(&spk));
        }
    }

    #[test]
    fn trims_leading_silence_and_normalizes() {
        let rate = 24_000;
        // 0.5 秒の微小ノイズ + 振幅 0.03 の正弦波 1 秒 (RMS ≈ -33dBFS)
        let mut pcm: Vec<f32> = (0..rate / 2).map(|i| if i % 2 == 0 { 1e-5 } else { -1e-5 }).collect();
        pcm.extend((0..rate).map(|i| 0.03 * (i as f32 * 0.1).sin()));
        postprocess(&mut pcm, rate);
        let len = pcm.len() as i64;
        assert!((len - (rate + rate / 20) as i64).abs() <= 2, "50ms 手前から残す: {len}");
        let tail = &pcm[rate as usize / 20..];
        let rms = (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt();
        assert!((rms - 0.1).abs() < 0.01, "rms {rms}");
        // ピークの大きい音はピーク -1dBFS で止める
        let mut loud: Vec<f32> = (0..rate).map(|i| if i == 100 { 1.0 } else { 0.01 }).collect();
        postprocess(&mut loud, rate);
        assert!(loud.iter().all(|x| x.abs() <= 0.892));
        // 無音はそのまま
        let mut silent = vec![0.0f32; 100];
        postprocess(&mut silent, rate);
        assert_eq!(silent.len(), 100);
    }

    #[test]
    fn verifies_with_marker() {
        let dir = std::env::temp_dir().join(format!("vrct-tts-speech-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.gguf");
        std::fs::write(&f, b"abc").unwrap();
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(!verified(&f, 4, sha), "サイズ違い");
        assert!(!verified(&f, 3, &"0".repeat(64)), "SHA-256 違い");
        assert!(!marker(&f).exists());
        assert!(verified(&f, 3, sha));
        assert_eq!(std::fs::read_to_string(marker(&f)).unwrap(), sha);
        assert!(verified(&f, 3, sha), "印で確認");
        assert_eq!(Model::Qwen.file(), "Qwen3-TTS-12Hz-0.6B-CustomVoice-Q8_0.gguf");
        assert!(LICENSES.iter().all(|l| l.url.starts_with("https://") && l.file.is_some() == l.text.is_some()));
        assert!(LICENSES.iter().filter_map(|l| l.text).all(|t| t.starts_with("MIT License")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
