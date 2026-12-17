# VRCT-TTS

VRChatで、**フレンドの言葉を日本語で聞く**、**自分の返事を好きな声で届ける**ためのWindowsアプリです。VRCTが音声認識と翻訳を行い、VRCT-TTSがその原文や訳文を読み上げます。

**[Windows版をダウンロード（GitHub Releases）](https://github.com/misyaguziya/VRCT-TTS/releases/latest)** · [ユーザーガイド](https://misyaguziya.github.io/VRCT-TTS-Docs/) · [VRCT本体](https://github.com/misyaguziya/VRCT) · [旧版からの移行](docs/guide.md#旧版からの移行)

<img src="docs/images/main-window.png" width="540" alt="メイン画面の設定例。ボイチェンは自分の発話をCABLE Inputへ、読み上げは相手の訳文をヘッドホンへ送る。下部には読み上げログと手入力欄がある。">

メイン画面には2つの「ルート」があります。上の画面は両方をオンにした例です。

| やりたいこと | 使うルート | 音が届く場所 |
| --- | --- | --- |
| 相手の「Can you hear me?」を「聞こえますか？」と聞く | **読み上げ**で、相手の発話の「訳文」を読む | 自分のヘッドホン |
| 自分の「聞こえます」を、ずんだもんの声で返す | **ボイチェン**で、自分の発話の「原文」を読む | 仮想マイクを通じてVRChatの相手へ |

## インストール

Windows 10 / 11（x64）とVRCT本体を用意します。上のダウンロード先で **Assets** を開き、`VRCT-TTS_<バージョン>_x64-setup.exe` を実行してください。VOICEVOXのエンジンは内蔵されており、使いたい声は初回にダウンロードします。

v1.xの設定を引き継ぐ場合は、**初回起動の前に**旧版の `config.json` をコピーしてください。[移行手順と保存先](docs/guide.md#旧版からの移行)

## 初回セットアップ

### 1. VRCTと接続する

VRCT本体でWebSocketサーバーを有効にし、表示された接続URLをコピーします。VRCT-TTSの「VRCT と接続」で **URLを貼り付けて「保存して接続」** を押します。「VRCT と接続中」と表示されたら「次へ」を押します。VRCTをあとで起動する場合は、未接続のまま先に声と出力先を設定できます。

<img src="docs/images/connection.png" width="452" alt="接続フォームの例。URLは ws://127.0.0.1:2231。token欄の下、右端に「保存して接続」ボタンがある。">

既定ポートは `2231` です。ポートを変えた場合や「VRCT に拒否されました」と出た場合は、起動中のVRCTからURLをコピーし直してください。tokenを設定している場合は、それを含むURLをそのまま貼り付けるか、「token」欄に同じ値を入力します。

### 2. 声を選ぶ

「声を選ぶ」で使いたいVOICEVOXの音声モデルを選び、利用規約を確認して「ダウンロードして次へ」を押します。初回の取得にはインターネット接続が必要です。声はあとから「設定 → 声とエンジン」で追加・試聴できます。

### 3. ヘッドホンで訳文を聞く

「出力先」で **「読み上げ」の出力先を自分のヘッドホン** にし、「テスト音を鳴らす」を押します。テスト音が聞こえたらセットアップを完了し、VRCT本体で相手の音声認識と翻訳を有効にします。日本語で聞くには、VRCTの訳先に日本語を選んでください。VRCTに訳文が表示されると、VRCT-TTSの読み上げログにもその文が現れます。

新規インストールでは「読み上げ」はオン、「ボイチェン」はオフです。相手の訳を聞くだけなら、ここまでで準備完了です。

## 自分の声をVRChatに届ける

ボイチェンは、話した言葉を一度文字にして、選んだ声で読み上げる方式です。[VB-CABLE](https://vb-audio.com/Cable/) をインストールした場合、次の向きでつなぎます。

```mermaid
flowchart TB
    accTitle: ボイチェンで音声が届くまで
    accDescr: VRCTが普段のマイクから認識した文章をVRCT-TTSへ渡す。合成した声をCABLE Inputへ送り、VRChatのマイクではCABLE Outputとして受け取る。
    vrct["VRCT<br/>普段のマイク"] -->|認識した文章| tts["VRCT-TTS の出力先<br/>CABLE Input"]
    tts -->|合成した声| chat["VRChat のマイク<br/>CABLE Output"]
    classDef device fill:#e5f2ef,stroke:#48a495,color:#191e1d
    class vrct,tts,chat device
    linkStyle default stroke:#48a495,stroke-width:2px
```

VRCT本体の音声認識には普段のマイクを選びます。VRCT-TTSの「ボイチェン」は出力先を **CABLE Input** にしてオンにし、VRChatのマイクには **CABLE Output** を選んでください。自分でも合成音声を聞くには、「設定 → 出力デバイス」で「ボイチェン」の **モニター** にヘッドホンを指定します。

メイン画面下部の「手入力・試聴の言語」で言語を選び、文章を入力して「話す」を押すと、VRCT に接続していないときもボイチェンの出力先で読み上げます。設定の試聴にも同じ言語を使います。

## 声の種類と利用条件

日本語の標準音声には内蔵のVOICEVOXを使います。日本語以外の標準音声はSupertonic 3（31言語・CPUで動作）です。Supertonic 3を入れていないときや対応していない言語（中国語・タイ語など）はGoogleのオンライン読み上げを使うため、読み上げ対象の文章をGoogleに送信します。Vulkan対応GPUがあれば、speech.cpp v0.19.0 で動く多言語用のQwen3-TTSや日本語用のIrodori-TTSを追加できます。[追加モデル・容量・対応言語](docs/guide.md#追加の音声モデル)

VOICEVOXの声を配信・動画などで使うときは、`VOICEVOX:ずんだもん` のように使ったキャラクター名を表記してください。「設定 → クレジット・規約」で使用中の声の表記を確認できます。[VOICEVOX利用規約](https://voicevox.hiroshiba.jp/term/) · [キャラクター別の規約（アプリが取得するモデルの版）](https://github.com/VOICEVOX/voicevox_vvm/releases/download/0.17.1/TERMS.txt)

## 詳細とサポート

- [ユーザーガイド（VRCT-TTS-Docs）](https://misyaguziya.github.io/VRCT-TTS-Docs/)
- [ルート・読み方辞書・音声モデルの詳細ガイド](docs/guide.md)
- [開発環境とビルド手順](docs/guide.md#開発) · [設計メモ](docs/REWRITE.md) · [speech.cpp の更新手順](docs/speech-runtime.md)
- [不具合報告・要望（GitHub Issues）](https://github.com/misyaguziya/VRCT-TTS/issues)
- [本体のMITライセンス](LICENSE) · [音声エンジンとモデルのライセンス](docs/guide.md#ライセンス)
