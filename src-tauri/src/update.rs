//! アプリの更新 (VRCT の update.rs と同じ流れ)。GitHub Releases の最新版を見て、
//! 新しければ `*-setup.exe` を DL し、GitHub がアセットに付ける SHA-256 (`digest`) で検証してから NSIS インストーラーを起動する
use crate::error::AppError;
use crate::models::{self, Asset};
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;
use tauri::AppHandle;

const LATEST: &str = "https://api.github.com/repos/misyaguziya/VRCT-TTS/releases/latest";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// "sha256:<hex>"。古いアセットには無い
    digest: Option<String>,
}

#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    url: String,
}

/// "v2.1.0" → [2, 1, 0]。数字以外を含む版 (プレリリース等) は None = 更新の対象にしない
fn parse(v: &str) -> Option<Vec<u64>> {
    v.trim_start_matches('v').split('.').map(|n| n.parse().ok()).collect()
}

fn is_newer(tag: &str, current: &str) -> bool {
    matches!((parse(tag), parse(current)), (Some(t), Some(c)) if t > c)
}

/// 今より新しいリリース。最新なら None
async fn newer(client: &reqwest::Client) -> anyhow::Result<Option<Release>> {
    let r: Release = serde_json::from_slice(&client.get(LATEST).send().await?.error_for_status()?.bytes().await?)?;
    Ok(is_newer(&r.tag_name, env!("CARGO_PKG_VERSION")).then_some(r))
}

/// 新しい版があれば `{ version, url (リリースページ) }`、最新なら null
#[tauri::command]
pub async fn check_update() -> Result<Option<UpdateInfo>, AppError> {
    let r = newer(&models::client().map_err(anyhow::Error::from)?).await?;
    Ok(r.map(|r| UpdateInfo { version: r.tag_name.trim_start_matches('v').to_owned(), url: r.html_url }))
}

/// インストーラーを DL (進み具合は `download_progress`)・検証して起動し、アプリを終える。
/// インストーラーは passive (/P) で入れ替えて再起動 (/R) する (tauri-plugin-updater と同じ引数)
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), AppError> {
    Ok(install(&app).await?)
}

async fn install(app: &AppHandle) -> anyhow::Result<()> {
    let client = models::client()?;
    let Some(r) = newer(&client).await? else {
        return Ok(());
    };
    let a = r.assets.iter().find(|a| a.name.ends_with("-setup.exe")).context("no installer in the latest release")?;
    // 検証できないものは入れない
    let Some(sha256) = a.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) else {
        bail!("{}: no sha256 digest", a.name);
    };
    let dest = std::env::temp_dir().join("vrct-tts-update").join(&a.name);
    std::fs::create_dir_all(dest.parent().unwrap())?;
    let asset = Asset { url: &a.browser_download_url, size: a.size, sha256 };
    models::fetch(app, &client, &asset, &dest, &AtomicBool::new(false)).await?;
    std::process::Command::new(&dest).args(["/P", "/R", "/UPDATE"]).spawn().with_context(|| format!("start {}", a.name))?;
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("v2.1.0", "2.0.0"));
        assert!(is_newer("v2.0.10", "2.0.9"));
        assert!(!is_newer("v2.0.0", "2.0.0"));
        assert!(!is_newer("v1.3.0", "2.0.0"));
        assert!(!is_newer("v2.1.0-beta.1", "2.0.0"));
    }
}
