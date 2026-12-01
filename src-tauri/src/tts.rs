//! voicevox_core による合成 (日本語以外は google.rs)。合成専用スレッド1本 (同一モデルは同時合成できない)。
//! 文単位で分割して合成し、1文できるたびに再生へ回して最初の音を早める。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, anyhow, bail};
use serde::Serialize;
use tauri::{AppHandle, Manager};
use voicevox_core::StyleId;
use voicevox_core::blocking::{Onnxruntime, OpenJtalk, Synthesizer, VoiceModelFile};

use crate::audio::Clip;
use crate::error::{Code, coded};
use crate::{AppState, EngineState, Status, lock};

#[derive(Clone, Debug, PartialEq)]
pub enum Speaker {
    Voicevox(u32),
    /// Google の言語コード
    Google(&'static str),
    /// speech.cpp (speech.rs のモデルごとのワーカーで合成し、ここで結果を待つ)
    Speech(crate::speech::SpeechVoice),
}

pub struct Job {
    pub log_id: u64,
    pub text: String,
    pub speaker: Speaker,
    pub speed: f32,
    pub volume: f32,
    pub outputs: Vec<String>,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct VoiceModel {
    pub vvm: String,
    pub installed: bool,
    pub size_bytes: Option<u64>,
    pub characters: Vec<Character>,
}

#[derive(Serialize, Clone)]
pub struct Character {
    pub name: String,
    pub styles: Vec<Style>,
}

#[derive(Serialize, Clone)]
pub struct Style {
    pub id: u32,
    pub name: String,
}

/// 環境変数 `VRCT_TTS_VV_DIR` (開発用)、無ければ <アプリデータ>/voicevox。中身は models.rs の配置。
pub fn vv_dir(app_data: &Path) -> PathBuf {
    std::env::var_os("VRCT_TTS_VV_DIR").map(PathBuf::from).unwrap_or_else(|| app_data.join("voicevox"))
}

pub enum Cmd {
    Synth(Job),
    /// モデルを読み直す (DL 完了後・ロード失敗からの再試行)
    Reload,
    /// 読み方辞書 (AppState.dict) を適用し直す
    ApplyDict,
}

pub fn spawn(app: AppHandle, dir: PathBuf, cmds: Receiver<Cmd>, models: Arc<Mutex<Vec<VoiceModel>>>) {
    let run = move || {
        let st = app.state::<AppState>();
        // ここまで panic が上がってきたら以降の合成は誰もしない: engine を error にして知らせる
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| worker(&st, &dir, cmds, &models))) {
            st.set_engine(EngineState::Error, Some(coded(Code::ThreadStopped, format!("tts thread died: {}", panic_message(&*p))).into()));
        }
    };
    std::thread::Builder::new().name("tts".into()).spawn(run).expect("spawn tts thread");
}

fn worker(st: &AppState, dir: &Path, cmds: Receiver<Cmd>, models: &Mutex<Vec<VoiceModel>>) {
    let init = || {
        if !crate::models::is_installed(dir) {
            lock(models).clear();
            st.set_engine(EngineState::NotInstalled, None);
            return Err(coded(Code::EngineNotReady, "voicevox is not installed").into());
        }
        st.set_engine(EngineState::Loading, None);
        let synth = load(dir).map(|(s, m)| {
            *lock(models) = m;
            apply_dict(st, &s);
            // クレジット表記は TERMS.txt の指定に従う (lib.rs credits)
            *lock(&st.terms) = std::fs::read_to_string(dir.join("models/TERMS.txt")).unwrap_or_default();
            s
        });
        match &synth {
            Ok(_) => st.set_engine(EngineState::Ready, None),
            Err(e) => st.set_engine(EngineState::Error, Some(format!("{e:#}").into())),
        }
        synth
    };
    let mut synth = init();
    for cmd in cmds {
        let job = match cmd {
            Cmd::Synth(job) => job,
            Cmd::Reload => {
                drop(synth); // 古い Synthesizer を先に解放する
                synth = init();
                continue;
            }
            Cmd::ApplyDict => {
                if let Ok(s) = &synth {
                    apply_dict(st, s);
                }
                continue;
            }
        };
        if job.cancel.load(Ordering::Relaxed) {
            continue;
        }
        // Google はエンジン (VOICEVOX) が無くても読める
        let r = catch_unwind(AssertUnwindSafe(|| run_job(st, synth.as_ref(), &job)))
            .unwrap_or_else(|p| Err(anyhow!("panic: {}", panic_message(&*p))));
        if let Err(e) = r {
            // 途中の文で失敗したら、もう再生キューに入った前の文も止める
            job.cancel.store(true, Ordering::Relaxed);
            st.set_status(job.log_id, Status::Error, Some(e.into()));
        }
    }
}

/// 単語は保存時に検証済み。ここで失敗しても合成は辞書なしで続ける
fn apply_dict(st: &AppState, synth: &Synthesizer<OpenJtalk>) {
    let r = crate::dict::user_dict(&lock(&st.dict)).and_then(|d| Ok(synth.text_analyzer().use_user_dict(&d)?));
    if let Err(e) = r {
        eprintln!("user dict: {e:#}");
    }
}

fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default()
}

fn load(dir: &Path) -> anyhow::Result<(Synthesizer<OpenJtalk>, Vec<VoiceModel>)> {
    let ort = Onnxruntime::load_once().filename(crate::models::ort_dll(dir)).perform().context("onnxruntime load")?;
    let dict = crate::models::dict_dir(dir);
    let dict = dict.to_str().context("dict path is not UTF-8")?;
    let ojt = OpenJtalk::new(dict).context("open_jtalk dict")?;
    let synth = Synthesizer::builder(ort).text_analyzer(ojt).build()?;
    let vvm_dir = crate::models::vvm_dir(dir);
    let mut paths: Vec<_> = std::fs::read_dir(&vvm_dir)
        .context("models/vvms")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "vvm"))
        .collect();
    paths.sort();
    if paths.is_empty() {
        bail!("no .vvm in {}", vvm_dir.display());
    }
    let mut models = Vec::new();
    for p in paths {
        let model = VoiceModelFile::open(&p).with_context(|| format!("open {}", p.display()))?;
        synth.load_voice_model(&model).perform().with_context(|| format!("load {}", p.display()))?;
        let characters = model
            .metas()
            .iter()
            .map(|c| Character {
                name: c.name.clone(),
                styles: c
                    .styles
                    .iter()
                    // StreamingTalk は Talk を包含する (0.17 の VVM はこちら)
                    .filter(|s| matches!(s.r#type, voicevox_core::StyleType::Talk | voicevox_core::StyleType::StreamingTalk))
                    .map(|s| Style { id: s.id.0, name: s.name.clone() })
                    .collect(),
            })
            .collect();
        models.push(VoiceModel {
            vvm: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            installed: true,
            size_bytes: std::fs::metadata(&p).ok().map(|m| m.len()),
            characters,
        });
    }
    Ok((synth, models))
}

fn run_job(st: &AppState, synth: Result<&Synthesizer<OpenJtalk>, &anyhow::Error>, job: &Job) -> anyhow::Result<()> {
    let speed = typed_floats::PositiveFinite::<f32>::new(job.speed.clamp(0.5, 2.0)).map_err(|_| anyhow!("bad speed"))?;
    // Irodori は ~100 文字を超える文で崩れるので Google と同じく読点・空白で切る
    let sentences = match job.speaker {
        Speaker::Voicevox(_) => split_sentences(&job.text),
        Speaker::Google(_) | Speaker::Speech(_) => crate::google::chunks(&job.text),
    };
    // 空なら既定デバイス
    let outputs = if job.outputs.is_empty() { vec![String::new()] } else { job.outputs.clone() };
    st.set_status(job.log_id, Status::Synthesizing, None);
    for (i, s) in sentences.iter().enumerate() {
        if job.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let (rate, pcm) = match &job.speaker {
            Speaker::Voicevox(id) => {
                let synth = synth.map_err(|e| coded(Code::EngineNotReady, format!("engine not ready: {e:#}")))?;
                let mut query = synth.create_audio_query(s, StyleId(*id))?;
                query.speed_scale = speed;
                decode_wav(&synth.synthesis(&query, StyleId(*id)).perform()?)?
            }
            // ponytail: Google は速さ (speed) を反映しない (translate_tts は通常/低速の2択のみ)
            Speaker::Google(lang) => crate::google::fetch(s, lang)?,
            // ponytail: 合成中は tts スレッドも待つ (ready のモデルにしか回さないので1文の合成時間だけ。上限 speech::SYNTH_TIMEOUT)
            Speaker::Speech(v) => match st.speech.synth(v, s, job.speed, job.log_id, &job.cancel)? {
                Some(r) => r,
                None => return Ok(()), // skip / stop_all で取り消された
            },
        };
        let pcm = Arc::new(pcm);
        for (k, dev) in outputs.iter().enumerate() {
            let clip = Clip {
                log_id: job.log_id,
                pcm: pcm.clone(),
                rate,
                volume: job.volume,
                first: i == 0,
                last: i == sentences.len() - 1,
                report: k == 0,
                cancel: job.cancel.clone(),
            };
            match st.players.play(dev, clip) {
                Err(e) if k == 0 => return Err(e),
                Err(e) => eprintln!("monitor output {dev}: {e:#}"),
                Ok(()) => {}
            }
        }
    }
    if sentences.is_empty() {
        st.set_status(job.log_id, Status::Done, None);
    }
    Ok(())
}

/// VOICEVOX の WAV (PCM16 mono, ヘッダ 44 byte 固定) を (rate, f32 samples) にする。
fn decode_wav(wav: &[u8]) -> anyhow::Result<(u32, Vec<f32>)> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[36..40] != b"data" {
        bail!("unexpected wav header");
    }
    let ch = u16::from_le_bytes([wav[22], wav[23]]);
    let bits = u16::from_le_bytes([wav[34], wav[35]]);
    if ch != 1 || bits != 16 {
        bail!("expected mono 16bit, got {ch}ch {bits}bit");
    }
    let rate = u32::from_le_bytes(wav[24..28].try_into()?);
    let samples = wav[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / 32768.0).collect();
    Ok((rate, samples))
}

/// 。！？!? と改行で区切る。"." は直後が空白/末尾のときだけ (3.14 を割らない)。
/// 連続する終端記号 ("！？") は前の文に含め、読む文字の無い断片 ("…") は捨てる。
pub fn split_sentences(text: &str) -> Vec<String> {
    let is_term = |c: char| matches!(c, '。' | '！' | '？' | '!' | '?');
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let end = match c {
            '\n' | '\r' => true,
            '.' => {
                cur.push(c);
                chars.peek().is_none_or(|n| n.is_whitespace())
            }
            c if is_term(c) => {
                cur.push(c);
                while let Some(&n) = chars.peek().filter(|&&n| is_term(n)) {
                    cur.push(n);
                    chars.next();
                }
                true
            }
            c => {
                cur.push(c);
                false
            }
        };
        if end {
            out.push(std::mem::take(&mut cur));
        }
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| s.chars().any(char::is_alphanumeric)).collect()
}

#[cfg(test)]
mod tests {
    use super::split_sentences;

    #[test]
    fn splits_sentences() {
        assert_eq!(
            split_sentences("こんにちは。元気？本当！？\nはい 3.14 です. Ok!…"),
            vec!["こんにちは。", "元気？", "本当！？", "はい 3.14 です.", "Ok!"]
        );
        assert!(split_sentences("  。。\n").is_empty());
    }
}
