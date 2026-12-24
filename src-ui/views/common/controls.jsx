// 各画面で共通の入力部品 (ネイティブ要素 + VRCT 配色)
import { useEffect, useId, useRef, useState } from "react";
import { useAtom, useAtomValue } from "jotai";
import { IRODORI_MODELS, appStateAtom, langAtom, refVoicesAtom, speechEngine, useCall, useT } from "../../store.js";
import { SPEECH_LANGUAGES, errorText, localizeError } from "../../texts.js";
import { Icon } from "./Icon.jsx";
import c from "./controls.module.css";

export { c as controls };

/**
 * ラベル + 入力の1行 (VRCT の SettingCard: 左にラベルと説明、右に入力)。children に id を渡すため render prop にする。
 * variant: "compact" = メインの展開パネル用 (余白を詰める)、"inline" = 1行の入力 (ラベルは折り返さない)、
 *          "stack" = ラベル (+ 説明) の下に入力を左端から置く (入力欄の左端がそろう。辞書のフォーム用)
 */
export const Row = ({ label, desc, variant, children }) => {
    const id = useId();
    const cls = variant === "compact" ? c.row_compact : variant === "inline" ? c.row_inline : variant === "stack" ? c.row_stack : c.row;
    return (
        <div className={cls}>
            <div className={c.card_label}>
                <label htmlFor={id} className={c.label}>{label}</label>
                {desc && <p className={c.desc}>{desc}</p>}
            </div>
            <div className={c.control}>{children(id)}</div>
        </div>
    );
};

/** Rust のエラー (`{ code, message }`) か文字列を表示言語で出す (原文は title に残す) */
export const ErrorBox = ({ message, alert = true }) => {
    const T = useT();
    return message ? (
        <div className={c.error} role={alert ? "alert" : undefined} title={errorText(message)}>{localizeError(message, T)}</div>
    ) : null;
};

/** オン/オフのトグルスイッチ (見た目だけ変えたチェックボックス) */
export const Switch = ({ checked, onChange, label }) => (
    <input type="checkbox" role="switch" className={c.switch} checked={checked} aria-label={label}
        onChange={(e) => onChange(e.target.checked)} />
);

export const StandaloneLanguageSelect = ({ inline }) => {
    const T = useT();
    const call = useCall();
    const locale = useAtomValue(langAtom);
    const [state, setState] = useAtom(appStateAtom);
    const [saving, setSaving] = useState(false);
    const names = new Intl.DisplayNames([locale], { type: "language" });
    const change = async (language) => {
        const previous = state.standaloneLanguage;
        setSaving(true);
        setState((current) => ({ ...current, standaloneLanguage: language }));
        if (await call("set_standalone_language", { language }) === undefined) {
            setState((current) => current.standaloneLanguage === language ? { ...current, standaloneLanguage: previous } : current);
        }
        setSaving(false);
    };
    return (
        <Row label={T.standalone_language} variant={inline ? "inline" : undefined}>{(id) => (
            <select id={id} className={c.field} value={state.standaloneLanguage} disabled={saving}
                title={names.of(SPEECH_LANGUAGES[state.standaloneLanguage][0])}
                onChange={(e) => change(e.target.value)}>
                {Object.entries(SPEECH_LANGUAGES).map(([name, [code]]) => (
                    <option key={name} value={name}>{names.of(code)}</option>
                ))}
            </select>
        )}</Row>
    );
};

/** Qwen3-TTS の話者が得意な言語 (表示用) */
const QWEN_LANG = { aiden: "EN", dylan: "ZH", eric: "ZH", ono_anna: "JA", ryan: "EN", serena: "ZH", sohee: "KO", uncle_fu: "ZH", vivian: "ZH" };

const installedCharacters = (models) => models.filter((m) => m.installed).flatMap((m) => m.characters);
const voiceCharacter = (route, models) =>
    route.voice.engine === "voicevox" ? installedCharacters(models).find((ch) => ch.styles.some((s) => s.id === route.voice.styleId)) : undefined;
const installed = (state, model) => !["notInstalled", "downloading"].includes(speechEngine(state, model).state);

/** select の値: "google" / VOICEVOX のスタイル id / "speech:<model>:<voice>" */
const voiceValue = (v) => (v.engine === "google" ? "google" : v.engine === "speech" ? `speech:${v.model}:${v.voice}` : String(v.styleId));

/**
 * 選べる声: [value, 選択肢の表示名, グループ名, 短い名前 (ヒント・サマリ用)]。
 * グループは VOICEVOX (キャラごと) → ローカル TTS (Irodori・Qwen3・Supertonic、導入済みのモデルだけ) → Google の順。
 */
const voiceOptions = (models, state, refVoices, T) => [
    ...installedCharacters(models).flatMap((ch) =>
        ch.styles.map((s) => [String(s.id), `${ch.name} · ${s.name}`, T.voice_group_voicevox(ch.name), `${ch.name} · ${s.name}`])),
    ...Object.entries(IRODORI_MODELS).filter(([id]) => installed(state, id)).flatMap(([id, version]) =>
        [["none", T.irodori_auto], ...refVoices.map((v) => [v.id, v.name])]
            .map(([voice, name]) => [`speech:${id}:${voice}`, name, `${T.voice_group_irodori} · ${version}`, `Irodori ${version} · ${name}`])),
    ...(installed(state, "qwen3-0.6b")
        ? (state.speech.qwenSpeakers ?? []).map((n) =>
            [`speech:qwen3-0.6b:${n}`, `${n} (${QWEN_LANG[n] ?? "?"})`, T.voice_group_qwen, `Qwen3 · ${n}`])
        : []),
    ...(installed(state, "supertonic-3")
        ? (state.speech.supertonicVoices ?? []).map((n) =>
            [`speech:supertonic-3:${n}`, `${n} (${n.startsWith("F") ? T.female : T.male})`, T.voice_group_supertonic, `Supertonic · ${n}`])
        : []),
    ["google", T.voice_google, T.voice_group_google, "Google"],
];

/** ルートの声の短い名前 (メインのサマリ用)。選べない声なら T.no_voice */
export const useVoiceLabel = (route, models) => {
    const T = useT();
    const state = useAtomValue(appStateAtom);
    const refVoices = useAtomValue(refVoicesAtom);
    const value = voiceValue(route.voice);
    return voiceOptions(models, state, refVoices, T).find(([v]) => v === value)?.[3] ?? T.no_voice;
};

/** ローカル TTS のモデルが1つでも導入済みか */
export const hasLocalTts = (state) => [...Object.keys(IRODORI_MODELS), "qwen3-0.6b", "supertonic-3"].some((m) => installed(state, m));

/** インストール済みの声をキャラ・モデルごとの optgroup で + Google (全言語)。右に試聴ボタン */
export const VoiceSelect = ({ id, route, models, onSave }) => {
    const T = useT();
    const call = useCall();
    const state = useAtomValue(appStateAtom);
    const refVoices = useAtomValue(refVoicesAtom);
    const options = voiceOptions(models, state, refVoices, T);
    const value = voiceValue(route.voice);
    const known = options.some(([v]) => v === value);
    const groups = [...new Set(options.map(([, , g]) => g))];
    const change = (v) => {
        const [engine, model, ...voice] = v.split(":");
        const keep = route.voice.engine === "speech" && route.voice.model === model ? route.voice.instructions : undefined;
        onSave({
            ...route,
            voice: v === "google" ? { engine: "google" }
                : engine === "speech" ? { engine: "speech", model, voice: voice.join(":"), ...(keep ? { instructions: keep } : {}) }
                : { engine: "voicevox", styleId: Number(v) },
        });
    };
    return (
        <>
            <select id={id} className={c.field} value={value} title={options.find(([v]) => v === value)?.[1] ?? T.no_voice}
                onChange={(e) => change(e.target.value)}>
                {!known && <option value={value}>{T.no_voice}</option>}
                {groups.map((g) => (
                    <optgroup key={g} label={g}>
                        {options.filter(([, , og]) => og === g).map(([v, name]) => <option key={v} value={v}>{name}</option>)}
                    </optgroup>
                ))}
            </select>
            <button type="button" className={c.ghost} title={T.preview_title} disabled={!known}
                onClick={() => call("speak", {
                    text: SPEECH_LANGUAGES[state.standaloneLanguage][1], language: state.standaloneLanguage, routeId: route.id, preview: true,
                })}>
                <Icon name="play" />{T.preview}
            </button>
        </>
    );
};

/** 「日本語: <声> / 他言語: Qwen3-TTS・Supertonic 3 か Google」(Row の desc に入れる)。 */
export const useVoiceHint = (route, models) => {
    const T = useT();
    const state = useAtomValue(appStateAtom);
    const refVoices = useAtomValue(refVoicesAtom);
    const v = route.voice;
    const option = voiceOptions(models, state, refVoices, T).find(([value]) => value === voiceValue(v));
    const name = v.engine === "voicevox" ? voiceCharacter(route, models)?.name : option?.[3];
    const usable = (m) => ["idle", "loading", "warming", "ready"].includes(speechEngine(state, m).state);
    const [qwen, st] = [usable("qwen3-0.6b"), usable("supertonic-3")];
    const other = qwen && st ? T.voice_hint_both : qwen ? T.voice_hint_qwen : st ? T.voice_hint_supertonic : "Google";
    return v.engine === "google" ? T.voice_hint_google : name ? T.voice_hint(name, other) : "";
};

/** 単位 H までの互換: 旧い呼び出し側 (Main.jsx・Settings.jsx) 用。D・F で useVoiceHint に替えたあと消す */
export const VoiceHint = ({ route, models, wide }) => {
    const text = useVoiceHint(route, models);
    return text && <p className={wide ? c.hint_wide : c.hint}>{text}</p>;
};

/** 仮想デバイスを先頭に。`none` を渡すと「なし」(値 null) を先頭に置く */
export const DeviceSelect = ({ id, value, devices, onChange, none }) => {
    const T = useT();
    const sorted = [...devices].sort((a, b) => b.isVirtual - a.isVirtual);
    const known = value == null || value === "" || devices.some((d) => d.id === value);
    const dev = sorted.find((d) => d.id === value);
    const selectedName = dev ? `${dev.name}${dev.isVirtual ? ` · ${T.virtual_mic}` : ""}` : value ? value : none && value == null ? none : T.default_device;
    return (
        <select id={id} className={c.field} value={value ?? "__none"} title={selectedName}
            onChange={(e) => onChange(e.target.value === "__none" ? null : e.target.value)}>
            {none && <option value="__none">{none}</option>}
            {!none && <option value="">{T.default_device}</option>}
            {!known && <option value={value}>{value}</option>}
            {sorted.map((d) => (
                <option key={d.id} value={d.id}>{d.name}{d.isVirtual ? ` · ${T.virtual_mic}` : ""}</option>
            ))}
        </select>
    );
};

/** route.outputs の [0]=主出力 / [1]=モニター を書き換える */
export const setOutput = (route, index, deviceId) => {
    const main = route.outputs[0] ?? "";
    const monitor = route.outputs[1] ?? null;
    const [m, mon] = index === 0 ? [deviceId ?? "", monitor] : [main, deviceId];
    return { ...route, outputs: mon ? [m, mon] : m ? [m] : [] };
};

/** つまみ操作中は保存せず、止まって 300ms 後に onCommit */
export const DebouncedRange = ({ id, value, min, max, step, onCommit, format }) => {
    const [v, setV] = useState(value);
    const timer = useRef(null);
    const commit = useRef(onCommit);
    commit.current = onCommit; // 待っている間に route の他の項目が変わっても最新を使う
    useEffect(() => setV(value), [value]);
    useEffect(() => () => clearTimeout(timer.current), []);
    const change = (n) => {
        setV(n);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => commit.current(n), 300);
    };
    return (
        <div className={c.range_control}>
            <input id={id} type="range" className={c.range} min={min} max={max} step={step} value={v}
                style={{ "--fill": `${((v - min) / (max - min)) * 100}%` }}
                onChange={(e) => change(Number(e.target.value))} />
            <span className={c.range_value}>{format(v)}</span>
        </div>
    );
};

export const Segmented = ({ label, options, value, onChange }) => (
    <div className={c.segmented} role="radiogroup" aria-label={label}>
        {options.map(([v, text]) => (
            <button key={v} type="button" role="radio" aria-checked={value === v}
                className={value === v ? c.segment_on : c.segment} onClick={() => onChange(v)}>
                {text}
            </button>
        ))}
    </div>
);
