//! Irodori-TTS の参照声 (自分の声、または本人の許可がある声)。アプリデータフォルダ `voices/` に
//! `<id>.wav` と `<id>.json` (名前・同意した日時) を置く。外部には送らない。

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure};
use serde::{Deserialize, Serialize};

use crate::error::{Code, coded};

/// speech.cpp が受ける参照の長さの上限
const MAX_SECONDS: f64 = 120.0;
const MIN_SECONDS: f64 = 1.0;
/// 120 秒の 48kHz・ステレオ・32bit で約 46MB
pub const MAX_BYTES: usize = 50 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 40;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RefVoice {
    pub id: String,
    pub name: String,
    /// 「自分の声、または本人の許可がある声です」に同意した日時 (UNIX 秒)
    pub consent_at: u64,
}

pub fn wav_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.wav"))
}

/// `add` が作る形 (`v` + 作成時刻の16進) か。id はパスに使うので、これ以外は受けない
fn valid_id(id: &str) -> bool {
    id.strip_prefix('v').is_some_and(|h| !h.is_empty() && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// 登録順 (id は作成時刻の16進なので名前順 = 登録順)。WAV の無いもの・壊れた json・
/// id が不正なもの / ファイル名と違うもの (手で置いた json の id にパスを入れられないように) は飛ばす
pub fn list(dir: &Path) -> Vec<RefVoice> {
    let mut out: Vec<RefVoice> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| {
            let v = serde_json::from_str::<RefVoice>(&std::fs::read_to_string(&p).ok()?).ok()?;
            (valid_id(&v.id) && p.file_stem()? == v.id.as_str()).then_some(v)
        })
        .filter(|v| wav_path(dir, &v.id).is_file())
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// RIFF/WAVE (PCM / float / extensible) で 1〜120 秒か。秒数を返す (デコードは speech.cpp が行う)
pub fn validate_wav(b: &[u8]) -> anyhow::Result<f64> {
    ensure!(b.len() <= MAX_BYTES, coded(Code::WavLarge, format!("the file is larger than {} MB", MAX_BYTES / 1024 / 1024)));
    ensure!(b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WAVE", coded(Code::WavInvalid, "not a WAV file"));
    let u16_at = |s: &[u8], i: usize| u16::from_le_bytes([s[i], s[i + 1]]);
    let (mut pos, mut fmt, mut data) = (12usize, None, None);
    while pos + 8 <= b.len() {
        let len = u32::from_le_bytes(b[pos + 4..pos + 8].try_into()?) as usize;
        // 長さが実際より長い (録音途中で書き出した等) ときは残り全部
        let body = &b[pos + 8..pos.saturating_add(8).saturating_add(len).min(b.len())];
        match &b[pos..pos + 4] {
            b"fmt " => fmt = Some(body),
            b"data" => data = Some(body.len()),
            _ => {}
        }
        pos = pos.saturating_add(8).saturating_add(len).saturating_add(len & 1);
    }
    let fmt = fmt.filter(|f| f.len() >= 16).ok_or_else(|| coded(Code::WavInvalid, "the WAV file has no format chunk"))?;
    let (tag, ch, align, bits) = (u16_at(fmt, 0), u16_at(fmt, 2), u16_at(fmt, 12), u16_at(fmt, 14));
    let rate = u32::from_le_bytes(fmt[4..8].try_into()?);
    ensure!(matches!(tag, 1 | 3 | 0xFFFE), coded(Code::WavEncoding, "unsupported WAV encoding (use PCM)"));
    ensure!(
        (1..=8).contains(&ch) && (8_000..=192_000).contains(&rate) && matches!(bits, 8 | 16 | 24 | 32) && align > 0,
        coded(Code::WavEncoding, format!("unsupported WAV format ({ch} ch, {rate} Hz, {bits} bit)"))
    );
    let data = data.ok_or_else(|| coded(Code::WavInvalid, "the WAV file has no audio data"))?;
    let secs = data as f64 / (f64::from(align) * f64::from(rate));
    ensure!(secs >= MIN_SECONDS, coded(Code::WavShort, format!("too short ({secs:.1} s; at least {MIN_SECONDS} s)")));
    ensure!(secs <= MAX_SECONDS, coded(Code::WavLong, format!("longer than {MAX_SECONDS} s ({secs:.0} s)")));
    Ok(secs)
}

/// 検証して保存する (WAV → json の順。json があるものだけが登録済み)。`consent` が無ければ登録しない
pub fn add(dir: &Path, name: &str, wav: &[u8], consent: bool) -> anyhow::Result<RefVoice> {
    ensure!(consent, coded(Code::Consent, "consent is required: register only your own voice or a voice you have permission to use"));
    let name = name.trim();
    ensure!(!name.is_empty() && name.chars().count() <= MAX_NAME_CHARS, "name must be 1 to {MAX_NAME_CHARS} characters");
    ensure!(!name.chars().any(char::is_control), "name contains control characters");
    validate_wav(wav)?;
    std::fs::create_dir_all(dir)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let mut ms = now.as_millis();
    let id = loop {
        let id = format!("v{ms:x}");
        if !wav_path(dir, &id).exists() {
            break id;
        }
        ms += 1;
    };
    let v = RefVoice { id, name: name.to_owned(), consent_at: now.as_secs() };
    crate::config::write_atomic(&wav_path(dir, &v.id), wav)?;
    if let Err(e) = crate::config::write_atomic(&dir.join(format!("{}.json", v.id)), serde_json::to_string_pretty(&v)?.as_bytes()) {
        let _ = std::fs::remove_file(wav_path(dir, &v.id));
        return Err(e);
    }
    Ok(v)
}

/// id は登録済みのものだけ受ける (パスに使うので)
pub fn delete(dir: &Path, id: &str) -> anyhow::Result<()> {
    if !list(dir).iter().any(|v| v.id == id) {
        bail!(coded(Code::RefNotFound, "reference voice not found"));
    }
    std::fs::remove_file(dir.join(format!("{id}.json")))?;
    let _ = std::fs::remove_file(wav_path(dir, id));
    Ok(())
}

/// webview から header で受けた名前 (encodeURIComponent) を戻す
pub fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, ch: u16, bits: u16, secs: f64) -> Vec<u8> {
        let align = ch * bits / 8;
        let data = (secs * f64::from(rate)) as usize * align as usize;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&ch.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
        b.extend_from_slice(&align.to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        // 余計なチャンク (LIST) も読み飛ばす
        b.extend_from_slice(b"LIST");
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(b"abc\0");
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data as u32).to_le_bytes());
        b.resize(b.len() + data, 0);
        b
    }

    #[test]
    fn validates_wav() {
        assert!((validate_wav(&wav(48_000, 2, 16, 10.0)).unwrap() - 10.0).abs() < 1e-6);
        assert!(validate_wav(&wav(24_000, 1, 16, 120.0)).is_ok());
        assert!(validate_wav(&wav(24_000, 1, 16, 121.0)).unwrap_err().to_string().contains("longer than"));
        assert!(validate_wav(&wav(24_000, 1, 16, 0.5)).unwrap_err().to_string().contains("too short"));
        assert!(validate_wav(b"ID3\x03 not a wav file").is_err());
        let mut mp3ish = wav(24_000, 1, 16, 2.0);
        mp3ish[20] = 0x55; // format tag = MPEG
        assert!(validate_wav(&mp3ish).unwrap_err().to_string().contains("encoding"));
        assert!(validate_wav(&vec![0u8; MAX_BYTES + 1]).unwrap_err().to_string().contains("larger"));
        // data の長さが実際より長い
        let mut cut = wav(24_000, 1, 16, 3.0);
        cut.truncate(cut.len() - 24_000 * 2);
        assert!((validate_wav(&cut).unwrap() - 2.0).abs() < 1e-6);
    }

    #[test]
    fn add_list_delete() {
        let dir = std::env::temp_dir().join(format!("vrct-tts-voices-{}", std::process::id()));
        let w = wav(24_000, 1, 16, 2.0);
        assert!(add(&dir, "me", &w, false).unwrap_err().to_string().contains("consent"));
        assert!(add(&dir, "  ", &w, true).is_err());
        assert!(add(&dir, "me", b"RIFFxxxxWAVE", true).is_err());
        assert!(!dir.exists() || list(&dir).is_empty(), "検証に落ちたら何も残さない");
        let a = add(&dir, " 自分の声 ", &w, true).unwrap();
        let b = add(&dir, "two", &w, true).unwrap();
        assert_eq!(a.name, "自分の声");
        assert!(a.consent_at > 1_700_000_000);
        assert_eq!(list(&dir), vec![a.clone(), b.clone()]);
        assert!(delete(&dir, "../config").is_err());
        delete(&dir, &a.id).unwrap();
        assert_eq!(list(&dir), vec![b.clone()]);
        assert!(!wav_path(&dir, &a.id).exists());

        // json の id がパスになっている・ファイル名と違うものは一覧に出さず、消させない
        std::fs::write(dir.join("..").join("victim.wav"), &w).unwrap();
        for (file, id) in [("vbad.json", "../victim"), ("v1.json", b.id.as_str()), ("vAB.json", "vAB")] {
            let fake = RefVoice { id: id.into(), name: "x".into(), consent_at: 1 };
            std::fs::write(dir.join(file), serde_json::to_string(&fake).unwrap()).unwrap();
        }
        std::fs::write(dir.join("vAB.wav"), &w).unwrap();
        assert_eq!(list(&dir), vec![b]);
        assert!(delete(&dir, "../victim").is_err());
        assert!(dir.join("..").join("victim.wav").exists());
        let _ = std::fs::remove_file(dir.join("..").join("victim.wav"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn checks_ids() {
        assert!(valid_id("v19c2a3f4e5d"));
        for bad in ["", "v", "V12", "v12G", "vAB", "../v1", "v1/..", "v1.json", "x12"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn decodes_header_name() {
        assert_eq!(percent_decode("%E8%87%AA%E5%88%86%20me").as_deref(), Some("自分 me"));
        assert_eq!(percent_decode("abc"), Some("abc".into()));
        assert_eq!(percent_decode("%E8%8"), None);
        assert_eq!(percent_decode("%FF"), None);
    }
}
