//! P0 リスク検証スパイク: voicevox_core (git 依存) / cpal 2 デバイス同時再生 / 合成レイテンシ。
//! 使い捨て。Tauri 本実装へはコードではなく計測値と知見だけを持ち込む。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _};
use audioadapter_buffers::direct::InterleavedSlice;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rubato::{Fft, FixedSync, Resampler};
use voicevox_core::blocking::{Onnxruntime, OpenJtalk, Synthesizer, VoiceModelFile};

const OUT_DIR: &str = r"D:\claudeTemp\fee7bda88535a185\f65d35f6-5c6a-4811-98b6-ad2a3951af09\scratchpad";
const VOLUME: f32 = 0.3;

// Tauri の State に入れられるか (Send + Sync) をコンパイル時に確認する。
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Synthesizer<OpenJtalk>>();
    assert_send_sync::<VoiceModelFile>();
    assert_send_sync::<cpal::Device>();
};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["devices"] => devices(),
        ["tts", dir, text] => {
            let synth = load(dir)?;
            for (i, t) in [*text, *text].iter().enumerate() {
                let (wav, ms) = synth_wav(&synth, t)?;
                let path = format!(r"{OUT_DIR}\tts_{i}.wav");
                std::fs::write(&path, &wav)?;
                println!("tts#{} {ms:.0} ms, audio {:.2} s, {} chars -> {path}", i + 1, audio_secs(&wav)?, t.chars().count());
            }
            Ok(())
        }
        ["play", dir, text, devs @ ..] if (1..=2).contains(&devs.len()) => {
            let synth = load(dir)?;
            let (wav, ms) = synth_wav(&synth, text)?;
            println!("tts {ms:.0} ms");
            play(&wav, devs)
        }
        _ => bail!("usage: devices | tts <vv_dir> <text> | play <vv_dir> <text> <dev1> [<dev2>]"),
    }
}

fn devices() -> anyhow::Result<()> {
    let host = cpal::default_host();
    let def = host.default_output_device().map(|d| d.id().map(|i| i.to_string()).unwrap_or_default());
    println!("host: {:?}", host.id());
    for d in host.output_devices()? {
        let id = d.id().map(|i| i.to_string()).unwrap_or_else(|e| format!("<{e}>"));
        let cfg = d.default_output_config().map(|c| format!("{} Hz {}ch {:?}", c.sample_rate(), c.channels(), c.sample_format()));
        let mark = if Some(&id) == def.as_ref() { "*" } else { " " };
        println!("{mark} {} | {id} | {}", d.description().map(|x| x.name().to_owned()).unwrap_or_default(), cfg.unwrap_or_else(|e| format!("<{e}>")));
    }
    Ok(())
}

fn load(dir: &str) -> anyhow::Result<Synthesizer<OpenJtalk>> {
    let t = Instant::now();
    let ort = Onnxruntime::load_once()
        .filename(format!(r"{dir}\onnxruntime\lib\{}", Onnxruntime::LIB_RECOMMENDED_VERSIONED_FILENAME))
        .perform()
        .context("onnxruntime load")?;
    let t_ort = t.elapsed();
    let ojt = OpenJtalk::new(format!(r"{dir}\dict\open_jtalk_dic_utf_8-1.11")).context("open_jtalk dict")?;
    let t_dict = t.elapsed();
    let synth = Synthesizer::builder(ort).text_analyzer(ojt).build()?;
    let model = VoiceModelFile::open(format!(r"{dir}\models\vvms\0.vvm")).context("open vvm")?;
    synth.load_voice_model(&model).perform().context("load vvm")?;
    println!(
        "load: onnxruntime {:.0} ms, dict {:.0} ms, total(+synth+vvm) {:.0} ms",
        ms(t_ort),
        ms(t_dict - t_ort),
        ms(t.elapsed())
    );
    Ok(synth)
}

fn synth_wav(synth: &Synthesizer<OpenJtalk>, text: &str) -> anyhow::Result<(Vec<u8>, f64)> {
    // 0.vvm の style 3 = ずんだもん ノーマル
    let t = Instant::now();
    let wav = synth.tts(text, voicevox_core::StyleId(3)).perform()?;
    Ok((wav, ms(t.elapsed())))
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// VOICEVOX の WAV (PCM16 mono, 既定 24kHz) を (rate, f32 samples) にする。ヘッダは 44 byte 固定前提。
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
    let samples = wav[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
    Ok((rate, samples))
}

fn audio_secs(wav: &[u8]) -> anyhow::Result<f64> {
    let (rate, s) = decode_wav(wav)?;
    Ok(s.len() as f64 / rate as f64)
}

fn resample(src: &[f32], from: u32, to: u32) -> anyhow::Result<Vec<f32>> {
    if from == to {
        return Ok(src.to_vec());
    }
    let mut r = Fft::<f32>::new(from as usize, to as usize, 1024, 1, FixedSync::Input)?;
    let input = InterleavedSlice::new(src, 1, src.len())?;
    Ok(r.process_all(&input, src.len(), None)?.take_data())
}

fn play(wav: &[u8], patterns: &[&str]) -> anyhow::Result<()> {
    let t_ready = Instant::now();
    let (rate, mono) = decode_wav(wav)?;
    let host = cpal::default_host();
    let all: Vec<_> = host.output_devices()?.collect();
    let done = Arc::new(AtomicUsize::new(0));
    let mut streams = Vec::new();
    let mut started: Vec<(String, Arc<std::sync::OnceLock<Duration>>)> = Vec::new();

    for pat in patterns {
        let dev = all
            .iter()
            .find(|d| d.description().is_ok_and(|x| x.name().to_lowercase().contains(&pat.to_lowercase())))
            .with_context(|| format!("device not found: {pat}"))?;
        let name = dev.description()?.name().to_owned();
        let sup = dev.default_output_config()?;
        let (out_rate, chans) = (sup.sample_rate(), sup.channels() as usize);
        let t = Instant::now();
        let pcm = resample(&mono, rate, out_rate)?;
        println!("[{name}] {} Hz {chans}ch {:?}, resample {rate}->{out_rate} {:.1} ms", out_rate, sup.sample_format(), ms(t.elapsed()));

        // f32 固定で開く。既定 format が f32 でないデバイスはここで失敗する (それ自体が検証結果)。
        let config: cpal::StreamConfig = sup.into();
        let first = Arc::new(std::sync::OnceLock::new());
        let (first_cb, done_cb) = (first.clone(), done.clone());
        let (mut pos, mut finished) = (0usize, false);
        let stream = dev.build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                let _ = first_cb.set(t_ready.elapsed());
                for frame in data.chunks_mut(chans) {
                    let v = pcm.get(pos).map_or(0.0, |s| s * VOLUME);
                    frame.fill(v);
                    pos += 1;
                }
                if pos >= pcm.len() && !finished {
                    finished = true;
                    done_cb.fetch_add(1, Ordering::SeqCst);
                }
            },
            |e| eprintln!("stream error: {e}"),
            None,
        )?;
        streams.push(stream);
        started.push((name, first));
    }
    for s in &streams {
        s.play()?;
    }
    let wait = Instant::now();
    while done.load(Ordering::SeqCst) < streams.len() && wait.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(200));
    for (name, first) in started {
        match first.get() {
            Some(d) => println!("[{name}] first callback {:.1} ms after synth done", ms(*d)),
            None => println!("[{name}] callback never called"),
        }
    }
    println!("finished {}/{} streams", done.load(Ordering::SeqCst), streams.len());
    Ok(())
}
