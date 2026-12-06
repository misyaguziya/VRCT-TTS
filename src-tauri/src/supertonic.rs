//! Supertonic 3 (31 言語・CPU) による日本語以外の標準の読み上げ。公式 Rust 実装 (supertonic/rust/src/helper.rs) の移植。
//! ONNX Runtime は VOICEVOX のもの (voicevox_onnxruntime 1.17.3) を共有する: voicevox_core と同じ git の ort を使い、
//! `Onnxruntime::load_once` が ort に API を設定したあとに Session を作る (モデルは IR 9 / opset 19 で 1.17 で読める)。
//! 合成は speech.rs のモデルごとのワーカースレッドで行う (Tts は Send だが同時に1文だけ)。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, anyhow, bail};
use ort::session::Session;
use ort::value::Tensor;
use serde::Deserialize;
use tauri::AppHandle;
use unicode_normalization::UnicodeNormalization as _;

use crate::models::{self, Asset};

/// HF の archive repo をコミットに固定。BigScience OpenRAIL-M (用途制限つき)
const BASE: &str = "https://huggingface.co/supertone-oss-archive/supertonic-3/resolve/aafc6e32416a594460b32413efc49d7fe4ce6d46/";

/// (repo 内のパス, バイト数, SHA-256)。保存先は `<dir>/<パス>`
const FILES: &[(&str, u64, &str)] = &[
    ("LICENSE", 15_007, "0d944a9110fed9a9602d60e0423a272903e7bd21ab060490774efc77c2275e9f"),
    ("onnx/tts.json", 8_253, "42078d3aef1cd43ab43021f3c54f47d2d75ceb4e75f627f118890128b06a0d09"),
    ("onnx/unicode_indexer.json", 277_676, "9bf7346e43883a81f8645c81224f786d43c5b57f3641f6e7671a7d6c493cb24f"),
    ("onnx/duration_predictor.onnx", 3_700_147, "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db"),
    ("onnx/text_encoder.onnx", 36_416_150, "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff"),
    ("onnx/vector_estimator.onnx", 256_534_781, "883ac868ea0275ef0e991524dc64f16b3c0376efd7c320af6b53f5b780d7c61c"),
    ("onnx/vocoder.onnx", 101_424_195, "085de76dd8e8d5836d6ca66826601f615939218f90e519f70ee8a36ed2a4c4ba"),
    ("voice_styles/F1.json", 292_046, "bbdec6ee00231c2c742ad05483df5334cab3b52fda3ba38e6a07059c4563dbc2"),
    ("voice_styles/F2.json", 292_423, "7c722c6a72707b1a77f035d67f0d1351ba187738e06f7683e8c72b1df3477fc6"),
    ("voice_styles/F3.json", 290_794, "12f6ef2573baa2defa1128069cb59f203e3ab67c92af77b42df8a0e3a2f7c6ab"),
    ("voice_styles/F4.json", 291_808, "c2fa764c1225a76dfc3e2c73e8aa4f70d9ee48793860eb34c295fff01c2e032b"),
    ("voice_styles/F5.json", 291_479, "45966e73316415626cf41a7d1c6f3b4c70dbc1ba2bee5c1978ef0ce33244fc8d"),
    ("voice_styles/M1.json", 291_748, "e35604687f5d23694b8e91593a93eec0e4eca6c0b02bb8ed69139ab2ea6b0a5b"),
    ("voice_styles/M2.json", 292_055, "b76cbf62bac707c710cf0ae5aba5e31eea1a6339a9734bfae33ab98499534a50"),
    ("voice_styles/M3.json", 290_198, "ea1ac35ccb91b0d7ecad533a2fbd0eec10c91513d8951e3b25fbba99954e159b"),
    ("voice_styles/M4.json", 291_522, "ca8eefad4fcd989c9379032ff3e50738adc547eeb5e221b82593a6d7b3bac303"),
    ("voice_styles/M5.json", 291_469, "dd22b92740314321f8ae11c5e87f8dd60d060f15dd3a632b5adf77f471f77af2"),
];

/// プリセットの声 (voice_styles/<名前>.json)
pub const VOICES: [&str; 10] = ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"];
/// ルートで Supertonic の声を選んでいないときの声
pub const DEFAULT_VOICE: &str = "F1";

/// 対応言語 (Google の言語コードと同じ表記)。中国語・タイ語などは無い
const LANGS: [&str; 31] = [
    "en", "ko", "ja", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hi", "hr", "hu", "id", "it", "lt", "lv", "nl", "pl", "pt",
    "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi",
];

/// VRCT の言語名 → Supertonic の言語コード。None = 非対応
pub fn lang(vrct_name: &str) -> Option<&'static str> {
    crate::google::lang_code(vrct_name).filter(|c| LANGS.contains(c))
}

/// 1スレッドより 2 で 1.5〜1.9 倍速く、4 にしてもほぼ変わらない (i7-9700K・VRChat 起動中の実測)。VRChat の CPU を空けるため 2
const THREADS: usize = 2;
/// 拡散のステップ数 (公式の既定)。ponytail: 4〜5 に下げるとさらに速いが音質は未確認
const STEPS: usize = 8;

fn path(dir: &Path, file: &str) -> PathBuf {
    dir.join(file)
}

/// 全ファイルのサイズと SHA-256 (印) が合っているか
pub fn installed(dir: &Path) -> bool {
    FILES.iter().all(|(f, size, sha)| crate::speech::verified(&path(dir, f), *size, sha))
}

/// 足りないファイルだけ DL する。VOICEVOX の onnxruntime が無ければそれも
pub async fn download(app: &AppHandle, dir: &Path, vv_dir: &Path, cancel: &AtomicBool) -> anyhow::Result<()> {
    let client = models::client()?;
    models::ensure_ort(app, &client, vv_dir, cancel).await.context("onnxruntime")?;
    for (f, size, sha256) in FILES {
        let dest = path(dir, f);
        if crate::speech::verified(&dest, *size, sha256) {
            continue;
        }
        std::fs::create_dir_all(dest.parent().expect("FILES have a parent dir"))?;
        let url = format!("{BASE}{f}");
        models::fetch(app, &client, &Asset { url: &url, size: *size, sha256 }, &dest, cancel).await?;
        std::fs::write(crate::speech::marker(&dest), sha256)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Cfg {
    ae: AeCfg,
    ttl: TtlCfg,
}

#[derive(Deserialize)]
struct AeCfg {
    sample_rate: u32,
    base_chunk_size: usize,
}

#[derive(Deserialize)]
struct TtlCfg {
    chunk_compress_factor: usize,
    latent_dim: usize,
}

#[derive(Deserialize)]
struct StyleJson {
    style_ttl: StyleComponent,
    style_dp: StyleComponent,
}

#[derive(Deserialize)]
struct StyleComponent {
    data: Vec<Vec<Vec<f32>>>,
    dims: Vec<usize>,
}

impl StyleComponent {
    fn tensor(&self) -> anyhow::Result<Tensor<f32>> {
        let flat: Vec<f32> = self.data.iter().flatten().flatten().copied().collect();
        Ok(Tensor::from_array((self.dims.clone(), flat))?)
    }
}

struct Style {
    ttl: Tensor<f32>,
    dp: Tensor<f32>,
}

pub struct Tts {
    cfg: Cfg,
    /// Unicode のコードポイント → 文字 id (範囲外は -1)
    indexer: Vec<i64>,
    dp: Session,
    text_enc: Session,
    vector_est: Session,
    vocoder: Session,
    styles: HashMap<String, Style>,
    rng: u64,
}

impl Tts {
    pub fn sample_rate(&self) -> u32 {
        self.cfg.ae.sample_rate
    }

    /// `ort_dll` は VOICEVOX の onnxruntime (VOICEVOX が先に読んでいればそれを共有する)
    pub fn load(dir: &Path, ort_dll: &Path) -> anyhow::Result<Self> {
        voicevox_core::blocking::Onnxruntime::load_once().filename(ort_dll).perform().context("onnxruntime load")?;
        let read = |f: &str| std::fs::read(path(dir, f)).with_context(|| f.to_owned());
        let cfg: Cfg = serde_json::from_slice(&read("onnx/tts.json")?)?;
        let indexer: Vec<i64> = serde_json::from_slice(&read("onnx/unicode_indexer.json")?)?;
        let session = |f: &str| -> anyhow::Result<Session> {
            let e = |e: &dyn std::fmt::Display| anyhow!("{f}: {e}");
            let b = Session::builder().map_err(|x| e(&x))?;
            let b = b.with_intra_threads(THREADS).map_err(|x| e(&x))?;
            let mut b = b.with_inter_threads(1).map_err(|x| e(&x))?;
            b.commit_from_file(path(dir, f)).map_err(|x| e(&x))
        };
        let mut styles = HashMap::new();
        for v in VOICES {
            let s: StyleJson = serde_json::from_slice(&read(&format!("voice_styles/{v}.json"))?)?;
            styles.insert(v.to_owned(), Style { ttl: s.style_ttl.tensor()?, dp: s.style_dp.tensor()? });
        }
        Ok(Tts {
            cfg,
            indexer,
            dp: session("onnx/duration_predictor.onnx")?,
            text_enc: session("onnx/text_encoder.onnx")?,
            vector_est: session("onnx/vector_estimator.onnx")?,
            vocoder: session("onnx/vocoder.onnx")?,
            styles,
            rng: 0x5EED,
        })
    }

    /// 1文を合成して mono の f32 を返す。`lang` は LANGS のコード。Ok(None) = 取り消された (拡散の1ステップごとに見る)
    pub fn synth(&mut self, text: &str, lang: &str, voice: &str, speed: f32, cancel: &AtomicBool) -> anyhow::Result<Option<Vec<f32>>> {
        if !LANGS.contains(&lang) {
            bail!("Supertonic 3 does not support language {lang}");
        }
        let style = self.styles.get(voice).with_context(|| format!("unknown Supertonic voice {voice}"))?;
        let ids: Vec<i64> = preprocess(text, lang)
            .chars()
            .map(|c| self.indexer.get(c as usize).copied().unwrap_or(-1))
            .collect();
        let n = ids.len();
        let text_ids = Tensor::from_array(([1, n], ids))?;
        let text_mask = Tensor::from_array(([1, 1, n], vec![1f32; n]))?;

        let out = self.dp.run(ort::inputs! {
            "text_ids" => &text_ids, "style_dp" => &style.dp, "text_mask" => &text_mask
        })?;
        let duration = out["duration"].try_extract_tensor::<f32>()?.1[0] / speed.clamp(0.5, 2.0);
        drop(out);

        let out = self.text_enc.run(ort::inputs! {
            "text_ids" => &text_ids, "style_ttl" => &style.ttl, "text_mask" => &text_mask
        })?;
        let (shape, data) = out["text_emb"].try_extract_tensor::<f32>()?;
        let text_emb = Tensor::from_array((shape.to_vec(), data.to_vec()))?;
        drop(out);

        let sr = self.cfg.ae.sample_rate as usize;
        let wav_len = (duration.max(0.0) * sr as f32) as usize;
        let chunk = self.cfg.ae.base_chunk_size * self.cfg.ttl.chunk_compress_factor;
        let (dim, len) = (self.cfg.ttl.latent_dim * self.cfg.ttl.chunk_compress_factor, wav_len.div_ceil(chunk).max(1));
        // バッチ 1 なのでマスクは全部 1
        let latent_mask = Tensor::from_array(([1, 1, len], vec![1f32; len]))?;
        let mut xt: Vec<f32> = (0..dim * len).map(|_| normal(&mut self.rng)).collect();
        let total = Tensor::from_array(([1], vec![STEPS as f32]))?;
        for step in 0..STEPS {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let x = Tensor::from_array(([1, dim, len], xt))?;
            let cur = Tensor::from_array(([1], vec![step as f32]))?;
            let out = self.vector_est.run(ort::inputs! {
                "noisy_latent" => &x, "text_emb" => &text_emb, "style_ttl" => &style.ttl, "latent_mask" => &latent_mask,
                "text_mask" => &text_mask, "current_step" => &cur, "total_step" => &total
            })?;
            xt = out["denoised_latent"].try_extract_tensor::<f32>()?.1.to_vec();
        }
        let x = Tensor::from_array(([1, dim, len], xt))?;
        let out = self.vocoder.run(ort::inputs! { "latent" => &x })?;
        let wav = out["wav_tts"].try_extract_tensor::<f32>()?.1;
        Ok(Some(wav[..wav_len.min(wav.len())].to_vec()))
    }

}

/// 標準正規分布 (splitmix64 + Box-Muller)。乱数の質は拡散の初期ノイズに足りれば良い
fn normal(state: &mut u64) -> f32 {
    let mut next = || {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    };
    let (u1, u2) = (next().max(f64::MIN_POSITIVE), next());
    ((-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()) as f32
}

/// 公式の preprocess_text と同じ正規化 (NFKD・記号の置き換え・末尾の句点) をして `<lang>…</lang>` で包む
fn preprocess(text: &str, lang: &str) -> String {
    let is_emoji = |c: char| {
        matches!(c as u32, 0x1F600..=0x1F64F | 0x1F300..=0x1F5FF | 0x1F680..=0x1F6FF | 0x1F700..=0x1F77F | 0x1F780..=0x1F7FF
            | 0x1F800..=0x1F8FF | 0x1F900..=0x1F9FF | 0x1FA00..=0x1FA6F | 0x1FA70..=0x1FAFF | 0x2600..=0x26FF | 0x2700..=0x27BF
            | 0x1F1E6..=0x1F1FF)
    };
    let mut t: String = text.nfkd().filter(|&c| !is_emoji(c)).collect();
    let replacements = [
        ("–", "-"), ("‑", "-"), ("—", "-"), ("_", " "), ("\u{201C}", "\""), ("\u{201D}", "\""), ("\u{2018}", "'"), ("\u{2019}", "'"),
        ("´", "'"), ("`", "'"), ("[", " "), ("]", " "), ("|", " "), ("/", " "), ("#", " "), ("→", " "), ("←", " "),
        ("♥", ""), ("☆", ""), ("♡", ""), ("©", ""), ("\\", ""),
        ("@", " at "), ("e.g.,", "for example, "), ("i.e.,", "that is, "),
        (" ,", ","), (" .", "."), (" !", "!"), (" ?", "?"), (" ;", ";"), (" :", ":"), (" '", "'"),
    ];
    for (from, to) in replacements {
        t = t.replace(from, to);
    }
    for q in ["\"\"", "''"] {
        while t.contains(q) {
            t = t.replace(q, &q[..1]);
        }
    }
    let mut t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().last().is_some_and(|c| !".!?;:,'\"\u{201C}\u{201D}\u{2018}\u{2019})]}…。」』】〉》›»".contains(c)) {
        t.push('.');
    }
    format!("<{lang}>{t}</{lang}>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preprocesses_like_official() {
        assert_eq!(preprocess("Hello  “world” , see you😀", "en"), "<en>Hello \"world\", see you.</en>");
        assert_eq!(preprocess("a/b e.g., c!", "en"), "<en>a b for example, c!</en>");
        // NFKD: ハングルは字母に、濁点は分かれる (indexer はこの形を前提にしている)
        assert_eq!(preprocess("가", "ko"), "<ko>\u{1100}\u{1161}.</ko>");
        assert_eq!(preprocess("が。", "ja"), "<ja>\u{304B}\u{3099}。</ja>");
    }

    #[test]
    fn langs_and_files() {
        assert_eq!(lang("English"), Some("en"));
        assert_eq!(lang("Vietnamese"), Some("vi"));
        assert_eq!(lang("Chinese Simplified"), None);
        assert_eq!(lang("Thai"), None);
        assert!(LANGS.iter().all(|c| crate::google::LANGS.iter().any(|(_, g)| g == c)), "全部 VRCT の言語名から引ける");
        assert!(VOICES.iter().all(|v| FILES.iter().any(|(f, ..)| *f == format!("voice_styles/{v}.json"))));
        // LocalTts.jsx の SUPERTONIC_BYTES と同じ値
        assert_eq!(FILES.iter().map(|f| f.1).sum::<u64>(), 401_291_751);
    }

    #[test]
    fn normal_noise() {
        let mut rng = 1;
        let xs: Vec<f32> = (0..20_000).map(|_| normal(&mut rng)).collect();
        let mean = xs.iter().sum::<f32>() / xs.len() as f32;
        let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / xs.len() as f32;
        assert!(mean.abs() < 0.03 && (var - 1.0).abs() < 0.05, "mean {mean} var {var}");
    }

    /// 実物のモデルで合成する。`VRCT_TTS_SUPERTONIC_DIR` (FILES の配置) と `VRCT_TTS_ORT_DLL` を渡す
    #[test]
    #[ignore]
    fn synthesizes_with_real_model() {
        let dir = PathBuf::from(std::env::var("VRCT_TTS_SUPERTONIC_DIR").expect("set VRCT_TTS_SUPERTONIC_DIR"));
        let dll = PathBuf::from(std::env::var("VRCT_TTS_ORT_DLL").expect("set VRCT_TTS_ORT_DLL"));
        let mut tts = Tts::load(&dir, &dll).unwrap();
        let never = AtomicBool::new(false);
        for (text, lang) in [
            ("Hello! Nice to meet you. Where are you from?", "en"),
            ("안녕하세요! 만나서 반가워요. 어디에서 오셨어요?", "ko"),
            ("¡Hola! Encantado de conocerte. ¿De dónde eres?", "es"),
        ] {
            let t = std::time::Instant::now();
            let wav = tts.synth(text, lang, "M1", 1.0, &never).unwrap().unwrap();
            let secs = wav.len() as f32 / tts.sample_rate() as f32;
            let took = t.elapsed().as_secs_f32();
            eprintln!("{lang}: {secs:.2}s audio in {took:.2}s (RTF {:.2})", took / secs);
            assert!(secs > 1.0 && secs < 15.0, "{lang}: {secs}s");
            assert!(wav.iter().any(|x| x.abs() > 0.05), "{lang}: silent");
        }
        assert!(tts.synth("Hi.", "en", "F1", 1.0, &AtomicBool::new(true)).unwrap().is_none(), "取り消し");
    }
}
