# speech.cpp の更新手順（Windows x64 / Vulkan）

現在の Windows x64 Vulkan 版は speech.cpp v0.20.0（C API 4.8）。公開 ZIP は 21,198,547 バイトで、設定画面に約 21 MB と表示する。

1. 更新前の `src-tauri` で `cargo test` を実行し、件数を控える。
2. [最新の正式リリース](https://github.com/nyosegawa/speech.cpp/releases/latest)から Windows x64 Vulkan zip と `SHA256SUMS` を一時フォルダに取得する。アプリデータとは別の場所を使う。
3. PowerShell で `Get-FileHash $zip -Algorithm SHA256` を実行し、配布元の値と照合する。`Expand-Archive $zip $dir` で展開し、speech.dll と全 ggml DLL の SHA-256 も計算する。サイズは各ファイルの `(Get-Item $path).Length` で取得する。
4. 配布された新旧の `speech.h` で ABI major、利用する関数・コールバックの型、列挙値を比較する。`dumpbin /dependents speech.dll` で追加 DLL の有無を確認する。
5. [speech.rs](../src-tauri/src/speech.rs) の `speech_version!`、`ZIP`、`RUNTIME_DLLS` を更新する。設定画面の容量と speech.cpp のライセンス URL はここから決まる。アプリが実際に作った前の `runtime-<版>` は、`OLD_RELEASES` に、その版の DLL の表 (サイズ・SHA-256) とともに持つ。掃除の対象は 0.19.0 と v0.16.0 の 2 版に固定し、版を更新しても足さない。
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

旧版の `speech/speech.dll` だけの状態や、古い版の `speech/runtime-<版>/` だけの状態では更新が必要と表示する。speech.cpp を使うモデルのダウンロード操作が最後まで成功 (選んだモデルまで。取り消し・失敗・Supertonic では行わない) し、新しい版が実際に読み込めた (`refresh()` の `open_lib` まで成功した) 後に、最後に 1 回だけ古い版のファイルを掃除する (`speech.rs` の `finish_download`。`lib.rs` の `download_speech_model` が呼ぶ。`refresh` と掃除が済むまで次のダウンロードは始められない)。消してよいのは、**アプリが過去に配った物と内容 (サイズと SHA-256) が一致するものだけ**: 開発版の `runtime-0.19.0` の DLL 13 本 (`RUNTIME_0_19_0`)、公開版 v2.1.0 の旧配置の `speech.dll` (speech.cpp 0.16.0)、その SHA-256 の文字列だけを持つ `speech.dll.sha256`。旧版は 0.19.0 と v0.16.0 の 2 つだけで、新しい版が出ても増やさない (v2.0.0 以前の `speech.dll` は内容が違うので消さずに残る)。フォルダーは 1 本ずつ消した結果空になったときだけ `remove_dir` (再帰でない) で消す。

**掃除全体を見送る条件**: データのフォルダーから `speech` までの経路のどれか (ルートまで全部) がリンク・ジャンクション・再解析ポイントか確認できない、今の版の全 DLL が (リンクでなく) SHA-256 まで通らない、`speech` の一覧が取れない・1 つでも項目が読めない、`speech` 直下に `.part` がある (別の版が取得中かもしれない)、計画のあと最初の削除の直前に取り消された。
**その旧版のフォルダー・ファイルだけを残す条件**: 10 分以内に更新された、名前か内容が配布物の表と違う (利用者が置いた同名でも内容が違うファイル・空の同名フォルダー・未知のファイルやフォルダーが混ざるフォルダー・`.part`)、リンク。models・参照声・設定・名前の形が合うだけのフォルダー (将来の版を含む) には触れない。リンクの先はたどらない。
照合するのは通常のファイル内容 (主データストリーム) までです。配布物とバイトが同じ手動コピーは区別できず、掃除の対象になります (そのファイルに付けた代替データストリームも一緒に消えます)。
個々の削除が失敗しても (使用中など) エラーにせず続ける。これは個別の削除失敗の扱いで、古い版一式を丸ごと維持する意味ではない (ロックされた DLL だけが残り、ほかの DLL は消える)。

**限界**: 10 分と `.part` の条件は目安で、別の版が同じデータで動いていないことを確かめるものではない。公開版同士では更新のインストーラーがアプリを閉じるので起きにくい。起きうるのは、同じデータを複数のプロセスが使うとき (例: 開発版と公開版の同時起動)。そのとき、別の版が展開中の旧版を掃除したり、動いている旧版の DLL の一部を消したりすると、旧版の導入・次のロード・再起動で DLL が欠けることがある (その版では「ダウンロード」で取り直す)。確認してから消すまでの間に、経路がリンクへ差し替えられる競合や、計画の後に候補のファイルが差し替えられる競合も防げない (確認したディレクトリのハンドルを使った操作はしていない)。消せなかった・見送った古いファイルは、次に成功したダウンロード操作で、そのとき上の条件が揃っていれば消える。版ごとに別の場所へ導入するため、途中で中断しても旧 DLL と既存モデルは使える状態で残り、再試行では不足・破損分を展開する。Windows では speech.dll を Win32 形式の絶対パスに正規化し、そのディレクトリを依存 DLL の探索に含める。NSIS は speech.cpp を同梱せず、アプリが必要に応じて取得する。

## Irodori の選択

新しく Irodori を選ぶときは v5 Small MF を先頭に表示する。既存ルートの `irodori-mf` は v4.1 のまま使える。どちらも日本語専用で、声質お任せと同意を得た参照 WAV を選べる。v5 Small MF は `instructions` で話し方を指定できる。`voice_caption` は学習対象外で、指定すると上流が拒否する。[v5 GGUF モデルカード](https://huggingface.co/sakasegawa/Irodori-TTS-v5-Small-MF-GGUF/blob/6b7f6db8ff613a2c176af66abca74abef3164246/README.md)

## Windows インストーラー

VOICEVOX と Supertonic 3 が共有する ONNX Runtime は MSVCP140、VCRUNTIME140、VCRUNTIME140_1 を読み込む。NSIS のビルド時に Visual Studio の x64 Redist ディレクトリからこの3 DLL を取り込み、インストール時にアプリの exe と同じディレクトリへ展開する。再検証時はシステム全体の VC++ 再頒布パッケージのない Windows Sandbox にインストールし、設定画面でモデルを取得して読み上げる。
