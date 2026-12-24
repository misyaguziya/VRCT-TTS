//! 初回ダウンロード: onnxruntime / open_jtalk 辞書 / VVM を GitHub Releases の固定 URL から取り、SHA-256 で検証する。
//! 版と配置は voicevox_core 0.17.1 の公式ダウンローダ (crates/downloader) と同じ:
//! `<dir>/onnxruntime/lib/*.dll`, `<dir>/dict/open_jtalk_dic_utf_8-1.11/`, `<dir>/models/{README,TERMS}.txt, vvms/*.vvm`。
//! 公式ダウンローダの exe は TTY 前提で GitHub API (未認証 60回/時) を使うので使わない。

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context as _, bail, ensure};
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use tauri::{AppHandle, Emitter};

use crate::error::{Code, Coded, coded};
use crate::lock;
use crate::tts::{Character, Style, VoiceModel};

pub(crate) struct Asset<'a> {
    pub url: &'a str,
    pub size: u64,
    pub sha256: &'a str,
}

const ORT: Asset<'static> = Asset {
    url: "https://github.com/VOICEVOX/onnxruntime-builder/releases/download/voicevox_onnxruntime-1.17.3/voicevox_onnxruntime-win-x64-1.17.3.tgz",
    size: 4_650_448,
    sha256: "32b07e7c6c59030434b54eb0255912510942faf193c7a14e0e1a168db5796265",
};
const DICT: Asset<'static> = Asset {
    url: "https://github.com/r9y9/open_jtalk/releases/download/v1.11.1/open_jtalk_dic_utf_8-1.11.tar.gz",
    size: 23_646_843,
    sha256: "fe6ba0e43542cef98339abdffd903e062008ea170b04e7e2a35da805902f382a",
};
const README: Asset<'static> = Asset {
    url: "https://github.com/VOICEVOX/voicevox_vvm/releases/download/0.17.1/README.txt",
    size: 27_621,
    sha256: "5f22fc4a915a3fa07eff3422bfc36ee4ecdd7cdc8aa34b4970c4b9cf8c109354",
};
const TERMS: Asset<'static> = Asset {
    url: "https://github.com/VOICEVOX/voicevox_vvm/releases/download/0.17.1/TERMS.txt",
    size: 15_990,
    sha256: "9c0caf98b31ef82e3686e8fca39d53c85965059d2206be3c83efc3751d32c83a",
};
const VVM_BASE: &str = "https://github.com/VOICEVOX/voicevox_vvm/releases/download/0.17.1/";

/// トーク用 VVM (s0=ソング, n0=Nemo は対象外)。(ファイル名, バイト数, SHA-256)
/// ponytail: 版固定の定数表。voicevox_vvm を上げるときは
/// `gh api repos/VOICEVOX/voicevox_vvm/releases/tags/<版> -q '.assets[]|"\(.name) \(.size) \(.digest)"'` で作り直す
/// (ORT/DICT は Releases に digest が無いので DL して sha256sum)。
const VVMS: &[(&str, u64, &str)] = &[
    ("0.vvm", 59308488, "ecd35374d4182cd883cba5040376f7f888cc6ba248b1c2f4cea07cdb34bb1318"),
    ("1.vvm", 60571189, "e16ffb6fc3e13e1be4ebc3831cc39df019cbac96b28bbed7653a4bb51c4d7d5d"),
    ("2.vvm", 59308683, "2eb9a67e3bce09a7f209eb21a56926fa94476352b6ce874c9acd8f465871a4f4"),
    ("3.vvm", 63346737, "54aeea4aa51c56e87acc1d406fafc2bd980414c36ebceae0830340b83791d3d7"),
    ("4.vvm", 59304904, "716d2900f6b93ba22119af0e236c32fdbf6fea81c519b5d4830afcb2db349522"),
    ("5.vvm", 57611312, "67451cdbc3e473dba4d09c878903a656be9e7030cb5901155e5a51634ed8b318"),
    ("6.vvm", 59304854, "975d29f225cf605b0e75a0bb66f3f952821b16bbfa49a3a9b96a7688bf21abbe"),
    ("7.vvm", 58326212, "d8e3bc97610805901fb7647226a233fe15056f30d1f91d270895c60198625569"),
    ("8.vvm", 59304782, "0625c497f1f22be87d03281676c0292d834e262338e70ccaf83af7f34aa83b99"),
    ("9.vvm", 58328935, "3dca586c0aa553772419bdc090045f9ea73bd9ed82b88b7dd5737bdd6eddee29"),
    ("10.vvm", 58327087, "dea2104b05391fdc37d8c27b4104569d5bff3a52bcb9e4077bb2b1f951c7524a"),
    ("11.vvm", 61687324, "3fb0c0f12ec37fda568020509d6e63a0a6b5d6edf3c2330508c6bf4e3eeb8b82"),
    ("12.vvm", 59305189, "894464a6cbf59bdf930b8406097f44d2f25bb762db5bc71c9e9c31e1f904c715"),
    ("13.vvm", 61686018, "df381d94df92992c4170017d2f1ca386f7a5c3cb559e1bd0578f899910529e29"),
    ("14.vvm", 66281498, "63cbabeb29ee9a4837a2462c77fc5cecd380abb5bdbcda4c40b3c34f8f2f9d38"),
    ("15.vvm", 67265793, "c29b0c0f8e332fcedc2a5de4b4426feb75fc9f587c314da99af8dbc964287221"),
    ("16.vvm", 59303880, "545a2365dbb3f457d2ee9e24b45313968aa4c8351d513f3a79d9922a17569cab"),
    ("17.vvm", 59304258, "eb96b6c71fa80f905a86ec7f221f10fbf31f84c0675f919a25d198d8561e3f9a"),
    ("18.vvm", 62519486, "33e5177ebbe1ec5829769c1017f1294641dbf22c43cd2af4896ae0738a14ed13"),
    ("19.vvm", 60021787, "b9e1c5ddd5b418a6f1d6377d7d00df32c682b580ac9d326675ba4e0b7bb4fc3d"),
    ("20.vvm", 60535324, "fcfa6438d71df86c2013a8f285224fb96b632c4f07486d9855474f3df9a50a09"),
    ("21.vvm", 63195138, "f6b937e953409a65f3d7609335a4dfd19fdd9458be27d988bdd8296034adfaf6"),
    ("22.vvm", 63409684, "1c580f93caaa89f517d2431ee82519eab39c389d1bfb8791035f5c5af71eb17d"),
    ("23.vvm", 60022581, "4e09d14a73e5c3e6ec237cf37aae1ce44464e0d4b8a36e7580cb7b475f494dda"),
    ("24.vvm", 60024319, "3e62f5ce0ac345ed74c0e3bc9051cd99baaed37389e33f64195c9e0e49f34594"),
    ("25.vvm", 60022590, "735e9d62928d3528a31d194d495b860ac2ec20aa978630311b29dc6be0d2de6a"),
];

/// voicevox_onnxruntime-1.17.3 のリリースノート (`pre[data-voicevox-onnxruntime-terms]`) の本文。
/// DL 後は `<dir>/onnxruntime/TERMS.txt` にも同じものがある。
pub const ORT_TERMS: &str = "# VOICEVOX ONNX Runtime 利用規約

## 許諾内容

1. 商用・非商用問わず利用することができます
2. アプリケーションに組み込んで再配布することができます
3. 作成された音声を利用する際は、各音声ライブラリの規約に従ってください
4. 作成された音声の利用を他者に許諾する際は、当該他者に対し本許諾内容の 3 及び 4 の遵守を義務付けてください

## 禁止事項

- 逆コンパイル・リバースエンジニアリング及びこれらの方法の公開すること
- 製作者または第三者に不利益をもたらす行為
- 公序良俗に反する行為

## 免責事項

本ソフトウェアにより生じた損害・不利益について、製作者は一切の責任を負いません。

## その他

ご利用の際は VOICEVOX を利用したことがわかるクレジット表記が必要です。
";

pub fn ort_dll(dir: &Path) -> PathBuf {
    dir.join("onnxruntime/lib").join(voicevox_core::blocking::Onnxruntime::LIB_RECOMMENDED_VERSIONED_FILENAME)
}

pub fn dict_dir(dir: &Path) -> PathBuf {
    dir.join("dict/open_jtalk_dic_utf_8-1.11")
}

pub fn vvm_dir(dir: &Path) -> PathBuf {
    dir.join("models/vvms")
}

fn installed_vvms(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(vvm_dir(dir)) else { return vec![] };
    let mut v: Vec<String> =
        rd.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.ends_with(".vvm")).collect();
    v.sort();
    v
}

/// キャラ名 → 規約で指定されたクレジット表記。TERMS.txt の `## <キャラ名>` 節にある最初の「VOICEVOX:…」を使う。
/// TERMS.txt が無い (DL 前など) ときは既知の例外表、それ以外は「VOICEVOX:<キャラ名>」。
pub fn credit(name: &str, terms: &str) -> String {
    let from_terms = terms
        .split("\n## ")
        .find(|sec| sec.lines().next().map(str::trim) == Some(name))
        .and_then(|sec| sec.split_once("「VOICEVOX:"))
        .and_then(|(_, rest)| rest.split_once('」'))
        .map(|(c, _)| format!("VOICEVOX:{c}"));
    // ponytail: voicevox_vvm 0.17.1 の TERMS.txt で名前と表記が違うキャラだけの写し。
    // VVM の版を上げたら TERMS.txt の「VOICEVOX:…」を grep して差分を足す。
    let fallback = || match name {
        "もち子さん" => "VOICEVOX:もち子(cv 明日葉よもぎ)".to_owned(),
        "Voidoll" => "VOICEVOX:Voidoll(CV:丹下桜)".to_owned(),
        "ユーレイちゃん" => "VOICEVOX:ユーレイちゃん(CV:神崎零)".to_owned(),
        "里石ユカ" => "VOICEVOX:里石ユカ（つぼみ）".to_owned(),
        _ => format!("VOICEVOX:{name}"),
    };
    from_terms.unwrap_or_else(fallback)
}

/// onnxruntime・辞書・VVM 1つ以上が揃っているか
pub fn is_installed(dir: &Path) -> bool {
    ort_dll(dir).is_file() && dict_dir(dir).is_dir() && !installed_vvms(dir).is_empty()
}

#[derive(Serialize, Clone)]
pub struct Terms {
    models: String,
    onnxruntime: String,
}

pub async fn terms(dir: &Path) -> anyhow::Result<Terms> {
    Ok(Terms { models: text_asset(&dir.join("models/TERMS.txt"), &TERMS).await?, onnxruntime: ORT_TERMS.into() })
}

/// README.txt / TERMS.txt: DL 済みならそれを、無ければ取ってくる (保存は download で行う)
async fn text_asset(local: &Path, asset: &Asset<'_>) -> anyhow::Result<String> {
    if let Ok(s) = std::fs::read_to_string(local) {
        return Ok(s);
    }
    let bytes = client()?.get(asset.url).send().await?.error_for_status()?.bytes().await?;
    verify(&bytes, asset.sha256)?;
    Ok(String::from_utf8(bytes.to_vec())?)
}

/// README.txt のトーク表 (`| 0.vvm | 四国めたん | ノーマル | 2 |`) を VVM ごとのキャラ一覧にする
fn parse_readme(readme: &str) -> Vec<(String, Vec<Character>)> {
    let mut out: Vec<(String, Vec<Character>)> = Vec::new();
    let talk = readme.split("\n## トーク").nth(1).unwrap_or("");
    let talk = talk.split("\n## ").next().unwrap_or("");
    for line in talk.lines() {
        let cols: Vec<&str> = line.trim().trim_matches('|').split('|').map(str::trim).collect();
        let [vvm, chara, style, id] = cols[..] else { continue };
        let (Some(_), Ok(id)) = (vvm.strip_suffix(".vvm"), id.parse::<u32>()) else { continue };
        if out.last().is_none_or(|(v, _)| v != vvm) {
            out.push((vvm.to_owned(), vec![]));
        }
        let charas = &mut out.last_mut().expect("pushed above").1;
        if charas.last().is_none_or(|c| c.name != chara) {
            charas.push(Character { name: chara.to_owned(), styles: vec![] });
        }
        charas.last_mut().expect("pushed above").styles.push(Style { id, name: style.to_owned() });
    }
    out
}

static CATALOG: Mutex<Vec<(String, Vec<Character>)>> = Mutex::new(Vec::new());

/// トーク用 VVM 全部 (未インストール含む)。`loaded` は読み込み済みモデル (キャラ情報はこちらを優先)。
/// README が取れない (オフライン等) ときは読み込み済みだけ返す。
pub async fn list(dir: &Path, loaded: Vec<VoiceModel>) -> Vec<VoiceModel> {
    if lock(&CATALOG).is_empty() {
        match text_asset(&dir.join("models/README.txt"), &README).await {
            Ok(s) => *lock(&CATALOG) = parse_readme(&s),
            Err(e) => eprintln!("voicevox_vvm README: {e:#}"),
        }
    }
    let catalog = lock(&CATALOG).clone();
    let installed = installed_vvms(dir);
    let mut out: Vec<VoiceModel> = catalog
        .into_iter()
        .filter_map(|(vvm, characters)| {
            let size = VVMS.iter().find(|(n, ..)| *n == vvm)?.1;
            Some(match loaded.iter().find(|m| m.vvm == vvm) {
                Some(m) => VoiceModel { size_bytes: Some(size), ..m.clone() },
                None => VoiceModel { installed: installed.contains(&vvm), size_bytes: Some(size), characters, vvm },
            })
        })
        .collect();
    let extra: Vec<VoiceModel> = loaded.into_iter().filter(|m| !out.iter().any(|o| o.vvm == m.vvm)).collect();
    out.extend(extra);
    out
}

#[derive(Serialize, Clone)]
struct Progress<'a> {
    file: &'a str,
    done: u64,
    total: u64,
}

/// 足りないもの (onnxruntime / 辞書 / README・TERMS / 指定 VVM) だけ DL する。
/// 各ファイルは `.part` に書いて検証後に rename。失敗時は中途ファイルを消す。
pub async fn download(app: &AppHandle, dir: &Path, vvms: &[String]) -> anyhow::Result<()> {
    download_all(app, dir, vvms).await.map_err(network_code)
}

/// 通信の失敗 (接続できない・時間切れ・送信の失敗・受信の途中切断。本体の読み取りの失敗は reqwest 0.13.5 では `is_decode`) なら `Code::DownloadNetwork` を付ける。すでにコードがあるエラー (照合の失敗・中断)
/// と、通信以外 (保存先に書けない・容量不足・HTTP の状態) はそのまま。元の英語の原文は message (`{e:#}` の全文) に残り、UI では title に出る
fn network_code(e: anyhow::Error) -> anyhow::Error {
    if e.chain().any(|c| c.downcast_ref::<Coded>().is_some()) {
        return e;
    }
    let network = e.chain().any(|c| c.downcast_ref::<reqwest::Error>().is_some_and(|r| r.is_connect() || r.is_timeout() || r.is_request() || r.is_body() || r.is_decode()));
    if network { coded(Code::DownloadNetwork, format!("{e:#}")).into() } else { e }
}

async fn download_all(app: &AppHandle, dir: &Path, vvms: &[String]) -> anyhow::Result<()> {
    let wanted: Vec<&(&str, u64, &str)> = vvms
        .iter()
        .map(|v| VVMS.iter().find(|(n, ..)| n == v).with_context(|| format!("unknown vvm {v}")))
        .collect::<anyhow::Result<_>>()?;
    let client = client()?;
    let never = AtomicBool::new(false);
    std::fs::create_dir_all(vvm_dir(dir))?;
    ensure_ort(app, &client, dir, &never).await.context("onnxruntime")?;
    if !dict_dir(dir).is_dir() {
        fetch_archive(app, &client, &DICT, &dir.join("dict"), false, &never).await.context("open_jtalk dict")?;
    }
    for (asset, name) in [(&README, "README.txt"), (&TERMS, "TERMS.txt")] {
        let dest = dir.join("models").join(name);
        if !dest.is_file() {
            fetch(app, &client, asset, &dest, &never).await.with_context(|| name.to_owned())?;
        }
    }
    for (name, size, sha256) in wanted {
        let dest = vvm_dir(dir).join(name);
        if !dest.is_file() {
            let url = format!("{VVM_BASE}{name}");
            let asset = Asset { url: &url, size: *size, sha256 };
            fetch(app, &client, &asset, &dest, &never).await.with_context(|| name.to_string())?;
        }
    }
    Ok(())
}

/// onnxruntime が無ければ DL する (VOICEVOX と Supertonic 3 で共有)
pub(crate) async fn ensure_ort(app: &AppHandle, client: &reqwest::Client, dir: &Path, cancel: &AtomicBool) -> anyhow::Result<()> {
    if !ort_dll(dir).is_file() {
        fetch_archive(app, client, &ORT, &dir.join("onnxruntime"), true, cancel).await?;
    }
    Ok(())
}

pub(crate) fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("vrct-tts")
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
}

pub(crate) fn verify(bytes: &[u8], sha256: &str) -> anyhow::Result<()> {
    let got: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    ensure!(got == sha256, coded(Code::Checksum, format!("sha256 mismatch (expected {sha256}, got {got})")));
    Ok(())
}

/// `asset` を `dest` へ。SHA-256 が合ったときだけ rename する。`cancel` が立ったら中断して中途ファイルを消す。
pub(crate) async fn fetch(
    app: &AppHandle,
    client: &reqwest::Client,
    asset: &Asset<'_>,
    dest: &Path,
    cancel: &AtomicBool,
) -> anyhow::Result<()> {
    let part = dest.with_extension("part");
    let r = fetch_inner(app, client, asset, &part, cancel).await.and_then(|()| Ok(std::fs::rename(&part, dest)?));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

pub(crate) async fn fetch_inner(
    app: &AppHandle,
    client: &reqwest::Client,
    asset: &Asset<'_>,
    part: &Path,
    cancel: &AtomicBool,
) -> anyhow::Result<()> {
    let file = asset.url.rsplit('/').next().unwrap_or(asset.url);
    let mut resp = client.get(asset.url).send().await?.error_for_status()?;
    let mut out = std::io::BufWriter::new(std::fs::File::create(part)?);
    let mut hasher = Sha256::new();
    let (mut done, mut reported) = (0u64, 0u64);
    let emit = |done| app.emit("download_progress", Progress { file, done, total: asset.size });
    let _ = emit(0);
    while let Some(chunk) = resp.chunk().await? {
        if cancel.load(Ordering::Relaxed) {
            bail!(coded(Code::Cancelled, format!("{file}: cancelled")));
        }
        done += chunk.len() as u64;
        if done > asset.size {
            bail!("{file}: larger than expected {} bytes", asset.size);
        }
        hasher.update(&chunk);
        out.write_all(&chunk)?;
        if done - reported >= 512 * 1024 {
            reported = done;
            let _ = emit(done);
        }
    }
    out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    let _ = emit(done);
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    ensure!(done == asset.size && got == asset.sha256, coded(Code::Checksum, format!("{file}: size/sha256 mismatch ({done} bytes, {got})")));
    Ok(())
}

/// tgz を DL・検証し、`<dest>.part/` に展開してから `dest` へ rename。
/// `strip_first`: アーカイブ直下の1ディレクトリを剥がす (onnxruntime)。
async fn fetch_archive(
    app: &AppHandle,
    client: &reqwest::Client,
    asset: &Asset<'_>,
    dest: &Path,
    strip_first: bool,
    cancel: &AtomicBool,
) -> anyhow::Result<()> {
    let tgz = dest.with_extension("tgz.part");
    let staging = dest.with_extension("part");
    let r = async {
        fetch_inner(app, client, asset, &tgz, cancel).await?;
        let (tgz, staging, dest) = (tgz.clone(), staging.clone(), dest.to_owned());
        tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
            let _ = std::fs::remove_dir_all(&staging);
            // unpack は `..` や絶対パスのエントリを展開先の外に書かない
            tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(&tgz)?)).unpack(&staging)?;
            let src = if strip_first {
                let mut dirs = std::fs::read_dir(&staging)?.filter_map(Result::ok).map(|e| e.path());
                match (dirs.next(), dirs.next()) {
                    (Some(d), None) if d.is_dir() => d,
                    _ => bail!("unexpected archive layout"),
                }
            } else {
                staging.clone()
            };
            let _ = std::fs::remove_dir_all(&dest);
            std::fs::rename(&src, &dest)?;
            Ok(())
        })
        .await?
    }
    .await;
    let _ = std::fs::remove_file(&tgz);
    let _ = std::fs::remove_dir_all(&staging);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;

    #[test]
    fn parses_readme_talk_table() {
        let readme = "x\n## トーク\n\n| VVMファイル名 | 話者名 | スタイル名 | スタイルID |\n|---|---|---|---|\n\
            | 0.vvm | 四国めたん | ノーマル | 2 |\n| 0.vvm | 四国めたん | あまあま | 0 |\n| 0.vvm | ずんだもん | ノーマル | 3 |\n\
            | 1.vvm | 冥鳴ひまり | ノーマル | 14 |\n\n## ソング\n\n| s0.vvm | 四国めたん | ノーマル | 3002 |\n";
        let c = parse_readme(readme);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].0, "0.vvm");
        assert_eq!(c[0].1.len(), 2);
        assert_eq!(c[0].1[0].styles.iter().map(|s| s.id).collect::<Vec<_>>(), vec![2, 0]);
        assert_eq!(c[1].1[0].name, "冥鳴ひまり");
        assert!(verify(b"abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").is_ok());
        assert!(verify(b"abd", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").is_err());
    }

    #[test]
    fn network_failure_gets_download_network_code() {
        // 127.0.0.1:1 は接続を拒否される (外には出ない。システムのプロキシも通さない)
        let client = reqwest::Client::builder().no_proxy().https_only(true).build().unwrap();
        let err = tauri::async_runtime::block_on(async { client.get("https://127.0.0.1:1/0.vvm").send().await }).unwrap_err();
        let e = AppError::from(network_code(anyhow::Error::new(err).context("0.vvm")));
        assert_eq!(e.code, Code::DownloadNetwork);
        assert!(e.message.starts_with("0.vvm: "), "{}", e.message); // 元の英語の原文 (context つき) が message に残る
        // 通信以外 (保存先に書けない・容量不足など) と、すでにコードがあるエラーは変えない
        assert_eq!(AppError::from(network_code(anyhow::anyhow!("disk full"))).code, Code::Unknown);
        assert_eq!(AppError::from(network_code(coded(Code::Checksum, "x").into())).code, Code::Checksum);
    }

    #[test]
    fn mid_body_disconnect_gets_download_network_code() {
        use std::io::{Read as _, Write as _};
        // 127.0.0.1 の空きポートで、Content-Length を大きく宣言して本体の一部だけ送って閉じる (外のネットワークは使わない。https_only は付けず http で)
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf); // リクエストを読み捨てる
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\nConnection: close\r\n\r\nabc").unwrap();
            // sock を drop して接続を閉じる (本体は 3 バイトしか届かない)
        });
        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
        let err = tauri::async_runtime::block_on(async {
            let mut resp = client.get(format!("http://127.0.0.1:{port}/0.vvm")).send().await?;
            while resp.chunk().await?.is_some() {}
            Ok::<(), reqwest::Error>(())
        })
        .unwrap_err();
        server.join().unwrap();
        let e = AppError::from(network_code(anyhow::Error::new(err).context("0.vvm")));
        assert_eq!(e.code, Code::DownloadNetwork, "{}", e.message);
    }

    #[test]
    fn credit_notation() {
        let terms = "# 規約\n\n## ずんだもん\n\n「VOICEVOX:ずんだもん」とクレジットを記載すれば\n\n\
            ## もち子さん\n\n個人が…\n「VOICEVOX:もち子(cv 明日葉よもぎ)」とクレジットを記載すれば、\n";
        assert_eq!(credit("もち子さん", terms), "VOICEVOX:もち子(cv 明日葉よもぎ)");
        assert_eq!(credit("ずんだもん", terms), "VOICEVOX:ずんだもん");
        // TERMS に節が無い / TERMS が無い
        assert_eq!(credit("四国めたん", terms), "VOICEVOX:四国めたん");
        assert_eq!(credit("Voidoll", ""), "VOICEVOX:Voidoll(CV:丹下桜)");
    }
}
