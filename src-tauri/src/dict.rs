//! 読み方辞書 (`user_dict.json`、アプリデータフォルダ)。voicevox_core の UserDict に変換して Open JTalk に適用する。
//! 検証 (読みはカタカナのみ・アクセント位置はモーラ数以内 等) は core に任せ、そのエラー文をそのまま UI に出す。

use std::path::Path;

use anyhow::anyhow;
use serde::{Deserialize, Serialize};
use voicevox_core::blocking::UserDict;
use voicevox_core::{UserDictWord, UserDictWordPriority, UserDictWordType};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Word {
    /// 表記
    pub surface: String,
    /// 読み (カタカナ)
    pub pronunciation: String,
    /// アクセント核の位置 (0 = 平板)
    pub accent_type: usize,
    /// 0..=10 (VOICEVOX の既定は 5)
    pub priority: u8,
}

impl Word {
    pub fn to_core(&self) -> anyhow::Result<UserDictWord> {
        let surface = self.surface.trim();
        // 改行などは MeCab の辞書 (1行1語の CSV) を壊すので弾く (ASCII の "," は core が全角にする)
        if surface.is_empty() || surface.chars().any(char::is_control) {
            return Err(anyhow!("invalid surface: {:?}", self.surface));
        }
        let priority = UserDictWordPriority::new(self.priority)?;
        // ponytail: 品詞は固有名詞固定 (VOICEVOX エディタの既定)。動詞・形容詞の登録が要るなら UI に品詞を足す。
        Ok(UserDictWord::builder()
            .word_type(UserDictWordType::ProperNoun)
            .priority(priority)
            .build(surface, self.pronunciation.trim().to_owned(), self.accent_type)?)
    }
}

pub fn user_dict(words: &[Word]) -> anyhow::Result<UserDict> {
    let dict = UserDict::new();
    for w in words {
        dict.add_word(w.to_core()?)?;
    }
    Ok(dict)
}

/// 無ければ空。壊れていたら `.bak` に退避して空。読めない・退避できないときは Err (呼び出し側は保存しないこと)。
pub fn load(path: &Path) -> anyhow::Result<Vec<Word>> {
    match std::fs::read_to_string(path) {
        Ok(s) => match serde_json::from_str(&s) {
            Ok(words) => Ok(words),
            Err(e) => crate::config::back_up(path, &e).map(|()| vec![]),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(anyhow!("{} read error: {e}", path.display())),
    }
}

pub fn save(path: &Path, words: &[Word]) -> anyhow::Result<()> {
    crate::config::write_atomic(path, serde_json::to_string_pretty(words)?.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(surface: &str, pronunciation: &str, accent_type: usize) -> Word {
        Word { surface: surface.into(), pronunciation: pronunciation.into(), accent_type, priority: 5 }
    }

    #[test]
    fn json_roundtrip_and_validation() {
        let dir = std::env::temp_dir().join(format!("vrct-tts-dict-{}", std::process::id()));
        let path = dir.join("user_dict.json");
        assert_eq!(load(&path).unwrap(), vec![], "無ければ空");

        let words = vec![word("VRCT", "ブイアールシーティー", 6), word("ずんだ", "ズンダ", 0)];
        save(&path, &words).unwrap();
        assert_eq!(load(&path).unwrap(), words);
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v[0]["accentType"], 6);
        assert_eq!(user_dict(&words).unwrap().with_words(|w| w.len()), 2);

        // core の検証: カタカナ以外の読み / モーラ数を超えるアクセント / 優先度 > 10、自前の検証: 空・改行入りの表記
        assert!(word("a", "えー", 0).to_core().is_err());
        assert!(word("a", "エー", 3).to_core().is_err());
        assert!(Word { priority: 11, ..word("a", "エー", 0) }.to_core().is_err());
        assert!(word(" ", "エー", 0).to_core().is_err());
        assert!(word("a\nb", "エー", 0).to_core().is_err());

        // 壊れたファイルは退避して空
        std::fs::write(&path, "[{").unwrap();
        assert_eq!(load(&path).unwrap(), vec![]);
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
