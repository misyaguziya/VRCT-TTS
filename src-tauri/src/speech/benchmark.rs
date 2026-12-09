use super::*;

const TEXTS: [&str; 6] = [
    "こんにちは。",
    "少し待ってください。",
    "また明日会いましょう。",
    "駅に着いたら改札の前で少し待っていてください。",
    "今日は天気が良いので、川沿いの道を歩いて図書館まで行きます。",
    "次の電車が来るまで時間があるので、先に明日の集合場所を確認しましょう。",
];

/// 実行方法は docs/speech-runtime.md。1プロセス1モデル、入力は一時フォルダの配布物。
#[test]
#[ignore]
fn benchmark_japanese_synthesis() -> anyhow::Result<()> {
    let dll = PathBuf::from(std::env::var("VRCT_TTS_BENCH_DLL")?);
    let dir = PathBuf::from(std::env::var("VRCT_TTS_BENCH_DIR")?);
    let model = match std::env::var("VRCT_TTS_BENCH_MODEL")?.as_str() {
        "qwen" => Model::Qwen,
        "irodori" => Model::Irodori,
        _ => bail!("set VRCT_TTS_BENCH_MODEL to qwen or irodori"),
    };
    // 比較元の DLL を指定するときも、その版の公開 zip から確認した SHA-256 が必要。
    let expected = std::env::var("VRCT_TTS_BENCH_SHA256").unwrap_or_else(|_| DLL_SHA256.to_owned());
    ensure!(sha256_file(&dll)?.eq_ignore_ascii_case(&expected), "DLL checksum mismatch");
    let output = std::env::var_os("VRCT_TTS_BENCH_OUTPUT").map(PathBuf::from);
    if let Some(path) = &output {
        std::fs::create_dir_all(path)?;
    }

    let start = Instant::now();
    let (api, gpu) = open_lib(&dll).map_err(|e| anyhow!(e.message))?;
    let loaded = load_model(&api, &dir.join(model.file())).map_err(|(_, e)| e)?;
    let load_s = start.elapsed().as_secs_f64();
    warm_up(&loaded, model)?;
    println!("BENCH model={model:?} gpu={gpu} load_s={load_s:.3} ready_s={:.3}", start.elapsed().as_secs_f64());

    let voice = if model == Model::Qwen { default_speaker("ja") } else { "none" };
    let voice = SpeechVoice { model, voice: voice.into(), lang: "ja", instructions: String::new() };
    let mut times = Vec::new();
    let mut total_audio = 0.0;
    for (i, text) in TEXTS.iter().enumerate() {
        let (reply, _rx) = channel();
        let job = Job { text: text.to_string(), voice: voice.clone(), speed: 1.0, log_id: 0, cancel: Arc::default(), reply };
        let start = Instant::now();
        let mut pcm = synth(&loaded, &job, &Mutex::default())?.context("synthesis cancelled")?;
        ensure!(loaded.rate > 0 && pcm.iter().all(|s| s.is_finite()), "invalid PCM for {text}");
        postprocess(&mut pcm, loaded.rate);
        let elapsed = start.elapsed().as_secs_f64();
        let audio = pcm.len() as f64 / f64::from(loaded.rate);
        let rms = (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt();
        ensure!(audio > 0.0 && rms > 0.001, "silent output for {text}");
        println!("BENCH sentence={} synth_s={elapsed:.3} audio_s={audio:.3} rms={rms:.4} {text}", i + 1);
        if let Some(path) = &output {
            let bytes: Vec<_> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
            std::fs::write(path.join(format!("{}-{}Hz.f32le", i + 1, loaded.rate)), bytes)?;
        }
        times.push(elapsed);
        total_audio += audio;
    }
    times.sort_by(f64::total_cmp);
    let mid = times.len() / 2;
    let p50 = (times[(times.len() - 1) / 2] + times[mid]) / 2.0;
    println!("BENCH p50_s={p50:.3} rtf={:.3}", times.iter().sum::<f64>() / total_audio);
    Ok(())
}
