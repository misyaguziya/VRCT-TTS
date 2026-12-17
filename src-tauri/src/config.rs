//! `config.json` (アプリデータフォルダ) の読み書きと、旧 Python 版 config.json からの移行。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DEFAULT_WS_URL: &str = "ws://127.0.0.1:2231";
/// 0.vvm のずんだもん ノーマル
const DEFAULT_STYLE_ID: u32 = 3;
const DEFAULT_STANDALONE_LANGUAGE: &str = "Japanese";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "UPPERCASE")]
pub enum MsgType {
    Sent,
    Received,
    Chat,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum TextKind {
    Source,
    Translation,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "engine", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum Voice {
    Voicevox { style_id: u32 },
    Google,
    /// speech.cpp のローカル TTS。voice: Qwen は話者名、Irodori は "none" (声質お任せ) か参照声の id
    Speech {
        model: crate::speech::Model,
        voice: String,
        /// Irodori: 声質・話し方の文章指定
        #[serde(default, skip_serializing_if = "Option::is_none")]
        instructions: Option<String>,
    },
}

impl Voice {
    /// 日本語だけを読む声 (訳文が複数あれば日本語訳を選ぶ)
    pub fn japanese_only(&self) -> bool {
        matches!(self, Voice::Voicevox { .. }) || matches!(self, Voice::Speech { model, .. } if model.is_irodori())
    }
}

/// 欠けたフィールドは既定値で補う (手で編集した・古い版の config.json を丸ごと捨てない)
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Route {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub types: Vec<MsgType>,
    pub text: TextKind,
    pub voice: Voice,
    /// cpal device id。[0]=主出力, [1]=モニター。空なら既定デバイス
    pub outputs: Vec<String>,
    pub volume: f32,
    pub speed: f32,
}

impl Default for Route {
    fn default() -> Self {
        Route {
            id: String::new(),
            name: String::new(),
            enabled: false,
            types: vec![],
            text: TextKind::Translation,
            voice: Voice::Voicevox { style_id: DEFAULT_STYLE_ID },
            outputs: vec![],
            volume: 0.8,
            speed: 1.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// token は含めない (`set_connection` / 移行で ws_token へ移す)
    pub ws_url: String,
    pub ws_token: String,
    pub routes: Vec<Route>,
    /// 表示言語 (ja / en / ko / zh-Hant / zh-Hans)。空なら UI が OS のロケールから決める
    pub language: String,
    /// 手入力と試聴に使う VRCT の言語名。
    pub standalone_language: String,
}

impl Default for Config {
    fn default() -> Self {
        Self::default_with(None)
    }
}

impl Config {
    /// `virtual_out` は "CABLE Input" 等の仮想デバイス id (あればボイチェンの出力先にする)
    pub fn default_with(virtual_out: Option<String>) -> Self {
        let route = |id: &str, name: &str, enabled, ty, text, outputs| Route {
            id: id.into(),
            name: name.into(),
            enabled,
            types: vec![ty],
            text,
            outputs,
            ..Route::default()
        };
        Config {
            ws_url: DEFAULT_WS_URL.into(),
            ws_token: String::new(),
            language: String::new(),
            standalone_language: DEFAULT_STANDALONE_LANGUAGE.into(),
            routes: vec![
                // 仮想マイクへ出すので明示的に有効化されるまで off
                route("voice_changer", "ボイチェン", false, MsgType::Sent, TextKind::Source, virtual_out.into_iter().collect()),
                route("reader", "読み上げ", true, MsgType::Received, TextKind::Translation, vec![]),
            ],
        }
    }

    /// 旧 Python 版 config.json (snake_case フラット) から移行する。旧版の挙動を保つ:
    /// 旧版は SENT/CHAT だけを読み (RECEIVED は無視)、play_source=原文 / play_dest=訳文 (既定 false / true)。
    /// 出力デバイスは PyAudio の index で cpal id に対応付けられないので移さない。
    pub fn migrate_legacy(old: &Value, virtual_out: Option<String>) -> Self {
        let mut c = Self::default_with(virtual_out);
        let s = |k: &str| old.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
        let f = |k: &str| old.get(k).and_then(Value::as_f64).map(|v| v as f32);
        let b = |k: &str, d: bool| old.get(k).and_then(Value::as_bool).unwrap_or(d);
        if let Some(url) = s("ws_url") {
            let (url, token) = crate::ws::split_token(url);
            c.ws_url = url;
            c.ws_token = token.unwrap_or_default();
        }
        if let Some(token) = s("ws_token") {
            c.ws_token = token.into();
        }
        let style = old.get("speaker_id").and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok());
        for r in &mut c.routes {
            if let Some(style_id) = style {
                r.voice = Voice::Voicevox { style_id };
            }
            if let Some(v) = f("volume") {
                r.volume = v.clamp(0.0, 1.0);
            }
            if let Some(v) = f("speed") {
                r.speed = v.clamp(0.5, 2.0);
            }
        }
        let (play_source, play_dest) = (b("play_source", false), b("play_dest", true));
        let vc = &mut c.routes[0];
        vc.types = vec![MsgType::Sent, MsgType::Chat];
        vc.enabled = play_source || play_dest;
        // ponytail: 1ルート1テキストなので両方 on なら原文だけ読む。両方要るならルートを2本に分ける。
        vc.text = if play_source { TextKind::Source } else { TextKind::Translation };
        c.routes[1].enabled = false;
        c
    }

    /// `path` が無ければ `legacy` (旧版 config.json) から移行、それも無ければ既定値。
    /// 壊れた config.json は `config.json.<unix秒>.bak` に退避してから既定値で起動する。
    /// 読めない・退避できないときは Err (呼び出し側は保存しないこと: 元ファイルを上書きしない)。
    pub fn load(path: &Path, legacy: Option<PathBuf>, virtual_out: Option<String>) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) => match serde_json::from_str::<Self>(&s) {
                Ok(mut c) => {
                    c.standalone_language = crate::google::language(&c.standalone_language)
                        .map_or(DEFAULT_STANDALONE_LANGUAGE, |(name, _)| name).into();
                    Ok(c)
                }
                Err(e) => {
                    back_up(path, &e)?;
                    Ok(Self::default_with(virtual_out))
                }
            },
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(anyhow::anyhow!("config.json read error: {e}")),
            Err(_) => {
                let old = legacy
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    // 旧版の形かどうかを snake_case のキーで判定
                    .filter(|v| v.get("ws_url").is_some() || v.get("speaker_id").is_some());
                Ok(match old {
                    Some(old) => Self::migrate_legacy(&old, virtual_out),
                    None => Self::default_with(virtual_out),
                })
            }
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_atomic(path, serde_json::to_string_pretty(self)?.as_bytes())
    }
}

/// 一時ファイルに書いて fsync してから rename (書き込み途中で落ちても元のファイルを壊さない)
pub fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// 壊れたファイルを `<name>.<unix秒>.bak` に退避する
pub fn back_up(path: &Path, why: &dyn std::fmt::Display) -> anyhow::Result<()> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let bak = path.with_extension(format!("{ext}.{secs}.bak"));
    std::fs::rename(path, &bak).map_err(|re| anyhow::anyhow!("{} is broken ({why}) and could not be backed up: {re}", path.display()))?;
    eprintln!("{} parse error: {why}; moved to {}", path.display(), bak.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_and_roundtrip() {
        let old = serde_json::json!({
            "speaker_id": 8, "volume": 1.5, "speed": 1.2, "device_index": 4,
            "ws_url": "ws://127.0.0.1:9999", "ws_token": "abc", "play_source": true
        });
        let c = Config::migrate_legacy(&old, Some("cable".into()));
        assert_eq!(c.ws_url, "ws://127.0.0.1:9999");
        assert_eq!(c.ws_token, "abc");
        assert!(c.routes[0].enabled);
        assert_eq!(c.routes[0].text, TextKind::Source);
        assert_eq!(c.routes[0].types, vec![MsgType::Sent, MsgType::Chat]);
        assert_eq!(c.routes[0].outputs, vec!["cable".to_string()]);
        assert!(!c.routes[1].enabled, "旧版は RECEIVED を読まない");
        assert_eq!(c.routes[1].voice, Voice::Voicevox { style_id: 8 });
        assert_eq!(c.routes[1].volume, 1.0);

        // TS 側と同じ camelCase / タグ形式
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["wsUrl"], "ws://127.0.0.1:9999");
        assert_eq!(v["routes"][0]["types"][1], "CHAT");
        assert_eq!(v["routes"][1]["voice"], serde_json::json!({"engine": "voicevox", "styleId": 8}));
        assert_eq!(serde_json::from_value::<Config>(v).unwrap(), c);

        let sp = serde_json::json!({"engine": "speech", "model": "irodori-mf", "voice": "none", "instructions": "低い声で"});
        let v: Voice = serde_json::from_value(sp.clone()).unwrap();
        assert!(v.japanese_only());
        assert_eq!(serde_json::to_value(&v).unwrap(), sp);
        let q: Voice = serde_json::from_value(serde_json::json!({"engine": "speech", "model": "qwen3-0.6b", "voice": "ryan"})).unwrap();
        assert!(!q.japanese_only());
        assert_eq!(serde_json::to_value(&q).unwrap(), serde_json::json!({"engine": "speech", "model": "qwen3-0.6b", "voice": "ryan"}));
    }

    #[test]
    fn migrate_defaults_and_odd_values() {
        // 旧版の既定 (play_source=false, play_dest=true) → 訳文を読む。URL の token は ws_token へ。範囲外 speaker_id は無視
        let c = Config::migrate_legacy(
            &serde_json::json!({"ws_url": "ws://h:1/?token=a%26b", "speaker_id": 4_294_967_299u64}),
            None,
        );
        assert!(c.routes[0].enabled);
        assert_eq!(c.routes[0].text, TextKind::Translation);
        assert_eq!((c.ws_url.as_str(), c.ws_token.as_str()), ("ws://h:1/", "a&b"));
        assert_eq!(c.routes[0].voice, Voice::Voicevox { style_id: DEFAULT_STYLE_ID });
        let off = Config::migrate_legacy(&serde_json::json!({"play_dest": false}), None);
        assert!(!off.routes[0].enabled);
    }

    #[test]
    fn load_tolerates_unknown_and_missing_fields() {
        let dir = std::env::temp_dir().join(format!("vrct-tts-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, r#"{"wsUrl":"ws://x:1","future":1,"routes":[{"id":"r","enabled":true,"extra":[]}]}"#).unwrap();
        let c = Config::load(&path, None, None).unwrap();
        assert_eq!(c.ws_url, "ws://x:1");
        assert_eq!(c.routes[0].id, "r");
        assert_eq!(c.routes[0].volume, 0.8);
        assert_eq!(c.standalone_language, "Japanese");
        let mut changed = c.clone();
        changed.standalone_language = "English".into();
        changed.save(&path).unwrap();
        assert_eq!(Config::load(&path, None, None).unwrap(), changed);

        changed.standalone_language = "unknown".into();
        changed.save(&path).unwrap();
        assert_eq!(Config::load(&path, None, None).unwrap(), c);

        // 壊れたファイルは .bak に退避して既定値
        std::fs::write(&path, "{broken").unwrap();
        assert_eq!(Config::load(&path, None, None).unwrap(), Config::default());
        assert!(!path.exists());
        assert!(std::fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".bak")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
