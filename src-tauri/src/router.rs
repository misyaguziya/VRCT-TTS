//! VRCT から受信した JSON → 一致した Route ごとに読み上げるテキストと言語を決める。

use std::collections::HashMap;

use serde::Deserialize;

use crate::config::{MsgType, Route, TextKind};

#[derive(Deserialize)]
struct VrctMsg {
    #[serde(rename = "type")]
    kind: MsgType,
    #[serde(default)]
    message: String,
    #[serde(default)]
    translation: Vec<Option<String>>,
    #[serde(default)]
    src_languages: HashMap<String, Lang>,
    #[serde(default)]
    dst_languages: HashMap<String, Lang>,
}

#[derive(Deserialize)]
struct Lang {
    #[serde(default)]
    language: String,
}

#[derive(Debug, PartialEq)]
pub struct Pick {
    pub route_id: String,
    /// 発話の種別 (LogItem.msgType)
    pub kind: MsgType,
    pub text: String,
    /// VRCT の言語名 ("Japanese" 等)。不明なら空
    pub lang: String,
}

/// 1メッセージで読む最大文字数 (合成を長時間占有させない)
const MAX_CHARS: usize = 1000;

/// 対象外 (未知の type / 不正 JSON) は空を返す。
pub fn route(raw: &str, routes: &[Route]) -> Vec<Pick> {
    let Ok(msg) = serde_json::from_str::<VrctMsg>(raw) else {
        return vec![];
    };
    let lang = |m: &HashMap<String, Lang>, i: usize| m.get(&i.to_string()).map(|l| l.language.clone()).unwrap_or_default();
    let translation = |i: usize| msg.translation.get(i - 1).and_then(|t| t.as_deref()).unwrap_or("");
    routes
        .iter()
        .filter(|r| r.enabled && r.types.contains(&msg.kind))
        .filter_map(|r| {
            let (text, lang) = match r.text {
                TextKind::Source => (msg.message.as_str(), lang(&msg.src_languages, 1)),
                TextKind::Translation => {
                    // 訳先は最大3つ (dst_languages "1".."3" と translation[0..3] が対応)。
                    // 日本語だけの声 (VOICEVOX / Irodori) なら日本語訳を優先 (旧 main.py と同じ)、無ければ先頭。
                    let ja = r
                        .voice
                        .japanese_only()
                        .then(|| (1..=3).find(|&i| lang(&msg.dst_languages, i) == "Japanese" && !translation(i).trim().is_empty()))
                        .flatten();
                    let i = ja.unwrap_or(1);
                    (translation(i), lang(&msg.dst_languages, i))
                }
            };
            let text: String = html_escape::decode_html_entities(text).trim().chars().take(MAX_CHARS).collect();
            (!text.is_empty()).then(|| Pick { route_id: r.id.clone(), kind: msg.kind, text, lang })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Voice};

    #[test]
    fn picks_text_per_route() {
        let mut routes = Config::default_with(None).routes;
        routes[0].enabled = true; // voice_changer: SENT / source
        let sent = r#"{"type":"SENT","message":"こんにちは &amp; またね","translation":["Hello"],
            "src_languages":{"1":{"language":"Japanese","country":"Japan"}},"dst_languages":{"1":{"language":"English"}}}"#;
        assert_eq!(
            route(sent, &routes),
            vec![Pick { route_id: "voice_changer".into(), kind: MsgType::Sent, text: "こんにちは & またね".into(), lang: "Japanese".into() }]
        );

        // reader: RECEIVED / translation[0]
        let recv = r#"{"type":"RECEIVED","message":"Hi","translation":["やあ"],"dst_languages":{"1":{"language":"Japanese"}}}"#;
        assert_eq!((route(recv, &routes)[0].text.as_str(), route(recv, &routes)[0].kind), ("やあ", MsgType::Received));

        // 訳が無い・無効ルート・未知 type・不正 JSON は何も読まない
        assert!(route(r#"{"type":"RECEIVED","message":"Hi","translation":[]}"#, &routes).is_empty());
        routes[1].enabled = false;
        assert!(route(recv, &routes).is_empty());
        assert!(route(r#"{"type":"STATUS"}"#, &routes).is_empty());
        assert!(route("not json", &routes).is_empty());
    }

    #[test]
    fn prefers_japanese_translation_and_truncates() {
        let routes = Config::default_with(None).routes;
        let recv = r#"{"type":"RECEIVED","message":"Hola","translation":["Hello","こんにちは"],
            "dst_languages":{"1":{"language":"English"},"2":{"language":"Japanese"}}}"#;
        let p = route(recv, &routes);
        assert_eq!((p[0].text.as_str(), p[0].lang.as_str()), ("こんにちは", "Japanese"));

        // google の声なら先頭の訳
        let mut g = routes.clone();
        g[1].voice = Voice::Google;
        assert_eq!(route(recv, &g)[0].text, "Hello");

        let long = format!(r#"{{"type":"RECEIVED","translation":["{}"]}}"#, "あ".repeat(5000));
        assert_eq!(route(&long, &routes)[0].text.chars().count(), MAX_CHARS);
    }
}
