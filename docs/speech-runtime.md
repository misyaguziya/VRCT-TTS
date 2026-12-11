# speech.cpp の更新手順（Windows x64 / Vulkan）

1. 更新前の `src-tauri` で `cargo test` を実行し、件数を控える。
2. [最新の正式リリース](https://github.com/nyosegawa/speech.cpp/releases/latest)から Windows x64 Vulkan zip と `SHA256SUMS` を一時フォルダに取得する。アプリデータとは別の場所を使う。
3. PowerShell で `Get-FileHash $zip -Algorithm SHA256` を実行し、配布元の値と照合する。`Expand-Archive $zip $dir` で展開し、DLL の SHA-256 も計算する。サイズは各ファイルの `(Get-Item $path).Length` で取得する。
4. 配布された新旧の `speech.h` で ABI major、利用する関数・コールバックの型、列挙値を比較する。`dumpbin /dependents speech.dll` で追加 DLL の有無を確認する。
5. [speech.rs](../src-tauri/src/speech.rs) の `speech_version!`、`ZIP`、`DLL_SIZE`、`DLL_SHA256` を更新する。設定画面の容量と speech.cpp のライセンス URL はここから決まる。
6. 上流のタグで `git ls-tree <tag> ggml` を確認し、必要なら `LICENSES` の ggml リンクを更新する。タグとサブモジュールの両 LICENSE を [licenses](../src-tauri/licenses/) の本文と照合する。
7. `$env:VRCT_TTS_SPEECH_ZIP` に新 zip の絶対パスを指定し、`src-tauri` で `cargo test extracts_dll_from_release_zip -- --ignored` を実行する。
8. 同じディレクトリで `cargo test` を実行する。リポジトリ直下で `npm ci` と `npm run build` を実行してから、`src-tauri` で `cargo build --release` を確認する。
9. [ベンチマーク](../src-tauri/src/speech/benchmark.rs)には、`QWEN`、`IRODORI`、`IRODORI_V5` の URL から一時フォルダに取得し SHA-256 を照合した GGUF を使う。
10. `VRCT_TTS_BENCH_DIR` にそのフォルダ、`VRCT_TTS_BENCH_DLL` に DLL の絶対パスを環境変数で指定する。`src-tauri` で `cargo test --lib model_ids_match_loaded_gguf -- --ignored` を実行する。3つの保存用モデル ID を復元してアプリと同じパスから順にロードし、C API が返す GGUF の名前、アーキテクチャ、レイアウト番号を確認する。Vulkan GPU が必要。
    ベンチでは `VRCT_TTS_BENCH_MODEL` に `qwen`、`irodori` (v4.1)、`irodori-v5` のいずれかを指定する。旧版を比較するときは `VRCT_TTS_BENCH_SHA256` に検証済みの旧 DLL のハッシュを指定する。
11. `src-tauri` で `cargo test --lib benchmark_japanese_synthesis -- --ignored --nocapture` を各版・モデルごとに実行する。初回ロード、ウォームアップ込みの準備時間、日本語6文の合成時間の中央値、合成秒数合計 ÷ 出力秒数合計（RTF）を記録する。
12. 同時にタスクマネージャー等でテストプロセスの専用 GPU メモリを測る。`VRCT_TTS_BENCH_OUTPUT` に出力先を指定すると後処理済みのモノラル float32 little-endian PCM を保存する。ファイル名のサンプルレートで再生するか ASR で文を照合する。

## Irodori の選択

新しく Irodori を選ぶときは v5 Small MF を先頭に表示する。既存ルートの `irodori-mf` は v4.1 のまま使える。どちらも日本語専用で、声質お任せと同意を得た参照 WAV を選べる。v5 Small MF は `instructions` で話し方を指定できる。`voice_caption` は学習対象外で、指定すると上流が拒否する。[v5 GGUF モデルカード](https://huggingface.co/sakasegawa/Irodori-TTS-v5-Small-MF-GGUF/blob/6b7f6db8ff613a2c176af66abca74abef3164246/README.md)

## Windows インストーラー

VOICEVOX と Supertonic 3 が共有する ONNX Runtime は MSVCP140、VCRUNTIME140、VCRUNTIME140_1 を読み込む。NSIS のビルド時に Visual Studio の x64 Redist ディレクトリからこの3 DLL を取り込み、インストール時にアプリの exe と同じディレクトリへ展開する。再検証時はシステム全体の VC++ 再頒布パッケージのない Windows Sandbox にインストールし、設定画面でモデルを取得して読み上げる。
