// 声 (VVM) の選択 + 規約同意 + ダウンロード。初回セットアップと設定の両方で使う。
import { useEffect, useState } from "react";
import { useAtomValue } from "jotai";
import { invoke } from "@tauri-apps/api/core";
import { appStateAtom, progressAtom, useT, voiceModelsAtom } from "../../store.js";
import { ErrorBox, controls as c } from "./controls.jsx";
import { Icon } from "./Icon.jsx";
import { localizeError } from "../../texts.js";
import s from "./VoiceModels.module.css";

// onnxruntime 4.65MB + open_jtalk 辞書 23.6MB (models.rs の ORT / DICT)
const ENGINE_BYTES = 4_650_448 + 23_646_843;
const OFFICIAL = {
    models: "https://github.com/VOICEVOX/voicevox_vvm/releases/tag/0.17.1",
    ort: "https://github.com/VOICEVOX/onnxruntime-builder/releases/tag/voicevox_onnxruntime-1.17.3",
};
const mb = (bytes) => Math.round(bytes / 1e6);
const AVATAR_COLORS = ["#a6dcb0", "#e3a6c8", "#f2d08a", "#a6c8dc", "#d3a6dc", "#dcb8a6"];

/** `onDone` は DL が成功したら呼ばれる。`initial` は最初から選んでおく VVM */
export const VoiceModels = ({ onDone, initial = [], downloadLabel }) => {
    const T = useT();
    const models = useAtomValue(voiceModelsAtom);
    const engine = useAtomValue(appStateAtom).engine;
    const progress = useAtomValue(progressAtom);
    const [selected, setSelected] = useState(() => new Set(initial));
    const [query, setQuery] = useState("");
    const [agreed, setAgreed] = useState({ models: false, ort: false });
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState("");

    const shown = models.filter((m) => !query || m.characters.some((ch) => ch.name.includes(query)));
    const picked = models.filter((m) => !m.installed && selected.has(m.vvm));
    const engineMissing = engine.state === "notInstalled";
    const total = picked.reduce((a, m) => a + (m.sizeBytes ?? 0), 0) + (engineMissing ? ENGINE_BYTES : 0);
    const nothingInstalled = !models.some((m) => m.installed);
    const canDownload = !busy && engine.state !== "downloading" && agreed.models && agreed.ort
        && (picked.length > 0 || (engineMissing && !nothingInstalled));

    const toggle = (vvm) => setSelected((prev) => {
        const next = new Set(prev);
        next.has(vvm) ? next.delete(vvm) : next.add(vvm);
        return next;
    });
    const download = async () => {
        setBusy(true);
        setError("");
        try {
            await invoke("download_voice_models", { vvms: picked.map((m) => m.vvm) });
            setSelected(new Set());
            onDone?.();
        } catch (e) {
            setError(e);
        } finally {
            setBusy(false);
        }
    };

    return (
        <div className={s.wrap}>
            <label className={c.visually_hidden} htmlFor="voice_search">{T.search_voice}</label>
            <input id="voice_search" className={s.search} placeholder={T.search_voice} value={query}
                onChange={(e) => setQuery(e.target.value)} />
            <ul className={s.list}>
                {shown.map((m, i) => (
                    <li key={m.vvm}>
                        <label className={m.installed || selected.has(m.vvm) ? s.voice_on : s.voice}>
                            <input type="checkbox" checked={m.installed || selected.has(m.vvm)} disabled={m.installed || busy}
                                onChange={() => toggle(m.vvm)} />
                            <span className={s.avatar} style={{ background: AVATAR_COLORS[i % AVATAR_COLORS.length] }} aria-hidden="true">
                                {m.characters[0]?.name[0] ?? "?"}
                            </span>
                            <span className={s.names}>
                                <span className={s.name}>{m.characters.map((ch) => ch.name).join(" / ")}</span>
                                <span className={s.meta}>
                                    {m.vvm} · {T.styles_count(m.characters.reduce((a, ch) => a + ch.styles.length, 0))}
                                    {m.installed ? ` · ${T.installed}` : m.sizeBytes ? ` · ${T.size_mb(mb(m.sizeBytes))}` : ""}
                                </span>
                            </span>
                        </label>
                    </li>
                ))}
            </ul>
            <div className={s.footer}>
                <div className={s.footer_row}>
                    <span>{T.total_mb(mb(total))}{engineMissing && T.engine_extra_mb(mb(ENGINE_BYTES))}</span>
                    <span>{T.save_location}</span>
                </div>
                <p className={c.muted}>{T.credit_note}</p>
                <Terms agreed={agreed} setAgreed={setAgreed} disabled={busy} />
                {(busy || engine.state === "downloading") && progress && (
                    <div className={s.progress}>
                        <progress max={progress.total} value={progress.done} aria-label={progress.file} />
                        <span className={s.meta}>{progress.file} {mb(progress.done)} / {mb(progress.total)} MB</span>
                    </div>
                )}
                {engine.state === "loading" && <p className={c.muted}>{T.loading_engine}</p>}
                <ErrorBox message={error} />
                <div className={s.actions}>
                    {picked.length === 0 && nothingInstalled && <span className={s.meta}>{T.nothing_selected}</span>}
                    <button type="button" className={c.primary} disabled={!canDownload} onClick={download}>
                        <Icon name="download" />{busy ? T.downloading : downloadLabel ?? T.download}
                    </button>
                </div>
            </div>
        </div>
    );
};

/** 規約2つ: 本文 (折りたたみ) + 公式リンク + 同意チェック */
const Terms = ({ agreed, setAgreed, disabled }) => {
    const T = useT();
    const [terms, setTerms] = useState(null);
    useEffect(() => {
        invoke("get_terms").then(setTerms).catch((e) => setTerms({ error: e }));
    }, []);
    const items = [
        ["models", T.terms_models, terms?.models],
        ["ort", T.terms_ort, terms?.onnxruntime],
    ];
    return (
        <div className={s.terms}>
            <details>
                <summary className={s.summary}>{T.review_terms}</summary>
                {items.map(([key, name, text]) => (
                    <div key={key} className={s.term}>
                        <div className={s.term_row}>
                            <strong>{name}</strong>
                            <button type="button" className={c.link} onClick={() => invoke("open_url", { url: OFFICIAL[key] })}>
                                {T.open_official}
                            </button>
                        </div>
                        <pre className={s.terms_text} tabIndex={0}>{text ?? localizeError(terms?.error, T) ?? T.terms_loading}</pre>
                    </div>
                ))}
            </details>
            {items.map(([key, name]) => (
                <label key={key} className={c.check}>
                    <input type="checkbox" checked={agreed[key]} disabled={disabled}
                        onChange={(e) => setAgreed({ ...agreed, [key]: e.target.checked })} />
                    {T.agree(name)}
                </label>
            ))}
        </div>
    );
};
