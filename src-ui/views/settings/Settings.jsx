// 設定 (サイドバー型)
import { useEffect, useRef, useState } from "react";
import { useAtom, useAtomValue, useSetAtom } from "jotai";
import { invoke } from "@tauri-apps/api/core";
import { LANGUAGES, localizeError } from "../../texts.js";
import {
    appStateAtom, errorAtom, langAtom, routeName, settingsPageAtom, speechEngine, useCall, useSaveRoute, useSetLanguage, useT, viewAtom,
    IRODORI_MODELS, voiceModelsAtom,
} from "../../store.js";
import { useNavigationMotion } from "../common/useNavigationMotion.js";
import { Icon } from "../common/Icon.jsx";
import { markArrival, useArrivalFocus } from "../common/arrivalFocus.js";
import { ConnectionForm } from "../common/ConnectionForm.jsx";
import { EngineChip } from "../common/EngineChip.jsx";
import { VoiceModels } from "../common/VoiceModels.jsx";
import { OutputsForm } from "../common/OutputsForm.jsx";
import { LocalTts, MultilingualTts, RefVoices, TtsLanguages } from "./LocalTts.jsx";
import { DebouncedRange, ErrorBox, Row, StandaloneLanguageSelect, VoiceSelect, controls as c, hasLocalTts, useVoiceHint } from "../common/controls.jsx";
import s from "./Settings.module.css";

const SECTIONS = {
    connection: { icon: "link", desc: "connection_desc", body: () => <ConnectionForm /> },
    voices: { icon: "microphone", desc: "voices_desc", body: () => <Voices /> },
    dictionary: { icon: "book", desc: "dictionary_desc", body: () => <Dictionary /> },
    outputs: { icon: "headphones", desc: "outputs_desc", body: () => <OutputsForm />, note: "devices_note" },
    display: { icon: "display", desc: "display_desc", body: () => <Display /> },
    credits: { icon: "info", desc: "credits_desc", body: () => <Credits /> },
};

export const Settings = () => {
    const T = useT();
    const setView = useSetAtom(viewAtom);
    const error = useAtomValue(errorAtom);
    const [page, setPage] = useAtom(settingsPageAtom);
    const { body: Body, desc, note } = SECTIONS[page];
    const contentRef = useNavigationMotion(Object.keys(SECTIONS).indexOf(page), "y");
    const nav = useRef(null);
    useArrivalFocus("settings", () => nav.current.querySelector('[aria-current="page"]')); // メインから来たら、左メニューの今のページへ
    return (
        <div className={s.page}>
            <div className={s.layout}>
                <aside className={s.sidebar}>
                    <div className={s.sidebar_inner}>
                        <button type="button" className={s.back} title={T.back_to_main} onClick={() => { markArrival("main"); setView("main"); }}>
                            <span className={s.nav_icon}><Icon name="back" /></span><span className={s.nav_text}>{T.back_to_main}</span>
                        </button>
                        <nav ref={nav} className={s.nav} aria-label={T.nav_label}>
                            {Object.entries(SECTIONS).map(([key, section]) => (
                                <button key={key} type="button" title={T.nav[key]} aria-current={page === key ? "page" : undefined}
                                    className={key === "credits" ? `${s.nav_item} ${s.nav_separated}` : s.nav_item}
                                    onClick={() => setPage(key)}>
                                    <span className={s.nav_icon}><Icon name={section.icon} /></span><span className={s.nav_text}>{T.nav[key]}</span>
                                </button>
                            ))}
                        </nav>
                    </div>
                </aside>
                <main key={page} className={s.content} ref={contentRef}>
                    <div>
                        <h1 className={`${c.section_label} ${s.h1}`}>{T.nav[page]}</h1>
                        <p className={s.desc}>{T[desc]}</p>
                    </div>
                    <ErrorBox message={error} />
                    <Body />
                    {note && <p className={`${c.muted} ${s.desc}`}>{T[note]}</p>}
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
            <section className={c.group} aria-label={T.engine_status}>
                <h2 className={c.box_title}>{T.engine_status}</h2>
                <div className={c.row}>
                    <div className={c.card_label}><div><EngineChip engine={engine} /></div></div>
                    <div className={c.control}>
                        <button type="button" className={c.ghost} disabled={engine.state === "downloading" || engine.state === "loading"}
                            onClick={() => call("reload_engine")}>{T.reload_engine}</button>
                    </div>
                </div>
                <ErrorBox message={engine.message} alert={false} />
            </section>
            <section className={c.group} aria-label={T.route_voices}>
                <h2 className={c.box_title}>{T.route_voices}</h2>
                <StandaloneLanguageSelect />
                {routes.map((r) => <RouteVoice key={r.id} route={r} models={models} save={save} />)}
                {!hasLocalTts(state) && <p className={c.muted}>{T.speech_not_installed_hint}</p>}
            </section>
            <TtsLanguages />
            <MultilingualTts />
            <LocalTts />
            {Object.keys(IRODORI_MODELS).some((id) => speechEngine(state, id).state !== "notInstalled") && <RefVoices />}
            <section className={c.group} aria-label={`${T.installed} / ${T.available}`}>
                <h2 className={c.box_title}>{T.installed} / {T.available}</h2>
                <VoiceModels />
            </section>
        </>
    );
};

/** 1 ルートぶん: 声 (説明に「日本語: … / 他言語: …」)・Irodori の指定・速さ */
const RouteVoice = ({ route: r, models, save }) => {
    const T = useT();
    const hint = useVoiceHint(r, models);
    return (
        <div className={c.route_group}>
            <Row label={routeName(r, T)} desc={hint}>{(id) => <VoiceSelect id={id} route={r} models={models} onSave={save} />}</Row>
            {r.voice.engine === "speech" && IRODORI_MODELS[r.voice.model] && (
                <Row label={r.voice.model === "irodori-v5-mf" ? T.speaking_style : T.instructions}>{(id) => (
                    <input id={id} className={c.input} defaultValue={r.voice.instructions ?? ""} maxLength={300}
                        key={`${r.id}:${r.voice.model}:${r.voice.voice}`}
                        placeholder={r.voice.model === "irodori-v5-mf" ? "明るく元気な話し方" : T.instructions_placeholder}
                        onBlur={(e) => e.target.value.trim() !== (r.voice.instructions ?? "")
                            && save({ ...r, voice: { ...r.voice, instructions: e.target.value.trim() || undefined } })} />
                )}</Row>
            )}
            <Row label={T.speed}>{(id) => (
                <DebouncedRange id={id} value={r.speed} min={0.5} max={2} step={0.05}
                    format={(v) => `×${v.toFixed(2)}`} onCommit={(v) => save({ ...r, speed: v })} />
            )}</Row>
        </div>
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
        invoke("get_dict").then(setWords).catch(setError);
    }, []);
    const run = async (cmd, args) => {
        setError("");
        try {
            setWords(await invoke(cmd, args));
            return true;
        } catch (e) {
            setError(e);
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
            <form className={c.group} onSubmit={submit}>
                <Row label={T.dict_surface} variant="stack">{(id) => (
                    <input id={id} className={c.input} value={form.surface} onChange={set("surface")} required />
                )}</Row>
                <Row label={T.dict_pronunciation} variant="stack">{(id) => (
                    <input id={id} className={c.input} value={form.pronunciation} onChange={set("pronunciation")} required />
                )}</Row>
                <Row label={T.dict_accent} desc={T.dict_accent_hint} variant="stack">{(id) => (
                    <input id={id} className={`${c.input} ${s.number}`} type="number" min={0} max={99} value={form.accentType}
                        onChange={set("accentType")} />
                )}</Row>
                <Row label={T.dict_priority} desc={T.dict_priority_hint} variant="stack">{(id) => (
                    <div className={c.range_control}>
                        <input id={id} type="range" className={c.range} min={0} max={10} step={1} value={form.priority}
                            style={{ "--fill": `${form.priority * 10}%` }} onChange={set("priority")} />
                        <span className={c.range_value}>{form.priority}</span>
                    </div>
                )}</Row>
                <ErrorBox message={error} />
                <div className={c.actions}>
                    {editing !== null && <button type="button" className={c.ghost} onClick={reset}>{T.cancel}</button>}
                    <button type="submit" className={c.primary}>{editing === null ? T.dict_add : T.dict_update}</button>
                </div>
            </form>
            <section className={c.group} aria-label={T.dict_words(words.length)}>
                <h2 className={c.box_title}>{T.dict_words(words.length)}</h2>
                {words.length === 0 && <p className={c.muted}>{T.dict_empty}</p>}
                <ul className={s.words}>
                    {words.map((w, i) => (
                        <li key={`${i}${w.surface}`} className={editing === i ? s.word_on : s.dict_word}>
                            <div className={s.word_text}>
                                <span className={s.word_surface}>{w.surface}</span>
                                <span className={s.word_reading}>{w.pronunciation}</span>
                            </div>
                            <div className={s.word_details}>
                                <span className={s.word_meta}>{T.dict_accent} {w.accentType} · {T.dict_priority} {w.priority}</span>
                                <button type="button" className={c.ghost} onClick={() => { setForm(w); setEditing(i); setError(""); }}>
                                    {T.dict_edit}
                                </button>
                                <button type="button" className={c.ghost} aria-label={`${T.delete} ${w.surface}`}
                                    onClick={() => run("delete_dict_word", { index: i }).then((ok) => ok && editing !== null && reset())}>
                                    {T.delete}
                                </button>
                            </div>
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
            <Row label={T.ui_language}>{(id) => (
                <select id={id} className={c.field} value={lang} onChange={(e) => setLanguage(e.target.value)}>
                    {LANGUAGES.map(([code, name]) => <option key={code} value={code}>{name}</option>)}
                </select>
            )}</Row>
        </div>
    );
};

const Credits = () => {
    const T = useT();
    const credits = useAtomValue(appStateAtom).credits;
    const [terms, setTerms] = useState(null);
    // speech.dll に入っているもの + モデル (`{ name, license, url, text? }`、本文は Rust に内蔵)
    const [licenses, setLicenses] = useState(null);
    useEffect(() => {
        invoke("get_terms").then(setTerms).catch((e) => setTerms({ error: e }));
        invoke("get_speech_licenses").then(setLicenses).catch((e) => setLicenses({ error: e }));
    }, []);
    return (
        <>
            <div className={c.group}>
                {credits.length ? credits.map((x) => <p key={x} className={s.credit}>{x}</p>) : <p className={c.muted}>{T.credits_none}</p>}
            </div>
            <section className={c.group} aria-label={T.credits_speech}>
                <h2 className={c.box_title}>{T.credits_speech}</h2>
                <p className={c.muted}>{T.credits_speech_desc}</p>
                {!licenses && <p className={c.muted}>{T.licenses_loading}</p>}
                <ErrorBox message={licenses?.error} alert={false} />
                {Array.isArray(licenses) && licenses.map((l) => (
                    <div key={l.name} className={s.license}>
                        <p className={s.credit}>
                            {l.name} — {l.license}{" "}
                            <button type="button" className={c.link} onClick={() => invoke("open_url", { url: l.url })}>{T.open_official}</button>
                        </p>
                        {l.text && (
                            <details>
                                <summary className={s.summary}>{T.show_terms}</summary>
                                <pre className={s.terms} tabIndex={0}>{l.text}</pre>
                            </details>
                        )}
                    </div>
                ))}
                <p className={c.warning}>{T.irodori_ethics}</p>
            </section>
            {[[T.terms_models, terms?.models], [T.terms_ort, terms?.onnxruntime]].map(([name, text]) => (
                <section key={name} className={c.group} aria-label={name}>
                    <h2 className={c.box_title}>{name}</h2>
                    <pre className={s.terms} tabIndex={0}>{text ?? localizeError(terms?.error, T) ?? T.terms_loading}</pre>
                </section>
            ))}
        </>
    );
};
