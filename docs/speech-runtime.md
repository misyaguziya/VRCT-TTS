# speech.cpp の更新手順（Windows x64 / Vulkan）

現在の Windows x64 Vulkan 版は speech.cpp v0.20.0（C API 4.8）。公開 ZIP は 21,198,547 バイトで、設定画面に約 21 MB と表示する。

1. 更新前の `src-tauri` で `cargo test` を実行し、件数を控える。
2. [最新の正式リリース](https://github.com/nyosegawa/speech.cpp/releases/latest)から Windows x64 Vulkan zip と `SHA256SUMS` を一時フォルダに取得する。アプリデータとは別の場所を使う。
3. PowerShell で `Get-FileHash $zip -Algorithm SHA256` を実行し、配布元の値と照合する。`Expand-Archive $zip $dir` で展開し、speech.dll と全 ggml DLL の SHA-256 も計算する。サイズは各ファイルの `(Get-Item $path).Length` で取得する。
4. 配布された新旧の `speech.h` で ABI major、利用する関数・コールバックの型、列挙値を比較する。`dumpbin /dependents speech.dll` で追加 DLL の有無を確認する。
5. [speech.rs](../src-tauri/src/speech.rs) の `speech_version!`、`ZIP`、`RUNTIME_DLLS` を更新する。設定画面の容量と speech.cpp のライセンス URL はここから決まる。アプリが実際に作った前の `runtime-<版>` は、`KNOWN_OLD_RUNTIMES` に根拠 (どの版のアプリが作ったか) とともに足す (足さないと掃除されない。作っていない版は足さない)。
6. 上流のタグで `git ls-tree <tag> ggml` を確認し、必要なら `LICENSES` の ggml リンクを更新する。タグとサブモジュールの両 LICENSE を [licenses](../src-tauri/licenses/) の本文と照合する。
7. `$env:VRCT_TTS_SPEECH_ZIP` に新 zip、`$env:VRCT_TTS_TEST_RUNTIME_DIR` に専用の検証用展開ディレクトリの絶対パスを指定し、`src-tauri` で `cargo test extracts_dll_from_release_zip -- --ignored --nocapture` を実行する。
8. 同じディレクトリで `cargo test` を実行する。リポジトリ直下で `npm ci` と `npm run build` を実行して、続いて `npm run tauri build` を確認する。
9. [ベンチマーク](../src-tauri/src/speech/benchmark.rs)には、`QWEN`、`IRODORI`、`IRODORI_V5` の URL から一時フォルダに取得し SHA-256 を照合した GGUF を使う。
10. `VRCT_TTS_BENCH_DIR` にそのフォルダ、`VRCT_TTS_BENCH_DLL` に DLL の絶対パスを環境変数で指定する。`src-tauri` で `cargo test --lib model_ids_match_loaded_gguf -- --ignored` を実行する。3つの保存用モデル ID を復元してアプリと同じパスから順にロードし、C API が返す GGUF の名前、アーキテクチャ、レイアウト番号を確認する。Vulkan GPU が必要。
    ベンチでは `VRCT_TTS_BENCH_MODEL` に `qwen`、`irodori` (v4.1)、`irodori-v5` のいずれかを指定する。旧版を比較するときは `VRCT_TTS_BENCH_SHA256` に検証済みの旧 DLL のハッシュを指定する。
11. `src-tauri` で `cargo test --lib benchmark_japanese_synthesis -- --ignored --nocapture` を各版・モデルごとに実行する。初回ロード、ウォームアップ込みの準備時間、日本語6文の合成時間の中央値、合成秒数合計 ÷ 出力秒数合計（RTF）を記録する。
12. 同時にタスクマネージャー等でテストプロセスの専用 GPU メモリを測る。`VRCT_TTS_BENCH_OUTPUT` に出力先を指定すると後処理済みのモノラル float32 little-endian PCM を保存する。ファイル名のサンプルレートで再生するか ASR で文を照合する。

## DLL の導入と移行

アプリは ZIP のサイズと公開の SHA-256 を確認した後、`speech/runtime-0.20.0/` に speech.dll と ggml の DLL 12本を配置する。ggml.dll、ggml-base.dll、ggml-vulkan.dll、CPU 別の9本が対象で、speech.exe、speech.lib、speech.h は展開しない。各 DLL は一時ファイルでサイズと SHA-256 を照合してからリネームし、全13本の照合が通ると導入済みになる。起動時と設定画面での再読み込み時にも全13本を検証する。

旧版の `speech/speech.dll` だけの状態や、古い版の `speech/runtime-<版>/` だけの状態では更新が必要と表示する。ダウンロード操作が最後まで成功 (選んだモデルまで。取り消し・失敗では行わない) し、新しい版が実際に読み込めた (`refresh()` の `open_lib` まで成功した) 後に、最後に 1 回だけ古い版のファイルを掃除する (呼び出しは `lib.rs` の `download_speech_model`、条件は `speech.rs` の `clean_after_download`)。消すのは、`speech` 直下の既知の旧版 `KNOWN_OLD_RUNTIMES` (今は開発版の `runtime-0.19.0` だけ) の中の、DLL の名前のふつうのファイル (1 本ずつ消し、空になったフォルダーを `remove_dir` で消す) と、旧配置の `speech.dll`・`speech.dll.sha256` (名前が実際に一致するふつうのファイル) だけで、それ以外は残す: models・参照声・設定・名前の形が合うだけのフォルダー (将来の版を含む)・未知のファイルやフォルダーが 1 つでもある旧版のフォルダー・リンク (シンボリックリンク・ジャンクション。先もたどらない)。`speech` フォルダーかその親がリンクのとき、`.part` があるとき、10 分以内に更新された旧版のファイルがあるときは何も消さない。消せなくても導入は成功。版ごとに別の場所へ導入するため、途中で中断しても旧 DLL と既存モデルは使える状態で残り、再試行では不足・破損分を展開する。Windows では speech.dll を Win32 形式の絶対パスに正規化し、そのディレクトリを依存 DLL の探索に含める。NSIS は speech.cpp を同梱せず、アプリが必要に応じて取得する。

## Irodori の選択

新しく Irodori を選ぶときは v5 Small MF を先頭に表示する。既存ルートの `irodori-mf` は v4.1 のまま使える。どちらも日本語専用で、声質お任せと同意を得た参照 WAV を選べる。v5 Small MF は `instructions` で話し方を指定できる。`voice_caption` は学習対象外で、指定すると上流が拒否する。[v5 GGUF モデルカード](https://huggingface.co/sakasegawa/Irodori-TTS-v5-Small-MF-GGUF/blob/6b7f6db8ff613a2c176af66abca74abef3164246/README.md)

## Windows インストーラー

VOICEVOX と Supertonic 3 が共有する ONNX Runtime は MSVCP140、VCRUNTIME140、VCRUNTIME140_1 を読み込む。NSIS のビルド時に Visual Studio の x64 Redist ディレクトリからこの3 DLL を取り込み、インストール時にアプリの exe と同じディレクトリへ展開する。再検証時はシステム全体の VC++ 再頒布パッケージのない Windows Sandbox にインストールし、設定画面でモデルを取得して読み上げる。
