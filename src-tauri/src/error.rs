//! UI に出すエラー `{ code, message, arg? }`。code は安定した snake_case (UI の texts.js `errors` が表示言語の文に引く。
//! 未知のコード・unknown は message をそのまま出す)、message は英語の原文 (title に残す)、arg は文に埋める値 (言語名・声の名前)。
//! コードの一覧はここだけ。コードを付けるエラーは `coded()` で作る (anyhow の context を重ねてもコードは残る)。

use serde::Serialize;

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// コードを付けていないエラー (UI は message を出す)
    Unknown,
    // 再生
    DeviceNotFound,
    DeviceTimeout,
    OutputStopped,
    // Google TTS
    TooManyRequests,
    Network,
    GoogleLang,
    /// arg = VRCT の言語名
    UnsupportedLanguage,
    // VOICEVOX
    EngineNotReady,
    /// tts / speech のスレッドが止まった
    ThreadStopped,
    // ローカル TTS (speech.cpp)
    SpeechNotLoaded,
    SpeechTimeout,
    NoGpu,
    DllLoad,
    DllMissing,
    DllDamaged,
    DllApi,
    NotInstalled,
    /// arg = 参照声の名前 (複数なら "、" 区切り)
    RefLoadFailed,
    RefNotFound,
    // ダウンロード
    DownloadRunning,
    Cancelled,
    Checksum,
    /// 声モデル (VVM) などの DL で、接続できない・時間切れ・受信が途中で切れた (保存先に書けない・容量不足・照合の失敗には付けない)
    DownloadNetwork,
    // 参照声の WAV
    WavInvalid,
    WavEncoding,
    WavShort,
    WavLong,
    WavLarge,
    Consent,
    // 接続
    UrlWs,
    TokenUrl,
}

/// コードつきのエラー。anyhow::Error に入れて運び、`AppError::from` で取り出す
#[derive(Debug)]
pub struct Coded {
    code: Code,
    arg: Option<String>,
    message: String,
}

impl std::fmt::Display for Coded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Coded {}

pub fn coded(code: Code, message: impl Into<String>) -> Coded {
    Coded { code, arg: None, message: message.into() }
}

pub fn coded_arg(code: Code, arg: impl Into<String>, message: impl Into<String>) -> Coded {
    Coded { code, arg: Some(arg.into()), message: message.into() }
}

/// UI へ渡すエラー (LogItem.error・Engine.message・SpeechEngine.message・command の Err)
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AppError {
    pub code: Code,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arg: Option<String>,
}

impl From<Coded> for AppError {
    fn from(c: Coded) -> Self {
        AppError { code: c.code, message: c.message, arg: c.arg }
    }
}

/// message は context を含む全文。コードは原因の連鎖のうち最初に見つかった `Coded` のもの
impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        let c = e.chain().find_map(|c| c.downcast_ref::<Coded>());
        AppError { code: c.map_or(Code::Unknown, |c| c.code), message: format!("{e:#}"), arg: c.and_then(|c| c.arg.clone()) }
    }
}

impl From<String> for AppError {
    fn from(message: String) -> Self {
        AppError { code: Code::Unknown, message, arg: None }
    }
}

impl From<&str> for AppError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context as _;

    #[test]
    fn keeps_code_through_context() {
        let e: anyhow::Error = coded_arg(Code::UnsupportedLanguage, "Klingon", "unsupported language: Klingon").into();
        let e = AppError::from(Err::<(), _>(e).context("outer").unwrap_err());
        assert_eq!((e.code, e.message.as_str(), e.arg.as_deref()), (Code::UnsupportedLanguage, "outer: unsupported language: Klingon", Some("Klingon")));
        assert_eq!(AppError::from(anyhow::anyhow!("x")).code, Code::Unknown);
        let json = serde_json::to_string(&AppError::from(coded(Code::DllMissing, "m"))).unwrap();
        assert_eq!(json, r#"{"code":"dll_missing","message":"m"}"#);
    }
}
