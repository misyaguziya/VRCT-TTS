// 設定「声とエンジン」: 日本語以外の標準 (Supertonic 3・CPU) と、ローカル TTS (speech.cpp・GPU) のモデルの DL・削除・状態、
// Irodori の参照声の登録・削除
import { useState } from "react";
import { useAtom, useAtomValue } from "jotai";
import { invoke } from "@tauri-apps/api/core";
import { IRODORI_MODELS, appStateAtom, langAtom, progressAtom, refVoicesAtom, speechEngine, useT } from "../../store.js";
import { SpeechStateChip } from "../common/EngineChip.jsx";
import { ErrorBox, Row, controls as c } from "../common/controls.jsx";
import { errorText, localizeError } from "../../texts.js";
import s from "./Settings.module.css";

// モデルのサイズは speech.rs の QWEN / IRODORI と同じ値 (表示用)
export const SPEECH_MODELS = [
    { id: "qwen3-0.6b", name: "Qwen3-TTS 0.6B", desc: "qwen_desc", bytes: 1_213_534_464, vram: "1.3〜1.5", license: "Apache-2.0",
        url: "https://huggingface.co/Qwen/Qwen3-TTS-12Hz-0.6B-CustomVoice" },
    { id: "irodori-v5-mf", name: "Irodori-TTS v5 Small MF", desc: "irodori_v5_desc", bytes: 1_647_491_296, vram: "2.0",
        license: "MIT", ethics: true, url: "https://huggingface.co/Aratako/Irodori-TTS-v5-Small-MF" },
    { id: "irodori-mf", name: "Irodori-TTS v4.1 Small MF", desc: "irodori_desc", bytes: 1_207_133_984, vram: "1.2〜1.5",
        license: "MIT", ethics: true, url: "https://huggingface.co/Aratako/Irodori-TTS-v4.1-Small-MF" },
];
/** supertonic.rs の FILES の合計 (表示用) */
export const SUPERTONIC = { id: "supertonic-3", name: "Supertonic 3", bytes: 401_291_751, license: "OpenRAIL-M", cpu: true,
    terms: "st_terms", url: "https://huggingface.co/supertone-oss-archive/supertonic-3" };
/** 参照声の WAV の上限 (voices.rs MAX_BYTES と同じ) */
const MAX_WAV_BYTES = 50 * 1024 * 1024;

// 対応言語 (speech.rs の qwen_lang・supertonic.rs の LANGS と同じ。表示用)
const QWEN_LANGS = ["ja", "en", "zh", "ko", "de", "fr", "es", "it", "pt", "ru"];
const SUPERTONIC_LANGS = ["en", "ko", "ja", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hi", "hr", "hu", "id", "it", "lt", "lv",
    "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi"];

/** 各エンジンが読める言語の一覧。上から日本語以外を読むときの優先順 */
export const TtsLanguages = () => {
    const T = useT();
    const lang = useAtomValue(langAtom);
    const speech = useAtomValue(appStateAtom).speech;
    const names = (codes) => {
        const dn = new Intl.DisplayNames([lang], { type: "language" });
        return new Intl.ListFormat(lang).format(codes.map((code) => dn.of(code)));
    };
    // 多言語の一覧は長いので畳む (件数だけ見せる)
    const list = (codes) => (
        <details>
            <summary className={s.summary}>{T.langs_count(codes.length)}</summary>
            {names(codes)}
        </details>
    );
    const rows = [
        ["VOICEVOX", names(["ja"])],
        ...Object.entries(IRODORI_MODELS).map(([id, version]) => [`Irodori-TTS ${version}`, names(["ja"]), id]),
        ["Qwen3-TTS", list(QWEN_LANGS), "qwen3-0.6b"],
        ["Supertonic 3", list(SUPERTONIC_LANGS), SUPERTONIC.id],
        ["Google", T.langs_google],
    ];
    return (
        <section className={c.box} aria-label={T.langs_title}>
            <h2 className={c.box_title}>{T.langs_title}</h2>
            <p className={c.muted}>{T.langs_desc}</p>
            <table className={s.langs}>
                <tbody>
                    {rows.map(([name, langs, model]) => (
                        <tr key={name}>
                            <th scope="row">{name}</th>
                            <td>{langs}</td>
                            <td>{model && <SpeechStateChip engine={speechEngine({ speech }, model)} />}</td>
                        </tr>
                    ))}
                </tbody>
            </table>
        </section>
    );
};

const useRun = () => {
    const [error, setError] = useState("");
    const run = async (cmd, args) => {
        setError("");
        try {
            await invoke(cmd, args);
        } catch (e) {
            setError(e);
        }
    };
    return [error, run];
};

/** 日本語以外の標準の読み上げ (Supertonic 3)。追加ダウンロード */
export const MultilingualTts = () => {
    const T = useT();
    const speech = useAtomValue(appStateAtom).speech;
    const [error, run] = useRun();
    return (
        <section className={c.box} aria-label={T.st_title}>
            <h2 className={c.box_title}>{T.st_title}</h2>
            <ErrorBox message={error} />
            <SpeechModel model={SUPERTONIC} engine={speechEngine({ speech }, SUPERTONIC.id)} runtimeInstalled run={run} />
        </section>
    );
};

export const LocalTts = () => {
    const T = useT();
    const speech = useAtomValue(appStateAtom).speech;
    const [error, run] = useRun();
    const unavailable = speech.engines.find((e) => e.state === "unavailable");
    return (
        <section className={c.box} aria-label={T.speech_title}>
            <div className={c.head}>
                <h2 className={c.box_title}>{T.speech_title}</h2>
                <button type="button" className={c.ghost} onClick={() => run("reload_speech")}>{T.reload_engine}</button>
            </div>
            <p className={c.muted}>{T.speech_desc}</p>
            <p className={c.muted}>{T.speech_fallback_note}</p>
            <p className={c.muted}>{T.gpu}: {speech.gpu ?? T.gpu_none}</p>
            {unavailable?.message && (
                <div className={c.error} title={errorText(unavailable.message)}>
                    {T.speech_state.unavailable}: {localizeError(unavailable.message, T)}
                </div>
            )}
            <ErrorBox message={error} />
            {SPEECH_MODELS.map((m) => (
                <SpeechModel key={m.id} model={m} engine={speechEngine({ speech }, m.id)} runtimeInstalled={speech.runtimeInstalled} runtimeBytes={speech.runtimeBytes} run={run} />
            ))}
        </section>
    );
};

const SpeechModel = ({ model, engine, runtimeInstalled, runtimeBytes, run }) => {
    const T = useT();
    const progress = useAtomValue(progressAtom);
    const [agreed, setAgreed] = useState(false);
    const st = engine.state;
    const downloading = st === "downloading";
    // 旧版・欠損の speech.dll も DL で更新できる (導入済みのモデルは DL しない)
    const canDownload = st === "notInstalled" || (st === "unavailable" && !runtimeInstalled);
    const gb = (model.bytes / 1e9).toFixed(1);
    const size = model.cpu ? `${Math.round(model.bytes / 1e6)} MB` : `${gb} GB`;
    return (
        <div className={s.speech_model}>
            <div className={c.head}>
                <span className={s.word_surface}>{model.name}</span>
                <SpeechStateChip engine={engine} />
            </div>
            <p className={c.muted}>{T[model.desc ?? "st_desc"]}</p>
            <p className={c.muted}>{model.cpu ? T.model_meta_cpu(Math.round(model.bytes / 1e6), model.license) : T.model_meta(gb, model.vram, model.license)}</p>
            {model.ethics && <p className={c.warning}>{T.irodori_ethics}</p>}
            {model.terms && <p className={c.warning}>{T[model.terms]}</p>}
            {(st === "loading" || st === "warming") && <p className={c.muted}>{T.speech_preparing}</p>}
            {st === "error" && <ErrorBox message={engine.message} alert={false} />}
            {/* 準備OK でも参照声の読み込み失敗などの警告が入ることがある */}
            {!["error", "unavailable"].includes(st) && engine.message && (
                <p className={c.warning} title={errorText(engine.message)}>{localizeError(engine.message, T)}</p>
            )}
            {downloading && progress && (
                <div className={s.progress}>
                    <progress max={progress.total} value={progress.done} aria-label={progress.file} />
                    <span className={c.muted}>{progress.file} {Math.round(progress.done / 1e6)} / {Math.round(progress.total / 1e6)} MB</span>
                </div>
            )}
            <div className={c.actions}>
                <button type="button" className={c.link} onClick={() => invoke("open_url", { url: model.url })}>{T.open_official}</button>
                {canDownload && (
                    <>
                        <label className={c.check}>
                            <input type="checkbox" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} />
                            {T.agree_model(model.name)}
                        </label>
                        <button type="button" className={c.primary} disabled={!agreed}
                            onClick={() => run("download_speech_model", { model: model.id })}>
                            {T.download}{st === "notInstalled" && ` (${size})`}
                        </button>
                    </>
                )}
                {downloading && <button type="button" className={c.ghost} onClick={() => run("cancel_speech_download")}>{T.cancel}</button>}
                {!["notInstalled", "downloading"].includes(st) && (
                    <button type="button" className={c.ghost} onClick={() => run("delete_speech_model", { model: model.id })}>{T.delete}</button>
                )}
            </div>
            {canDownload && !runtimeInstalled && <p className={c.muted}>{T.runtime_note(Math.round(runtimeBytes / 1e6))}</p>}
        </div>
    );
};

/** Irodori の参照声。WAV は webview で読んで bytes を Rust へ (Rust 側でも形式・長さ・同意を検証する) */
export const RefVoices = () => {
    const T = useT();
    const [voices, setVoices] = useAtom(refVoicesAtom);
    const [name, setName] = useState("");
    const [file, setFile] = useState(null);
    const [consent, setConsent] = useState(false);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState("");
    const call = async (f) => {
        setError("");
        setBusy(true);
        try {
            setVoices(await f());
            return true;
        } catch (e) {
            setError(e);
            return false;
        } finally {
            setBusy(false);
        }
    };
    const submit = async (e) => {
        e.preventDefault();
        if (file.size > MAX_WAV_BYTES) return setError(T.ref_too_large);
        const bytes = new Uint8Array(await file.arrayBuffer());
        const ok = await call(() => invoke("add_reference_voice", bytes, {
            headers: { "x-name": encodeURIComponent(name.trim()), "x-consent": consent ? "1" : "0" },
        }));
        if (ok) {
            setName("");
            setFile(null);
            setConsent(false);
            e.target.reset();
        }
    };
    return (
        <section className={c.box} aria-label={T.ref_title}>
            <h2 className={c.box_title}>{T.ref_title}</h2>
            <p className={c.muted}>{T.ref_desc}</p>
            <p className={c.warning}>{T.irodori_ethics}</p>
            {voices.length === 0 && <p className={c.muted}>{T.ref_empty}</p>}
            <ul className={s.words}>
                {voices.map((v) => (
                    <li key={v.id} className={s.word}>
                        <span className={s.word_surface}>{v.name}</span>
                        <span className={s.word_meta}>{T.ref_consented(new Date(v.consentAt * 1000).toLocaleString())}</span>
                        <button type="button" className={c.ghost} aria-label={`${T.delete} ${v.name}`} disabled={busy}
                            onClick={() => call(() => invoke("delete_reference_voice", { id: v.id }))}>
                            {T.delete}
                        </button>
                    </li>
                ))}
            </ul>
            <form className={s.route_voice} onSubmit={submit}>
                <Row label={T.ref_name} wide>{(id) => (
                    <input id={id} className={c.input} value={name} maxLength={40} required onChange={(e) => setName(e.target.value)} />
                )}</Row>
                <Row label={T.ref_file} wide>{(id) => (
                    <input id={id} type="file" accept=".wav,audio/wav,audio/x-wav" required onChange={(e) => setFile(e.target.files[0] ?? null)} />
                )}</Row>
                <label className={c.check}>
                    <input type="checkbox" checked={consent} onChange={(e) => setConsent(e.target.checked)} />
                    {T.ref_consent}
                </label>
                <ErrorBox message={error} />
                <div className={c.actions}>
                    <button type="submit" className={c.primary} disabled={busy || !consent || !file || !name.trim()}>{T.ref_add}</button>
                </div>
            </form>
        </section>
    );
};
