use super::*;

/// HTTP の /v1/models は使わない。UI の保存用 ID を Model に復元し、アプリと同じ GGUF パスを
/// speech_model_load に渡す。v0.16.0 の tools/server/server.cpp も /v1/models の id に
/// speech_model_info_name を使う。
/// 別の GGUF でもロード自体は成功するので、ロード後の C API で general.name (同じ ID)、
/// general.architecture、レイアウトを照合する (include/speech.h)。
#[test]
#[ignore = "requires verified speech.dll, all three GGUF files and a Vulkan GPU"]
fn model_ids_match_loaded_gguf() -> anyhow::Result<()> {
    let dll = PathBuf::from(std::env::var("VRCT_TTS_BENCH_DLL")?);
    let dir = PathBuf::from(std::env::var("VRCT_TTS_BENCH_DIR")?);
    ensure!(runtime_verified(dll.parent().context("missing DLL directory")?, RUNTIME_DLLS), "runtime checksum mismatch");
    let (api, _) = open_lib(&dll).map_err(|e| anyhow!(e.message))?;
    type InfoString = unsafe extern "C" fn(P) -> *const c_char;
    unsafe {
        let name = api._lib.get::<InfoString>(b"speech_model_info_name\0")?;
        let arch = api._lib.get::<InfoString>(b"speech_model_info_architecture\0")?;
        let layout = api._lib.get::<unsafe extern "C" fn(P) -> u32>(b"speech_model_info_layout\0")?;
        for (id, expected_name, expected_arch, expected_layout) in [
            ("qwen3-0.6b", "Qwen3-TTS-12Hz-0.6B-CustomVoice", "qwen3-tts", 1),
            ("irodori-mf", "Irodori-TTS-v4.1-Small-MF", "irodori-tts", 2),
            ("irodori-v5-mf", "Irodori-TTS-v5-Small-MF", "irodori-tts", 5),
        ] {
            let model: Model = serde_json::from_value(serde_json::Value::String(id.to_owned()))?;
            let path = dir.join(model.file());
            ensure!(sha256_file(&path)? == model.asset().sha256, "{id}: GGUF checksum mismatch");
            let loaded = load_model(&api, &path).map_err(|(_, e)| e)?;
            let mut info = std::ptr::null_mut();
            api.check((api.speech_model_get_info)(loaded.model, &mut info), "model_get_info")?;
            let actual = (cstr(name(info)), cstr(arch(info)), layout(info));
            (api.speech_model_info_free)(info);
            assert_eq!((actual.0.as_str(), actual.1.as_str(), actual.2), (expected_name, expected_arch, expected_layout), "{id}");
        }
    }
    Ok(())
}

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
        "irodori-v5" => Model::IrodoriV5,
        _ => bail!("set VRCT_TTS_BENCH_MODEL to qwen, irodori or irodori-v5"),
    };
    // 比較元の DLL を指定するときも、その版の公開 zip から確認した SHA-256 が必要。
    if let Ok(expected) = std::env::var("VRCT_TTS_BENCH_SHA256") {
        ensure!(sha256_file(&dll)?.eq_ignore_ascii_case(&expected), "DLL checksum mismatch");
    } else {
        ensure!(runtime_verified(dll.parent().context("missing DLL directory")?, RUNTIME_DLLS), "runtime checksum mismatch");
    }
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
