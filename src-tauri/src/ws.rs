//! VRCT の WebSocket を購読する。切れたら指数バックオフ (1→30s) で再接続、403 (token 不一致) では止まる。

use std::time::Duration;

use futures_util::StreamExt as _;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error, Message};

use crate::{AppState, ConnState, lock};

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
    let target = with_token(&url, &token);
    // UI / event / ログには token を出さない
    let shown = split_token(&url).0;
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
            Err(Error::Http(resp)) if resp.status() == 403 => {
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

/// VRCT は `?token=` で認証する。URL に既に非空の token があればそれを使い (旧版と同じ)、
/// 無ければ設定の token を URL エンコードして #fragment の前に付ける。
pub fn with_token(url: &str, token: &str) -> String {
    let (stripped, existing) = split_token(url);
    if token.is_empty() || existing.is_some() {
        return url.to_owned();
    }
    let url = stripped.as_str(); // 空の `token=` を除いたもの
    let enc: String = token
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let (base, frag) = url.split_once('#').map_or((url, None), |(b, f)| (b, Some(f)));
    let sep = if base.contains('?') { "&" } else { "?" };
    let frag = frag.map(|f| format!("#{f}")).unwrap_or_default();
    format!("{base}{sep}token={enc}{frag}")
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
    fn token_in_url() {
        assert_eq!(with_token("ws://h:1", ""), "ws://h:1");
        assert_eq!(with_token("ws://h:1", "a&b =/"), "ws://h:1?token=a%26b%20%3D%2F");
        assert_eq!(with_token("ws://h:1/p", "日本"), "ws://h:1/p?token=%E6%97%A5%E6%9C%AC");
        assert_eq!(with_token("ws://h:1/?x=1", "t"), "ws://h:1/?x=1&token=t");
        assert_eq!(with_token("ws://h:1/?x=1#f", "t"), "ws://h:1/?x=1&token=t#f");
        assert_eq!(with_token("ws://h:1#f", "t"), "ws://h:1?token=t#f");
        // 貼り付け URL に token があれば設定の token は付けない。空の token= は無いのと同じ
        assert_eq!(with_token("ws://h:1/?token=u", "t"), "ws://h:1/?token=u");
        assert_eq!(with_token("ws://h:1/?token=", "t"), "ws://h:1/?token=t");

        for t in ["a&b =/", "日本", "%zz"] {
            assert_eq!(split_token(&with_token("ws://h:1/?x=1#f", t)), ("ws://h:1/?x=1#f".into(), Some(t.into())));
        }
        assert_eq!(split_token("ws://h:1/?token=&x=1"), ("ws://h:1/?x=1".into(), None));
        assert_eq!(split_token("ws://h:1"), ("ws://h:1".into(), None));
    }
}
