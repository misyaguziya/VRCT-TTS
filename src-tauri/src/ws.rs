//! VRCT の WebSocket を購読する。切れたら指数バックオフ (1→30s) で再接続、403 (token 不一致) では止まる。

use std::{borrow::Cow, time::Duration};

use futures_util::StreamExt as _;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error, Message};

use crate::{AppError, AppState, Code, ConnState, coded, lock};

/// VRCT のメッセージは数 KB。巨大フレームでメモリを食われないよう上限を置く
const MAX_MESSAGE: usize = 1 << 20;

pub fn start(app: AppHandle) -> JoinHandle<()> {
    tauri::async_runtime::spawn(run(app))
}

async fn run(app: AppHandle) {
    let st = app.state::<AppState>();
    let (url, token) = {
        let c = lock(&st.config);
        (c.ws_url.clone(), c.ws_token.clone())
    };
    // UI / event / ログには token を出さない
    let shown = split_token(&url).0;
    // 古い保存設定に、別の接続先用の URL が token として残っていても送らない。
    let Ok(token) = normalize_token(&shown, &token) else {
        st.set_connection(ConnState::Forbidden, &shown);
        return;
    };
    let Ok(target) = with_token(&url, &token) else {
        st.set_connection(ConnState::Disconnected, &shown);
        return;
    };
    let ws_config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
    let mut backoff = 1;
    st.set_connection(ConnState::Connecting, &shown);
    loop {
        match tokio_tungstenite::connect_async_with_config(target.as_str(), Some(ws_config), false).await {
            Ok((mut ws, _)) => {
                backoff = 1;
                st.set_connection(ConnState::Connected, &shown);
                while let Some(msg) = ws.next().await {
                    match msg {
                        Ok(Message::Text(t)) => st.on_message(&t),
                        Ok(Message::Close(_)) => break,
                        Ok(_) => {}
                        Err(e) => {
                            eprintln!("ws read: {e}");
                            break;
                        }
                    }
                }
            }
            Err(Error::Http(resp)) if matches!(resp.status().as_u16(), 401 | 403) => {
                st.set_connection(ConnState::Forbidden, &shown);
                return;
            }
            Err(e) => eprintln!("ws connect {shown}: {e}"),
        }
        st.set_connection(ConnState::Reconnecting, &shown);
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(30);
    }
}

/// VRCT のコピー機能は token 付きの URL を返す。token 欄に貼られた場合は
/// 接続先が一致するときだけ中身を使い、別のサーバーには渡さない。
pub fn normalize_token<'a>(endpoint: &str, token: &'a str) -> Result<Cow<'a, str>, AppError> {
    let pasted = token.trim();
    if !pasted.starts_with("ws://") && !pasted.starts_with("wss://") {
        return Ok(Cow::Borrowed(token));
    }
    let (address, embedded) = split_token(pasted);
    if let (Ok(expected), Ok(actual), Some(value)) = (tauri::Url::parse(endpoint), tauri::Url::parse(&address), embedded)
        && expected == actual
    {
        return Ok(Cow::Owned(value));
    }
    Err(coded(Code::TokenUrl, "Paste the WebSocket URL copied from VRCT into the URL field.").into())
}

pub fn parse_endpoint(url: &str) -> Result<tauri::Url, AppError> {
    tauri::Url::parse(url).ok().filter(|u| u.scheme() == "ws" && u.has_host())
        .ok_or_else(|| coded(Code::UrlWs, "Enter a valid ws:// URL.").into())
}

/// URL の直列化でルートパスの / を補い、HTTP に送らないフラグメントを外す。
fn with_token(url: &str, token: &str) -> Result<tauri::Url, AppError> {
    let (address, embedded) = split_token(url);
    let mut target = parse_endpoint(&address)?;
    target.set_fragment(None);
    let token = embedded.as_deref().unwrap_or(token);
    if !token.is_empty() {
        target.query_pairs_mut().append_pair("token", token);
    }
    Ok(target)
}

/// URL から `token=` クエリを取り除き、(token 抜きの URL, デコード済みの非空 token) を返す。
pub fn split_token(url: &str) -> (String, Option<String>) {
    let (base, frag) = url.split_once('#').map_or((url, None), |(b, f)| (b, Some(f)));
    let Some((path, query)) = base.split_once('?') else { return (url.to_owned(), None) };
    let mut token = None;
    let rest: Vec<&str> = query
        .split('&')
        .filter(|kv| match kv.strip_prefix("token=") {
            Some(v) => {
                if !v.is_empty() {
                    token = Some(percent_decode(v));
                }
                false
            }
            None => !kv.is_empty(),
        })
        .collect();
    let mut out = path.to_owned();
    if !rest.is_empty() {
        out = format!("{out}?{}", rest.join("&"));
    }
    if let Some(f) = frag {
        out = format!("{out}#{f}");
    }
    (out, token)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'+', _) => {
                out.push(b' ');
                i += 1;
            }
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_url_in_token_field() {
        let url = "ws://127.0.0.1:2231";
        assert_eq!(normalize_token(url, "plain").unwrap(), "plain");
        assert_eq!(normalize_token(url, " a&b ").unwrap(), " a&b ");
        assert_eq!(normalize_token(url, "ws://127.0.0.1:2231/?token=a%26b").unwrap(), "a&b");
        assert!(normalize_token(url, "ws://127.0.0.1:2299/?token=a").is_err());
        assert!(normalize_token(url, "ws://127.0.0.1:2231/?token=").is_err());
    }

    #[test]
    fn token_in_url() {
        let target = |url: &str, token: &str| with_token(url, token).unwrap().to_string();
        assert_eq!(target("ws://h:1", ""), "ws://h:1/");
        assert_eq!(target("ws://h:1", "a&b =/"), "ws://h:1/?token=a%26b+%3D%2F");
        assert_eq!(target("ws://h:1/p", "日本"), "ws://h:1/p?token=%E6%97%A5%E6%9C%AC");
        assert_eq!(target("ws://h:1/?x=1#f", "t"), "ws://h:1/?x=1&token=t");
        assert_eq!(target("ws://h:1#f", "t"), "ws://h:1/?token=t");
        // 貼り付け URL に token があれば設定の token は付けない。空の token= は無いのと同じ
        assert_eq!(target("ws://h:1/?token=u", "t"), "ws://h:1/?token=u");
        assert_eq!(target("ws://h:1/?token=", "t"), "ws://h:1/?token=t");

        for t in ["a&b =/", "日本", "%zz", "a+b"] {
            assert_eq!(split_token(&target("ws://h:1/?x=1#f", t)), ("ws://h:1/?x=1".into(), Some(t.into())));
        }
        assert_eq!(split_token("ws://h:1/?token=&x=1"), ("ws://h:1/?x=1".into(), None));
        assert_eq!(split_token("ws://h:1"), ("ws://h:1".into(), None));
    }
}
