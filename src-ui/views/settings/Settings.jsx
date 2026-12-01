// 設定 (サイドバー型)
import { useEffect, useState } from "react";
import { useAtomValue, useSetAtom } from "jotai";
import { invoke } from "@tauri-apps/api/core";
import { LANGUAGES } from "../../texts.js";
import {
    appStateAtom, errorAtom, langAtom, routeName, speechEngine, useCall, useSaveRoute, useSetLanguage, useT, viewAtom, voiceModelsAtom,
} from "../../store.js";
import { TitleBar } from "../common/TitleBar.jsx";
import { ConnectionForm } from "../common/ConnectionForm.jsx";
import { EngineChip } from "../common/EngineChip.jsx";
import { VoiceModels } from "../common/VoiceModels.jsx";
import { OutputsForm } from "../common/OutputsForm.jsx";
import { LocalTts, RefVoices, SPEECH_MODELS } from "./LocalTts.jsx";
import { DebouncedRange, Row, VoiceHint, VoiceSelect, controls as c } from "../common/controls.jsx";
import s from "./Settings.module.css";

const SECTIONS = {
    connection: { desc: "connection_desc", body: () => <ConnectionForm /> },
    voices: { desc: "voices_desc", body: () => <Voices /> },
    dictionary: { desc: "dictionary_desc", body: () => <Dictionary /> },
    outputs: { desc: "outputs_desc", body: () => <OutputsForm />, note: "devices_note" },
    display: { desc: "display_desc", body: () => <Display /> },
    credits: { desc: "credits_desc", body: () => <Credits /> },
};

export const Settings = () => {
    const T = useT();
    const setView = useSetAtom(viewAtom);
    const error = useAtomValue(errorAtom);
    const [page, setPage] = useState("connection");
    const { body: Body, desc, note } = SECTIONS[page];
    return (
        <div className={s.page}>
            <TitleBar title={T.settings_title} onBack={() => setView("main")} />
            <div className={s.layout}>
                <nav className={s.nav} aria-label={T.nav_label}>
                    {Object.keys(SECTIONS).map((key) => (
                        <button key={key} type="button" aria-current={page === key ? "page" : undefined}
                            className={page === key ? s.nav_on : key === "credits" ? s.nav_bottom : s.nav_item}
                            onClick={() => setPage(key)}>
                            {T.nav[key]}
                        </button>
                    ))}
                </nav>
                <main className={s.content}>
                    <div>
                        <h1 className={s.h1}>{T.nav[page]}</h1>
                        <p className={s.desc}>{T[desc]}</p>
                    </div>
                    {error && <div className={c.error} role="alert">{error}</div>}
                    <Body />
                    {note && <p className={c.muted}>{T[note]}</p>}
                </main>
            </div>
        </div>
    );
};

const Voices = () => {
    const T = useT();
    const state = useAtomValue(appStateAtom);
    const { engine, routes } = state;
    const models = useAtomValue(voiceModelsAtom);
    const save = useSaveRoute();
    const call = useCall();
    return (
        <>
            <div className={c.box}>
                <div className={c.head}>
                    <span className={c.box_title}>{T.engine_status}</span>
                    <div className={c.actions}>
                        <EngineChip engine={engine} />
                        <button type="button" className={c.ghost} disabled={engine.state === "downloading" || engine.state === "loading"}
                            onClick={() => call("reload_engine")}>{T.reload_engine}</button>
                    </div>
                </div>
                {engine.message && <div className={c.error}>{engine.message}</div>}
            </div>
            <div className={c.box}>
                <span className={c.box_title}>{T.route_voices}</span>
                {routes.map((r) => (
                    <div key={r.id} className={s.route_voice}>
                        <Row label={routeName(r, T)} wide>{(id) => <VoiceSelect id={id} route={r} models={models} onSave={save} />}</Row>
                        <VoiceHint route={r} models={models} wide />
                        {r.voice.engine === "speech" && r.voice.model === "irodori-mf" && (
                            <Row label={T.instructions} wide>{(id) => (
                                <input id={id} className={c.input} defaultValue={r.voice.instructions ?? ""} maxLength={300}
                                    key={`${r.id}${r.voice.voice}`} placeholder={T.instructions_placeholder}
                                    onBlur={(e) => e.target.value.trim() !== (r.voice.instructions ?? "")
                                        && save({ ...r, voice: { ...r.voice, instructions: e.target.value.trim() || undefined } })} />
                            )}</Row>
                        )}
                        <Row label={T.speed} wide>{(id) => (
                            <DebouncedRange id={id} value={r.speed} min={0.5} max={2} step={0.05}
                                format={(v) => `×${v.toFixed(2)}`} onCommit={(v) => save({ ...r, speed: v })} />
                        )}</Row>
                    </div>
                ))}
            </div>
            <LocalTts />
            {speechEngine(state, "irodori-mf").state !== "notInstalled" && <RefVoices />}
            <span className={c.box_title}>{T.installed} / {T.available}</span>
            <VoiceModels />
        </>
    );
};

const EMPTY_WORD = { surface: "", pronunciation: "", accentType: 0, priority: 5 };

/** 読み方辞書。検証は Rust (voicevox_core) が行い、エラー文をそのまま出す */
const Dictionary = () => {
    const T = useT();
    const [words, setWords] = useState([]);
    const [form, setForm] = useState(EMPTY_WORD);
    const [editing, setEditing] = useState(null); // 編集中の index
    const [error, setError] = useState("");
    useEffect(() => {
        invoke("get_dict").then(setWords).catch((e) => setError(String(e)));
    }, []);
    const run = async (cmd, args) => {
        setError("");
        try {
            setWords(await invoke(cmd, args));
            return true;
        } catch (e) {
            setError(String(e));
            return false;
        }
    };
    const reset = () => {
        setForm(EMPTY_WORD);
        setEditing(null);
    };
    const submit = async (e) => {
        e.preventDefault();
        if (await run("save_dict_word", { index: editing, word: form })) reset();
    };
    const set = (key) => (e) => setForm({ ...form, [key]: e.target.type === "number" || e.target.type === "range" ? Number(e.target.value) : e.target.value });
    return (
        <>
            <form className={c.box} onSubmit={submit}>
                <Row label={T.dict_surface} wide>{(id) => (
                    <input id={id} className={c.input} value={form.surface} onChange={set("surface")} required />
                )}</Row>
                <Row label={T.dict_pronunciation} wide>{(id) => (
                    <input id={id} className={c.input} value={form.pronunciation} onChange={set("pronunciation")} required />
                )}</Row>
                <Row label={T.dict_accent} wide>{(id) => (
                    <input id={id} className={`${c.input} ${s.number}`} type="number" min={0} max={99} value={form.accentType}
                        onChange={set("accentType")} />
                )}</Row>
                <p className={c.hint_wide}>{T.dict_accent_hint}</p>
                <Row label={T.dict_priority} wide>{(id) => (
                    <>
                        <input id={id} type="range" className={c.range} min={0} max={10} step={1} value={form.priority}
                            onChange={set("priority")} />
                        <span className={c.range_value}>{form.priority}</span>
                    </>
                )}</Row>
                <p className={c.hint_wide}>{T.dict_priority_hint}</p>
                {error && <div className={c.error} role="alert">{error}</div>}
                <div className={c.actions}>
                    {editing !== null && <button type="button" className={c.ghost} onClick={reset}>{T.cancel}</button>}
                    <button type="submit" className={c.primary}>{editing === null ? T.dict_add : T.dict_update}</button>
                </div>
            </form>
            <section className={c.box} aria-label={T.dict_words(words.length)}>
                <h2 className={c.box_title}>{T.dict_words(words.length)}</h2>
                {words.length === 0 && <p className={c.muted}>{T.dict_empty}</p>}
                <ul className={s.words}>
                    {words.map((w, i) => (
                        <li key={`${i}${w.surface}`} className={editing === i ? s.word_on : s.word}>
                            <span className={s.word_surface}>{w.surface}</span>
                            <span className={s.word_reading}>{w.pronunciation}</span>
                            <span className={s.word_meta}>{T.dict_accent} {w.accentType} · {T.dict_priority} {w.priority}</span>
                            <button type="button" className={c.ghost} onClick={() => { setForm(w); setEditing(i); setError(""); }}>
                                {T.dict_edit}
                            </button>
                            <button type="button" className={c.ghost} aria-label={`${T.delete} ${w.surface}`}
                                onClick={() => run("delete_dict_word", { index: i }).then((ok) => ok && editing !== null && reset())}>
                                {T.delete}
                            </button>
                        </li>
                    ))}
                </ul>
            </section>
        </>
    );
};

const Display = () => {
    const T = useT();
    const lang = useAtomValue(langAtom);
    const setLanguage = useSetLanguage();
    return (
        <div className={c.box}>
            <Row label={T.ui_language} wide>{(id) => (
                <select id={id} className={c.field} value={lang} onChange={(e) => setLanguage(e.target.value)}>
                    {LANGUAGES.map(([code, name]) => <option key={code} value={code}>{name}</option>)}
                </select>
            )}</Row>
        </div>
    );
};

/** speech.dll に入っているもの + モデル。LICENSE 本文は DL 時にアプリデータの speech/ に保存する */
const SPEECH_LICENSES = [
    ["speech.cpp v0.11.3 (© 2026 Sakasegawa)", "MIT License", "https://github.com/nyosegawa/speech.cpp/blob/v0.11.3/LICENSE"],
    ["ggml (© 2023-2026 The ggml authors)", "MIT License", "https://github.com/ggml-org/ggml/blob/master/LICENSE"],
    ...SPEECH_MODELS.map((m) => [m.name, m.ethics ? `${m.license} + ethical restrictions` : m.license, m.url]),
];

const Credits = () => {
    const T = useT();
    const credits = useAtomValue(appStateAtom).credits;
    const [terms, setTerms] = useState(null);
    useEffect(() => {
        invoke("get_terms").then(setTerms).catch((e) => setTerms({ error: String(e) }));
    }, []);
    return (
        <>
            <div className={c.box}>
                {credits.length ? credits.map((x) => <p key={x} className={s.credit}>{x}</p>) : <p className={c.muted}>{T.credits_none}</p>}
            </div>
            <section className={c.box} aria-label={T.credits_speech}>
                <h2 className={c.box_title}>{T.credits_speech}</h2>
                <p className={c.muted}>{T.credits_speech_desc}</p>
                {SPEECH_LICENSES.map(([name, license, url]) => (
                    <p key={name} className={s.credit}>
                        {name} — {license}{" "}
                        <button type="button" className={c.link} onClick={() => invoke("open_url", { url })}>{T.open_official}</button>
                    </p>
                ))}
                <p className={c.warning}>{T.irodori_ethics}</p>
            </section>
            {[[T.terms_models, terms?.models], [T.terms_ort, terms?.onnxruntime]].map(([name, text]) => (
                <section key={name} className={c.box} aria-label={name}>
                    <h2 className={c.box_title}>{name}</h2>
                    <pre className={s.terms} tabIndex={0}>{text ?? terms?.error ?? T.terms_loading}</pre>
                </section>
            ))}
        </>
    );
};
