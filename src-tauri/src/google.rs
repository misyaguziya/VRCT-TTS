//! 日本語以外の読み上げ: Google 翻訳の translate_tts (gTTS と同じ非公式エンドポイント) から mp3 を取り、symphonia でデコードする。
//! gTTS と同様に長文は 100 文字程度に分けて1つずつ取る (1リクエストの上限)。

use std::time::Duration;

use anyhow::{Context as _, bail};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::errors::Error as SymError;

use crate::error::{Code, coded};

/// VRCT の言語名 → Google の言語コード (旧 Python 版 vrct_languages.py と同じ表)
pub(crate) const LANGS: &[(&str, &str)] = &[
    ("Afrikaans", "af"),
    ("Albanian", "sq"),
    ("Amharic", "am"),
    ("Arabic", "ar"),
    ("Armenian", "hy"),
    ("Azerbaijani", "az"),
    ("Basque", "eu"),
    ("Bengali", "bn"),
    ("Bosnian", "bs"),
    ("Bulgarian", "bg"),
    ("Burmese", "my"),
    ("Catalan", "ca"),
    ("Chinese Simplified", "zh-CN"),
    ("Chinese Traditional", "zh-TW"),
    ("Yue Chinese", "yue"),
    ("Croatian", "hr"),
    ("Czech", "cs"),
    ("Danish", "da"),
    ("Dutch", "nl"),
    ("English", "en"),
    ("Estonian", "et"),
    ("Filipino", "tl"),
    ("Finnish", "fi"),
    ("French", "fr"),
    ("Galician", "gl"),
    ("Georgian", "ka"),
    ("German", "de"),
    ("Greek", "el"),
    ("Gujarati", "gu"),
    ("Hebrew", "he"),
    ("Hindi", "hi"),
    ("Hungarian", "hu"),
    ("Icelandic", "is"),
    ("Indonesian", "id"),
    ("Italian", "it"),
    ("Japanese", "ja"),
    ("Kannada", "kn"),
    ("Kazakh", "kk"),
    ("Khmer", "km"),
    ("Korean", "ko"),
    ("Lao", "lo"),
    ("Latvian", "lv"),
    ("Lithuanian", "lt"),
    ("Macedonian", "mk"),
    ("Malay", "ms"),
    ("Malayalam", "ml"),
    ("Mongolian", "mn"),
    ("Nepali", "ne"),
    ("Norwegian", "no"),
    ("Persian", "fa"),
    ("Polish", "pl"),
    ("Portuguese", "pt"),
    ("Romanian", "ro"),
    ("Russian", "ru"),
    ("Serbian", "sr"),
    ("Sinhala", "si"),
    ("Slovak", "sk"),
    ("Slovenian", "sl"),
    ("Spanish", "es"),
    ("Sundanese", "su"),
    ("Swahili", "sw"),
    ("Swedish", "sv"),
    ("Tamil", "ta"),
    ("Telugu", "te"),
    ("Thai", "th"),
    ("Turkish", "tr"),
    ("Ukrainian", "uk"),
    ("Urdu", "ur"),
    ("Uzbek", "uz"),
    ("Vietnamese", "vi"),
];

pub fn language(vrct_name: &str) -> Option<(&'static str, &'static str)> {
    // 旧 VRCT の受信メッセージで使われる表記も受け付ける。
    let vrct_name = if vrct_name == "Cantonese" { "Yue Chinese" } else { vrct_name };
    LANGS.iter().copied().find(|(name, _)| *name == vrct_name)
}

pub fn lang_code(vrct_name: &str) -> Option<&'static str> {
    language(vrct_name).map(|(_, code)| code)
}

/// 1リクエストで送る最大文字数 (gTTS の GOOGLE_TTS_MAX_CHARS と同じ)
const MAX_CHARS: usize = 100;

/// 文で分け、それでも長い文は MAX_CHARS 以内の最後の空白・読点で、無ければ文字数で切る。
pub fn chunks(text: &str) -> Vec<String> {
    let is_break = |c: char| c.is_whitespace() || matches!(c, ',' | '、' | '，' | ';' | ':' | '；' | '：');
    let mut out = Vec::new();
    for sentence in crate::tts::split_sentences(text) {
        let mut rest = sentence.as_str();
        while let Some((limit, _)) = rest.char_indices().nth(MAX_CHARS) {
            let head = &rest[..limit];
            // 区切り文字の直後で切る (区切りが先頭なら文字数で切る)
            let cut = head
                .char_indices()
                .rev()
                .find(|&(i, c)| i > 0 && is_break(c))
                .map_or(limit, |(i, c)| i + c.len_utf8());
            out.push(rest[..cut].trim().to_owned());
            rest = rest[cut..].trim_start();
        }
        out.push(rest.to_owned());
    }
    out.retain(|s| s.chars().any(char::is_alphanumeric));
    out
}

pub fn url(text: &str, lang: &str) -> reqwest::Url {
    reqwest::Url::parse_with_params(
        "https://translate.google.com/translate_tts",
        &[("ie", "UTF-8"), ("client", "tw-ob"), ("tl", lang), ("q", text)],
    )
    .expect("constant base URL")
}

/// 1チャンクを取得してデコードする → (サンプルレート, mono f32)。tts スレッドから呼ぶ (tokio の外)。
/// ponytail: 取得中は tts スレッドが塞がり VOICEVOX の合成も待つ。混在で遅れが目立つなら取得を別スレッドへ分ける。
pub fn fetch(text: &str, lang: &str) -> anyhow::Result<(u32, Vec<f32>)> {
    let mp3 = tauri::async_runtime::block_on(async {
        let client = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()?;
        let resp = client.get(url(text, lang)).send().await.map_err(|e| coded(Code::Network, format!("Google TTS: network error: {e}")))?;
        match resp.status().as_u16() {
            200 => {}
            429 => bail!(coded(Code::TooManyRequests, "Google TTS: too many requests (HTTP 429). Wait a while and try again")),
            400 | 404 => bail!(coded(Code::GoogleLang, format!("Google TTS: HTTP {} (language \"{lang}\" may be unsupported)", resp.status().as_u16()))),
            s => bail!("Google TTS: HTTP {s}"),
        }
        Ok(resp.bytes().await.map_err(|e| coded(Code::Network, format!("Google TTS: network error: {e}")))?)
    })?;
    decode_mp3(mp3.to_vec()).context("Google TTS: mp3 decode")
}

fn decode_mp3(mp3: Vec<u8>) -> anyhow::Result<(u32, Vec<f32>)> {
    use symphonia::core::{codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint};
    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(mp3)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let mut format = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())?
        .format;
    let track = format.default_track().context("no audio track")?;
    let track_id = track.id;
    let mut rate = track.codec_params.sample_rate.unwrap_or(0);
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;
    let mut out = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(_)) => continue, // 壊れたフレームは飛ばす
            Err(e) => return Err(e.into()),
        };
        let spec = *decoded.spec();
        rate = spec.rate;
        let ch = spec.channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        out.extend(buf.samples().chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32));
    }
    if rate == 0 || out.is_empty() {
        bail!("no audio");
    }
    Ok((rate, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_codes() {
        assert_eq!(lang_code("English"), Some("en"));
        assert_eq!(lang_code("Chinese Simplified"), Some("zh-CN"));
        assert_eq!(lang_code("Chinese Traditional"), Some("zh-TW"));
        assert_eq!(lang_code("Cantonese"), lang_code("Yue Chinese"));
        assert_eq!(lang_code("Yue Chinese"), Some("yue"));
        assert_eq!(lang_code("Klingon"), None);
        assert_eq!(lang_code(""), None);
    }

    #[test]
    fn url_encodes_query() {
        let u = url("Hello & bye?", "en").to_string();
        assert_eq!(u, "https://translate.google.com/translate_tts?ie=UTF-8&client=tw-ob&tl=en&q=Hello+%26+bye%3F");
    }

    #[test]
    fn splits_long_text() {
        assert_eq!(chunks("Hello. How are you?"), vec!["Hello.", "How are you?"]);
        let words = "word ".repeat(50); // 250 文字、文の区切り無し
        let c = chunks(&words);
        assert!(c.iter().all(|s| s.chars().count() <= MAX_CHARS && s.ends_with("word")), "{c:?}");
        assert_eq!(c.join(" ").split(' ').count(), 50);
        // 空白の無い言語は文字数で切る
        let thai = "ก".repeat(250);
        assert_eq!(chunks(&thai).iter().map(|s| s.chars().count()).collect::<Vec<_>>(), vec![100, 100, 50]);
        assert!(chunks(" ... ").is_empty());
    }

    /// ネットワークを使うので手動: cargo test -- --ignored live_fetch
    #[test]
    #[ignore]
    fn live_fetch() {
        let (rate, pcm) = fetch("Hello world", "en").unwrap();
        assert_eq!(rate, 24_000);
        assert!(pcm.len() > rate as usize / 2, "{}", pcm.len());
    }
}
