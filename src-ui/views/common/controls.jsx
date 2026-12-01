// 各画面で共通の入力部品 (ネイティブ要素 + VRCT 配色)
import { useEffect, useId, useRef, useState } from "react";
import { useCall, useT } from "../../store.js";
import c from "./controls.module.css";

export { c as controls };

/** ラベル + 入力の1行。children に id を渡すため render prop にする */
export const Row = ({ label, children, wide }) => {
    const id = useId();
    return (
        <div className={c.row}>
            <label htmlFor={id} className={wide ? c.label_wide : c.label}>{label}</label>
            {children(id)}
        </div>
    );
};

/** 試聴の定型文 (VOICEVOX は日本語だけを読むので表示言語によらず日本語) */
const PREVIEW_TEXT = "こんにちは。この声で読み上げます。";

const installedCharacters = (models) => models.filter((m) => m.installed).flatMap((m) => m.characters);
const voiceCharacter = (route, models) =>
    route.voice.engine === "voicevox" ? installedCharacters(models).find((ch) => ch.styles.some((s) => s.id === route.voice.styleId)) : undefined;

/** インストール済みの声をキャラごとの optgroup で + Google (全言語)。右に試聴ボタン */
export const VoiceSelect = ({ id, route, models, onSave }) => {
    const T = useT();
    const call = useCall();
    const charas = installedCharacters(models);
    const google = route.voice.engine === "google";
    const value = google ? "google" : String(route.voice.styleId);
    const known = google || voiceCharacter(route, models);
    const change = (v) => onSave({ ...route, voice: v === "google" ? { engine: "google" } : { engine: "voicevox", styleId: Number(v) } });
    return (
        <>
            <select id={id} className={c.field} value={value} onChange={(e) => change(e.target.value)}>
                {!known && <option value={value}>{T.no_voice}</option>}
                {charas.map((ch, i) => (
                    <optgroup key={`${ch.name}${i}`} label={ch.name}>
                        {ch.styles.map((s) => <option key={s.id} value={s.id}>{ch.name} · {s.name}</option>)}
                    </optgroup>
                ))}
                <option value="google">{T.voice_google}</option>
            </select>
            <button type="button" className={c.ghost} title={T.preview_title} disabled={!known}
                onClick={() => call("speak", { text: PREVIEW_TEXT, routeId: route.id, preview: true })}>
                {T.preview}
            </button>
        </>
    );
};

/** 「日本語: キャラ名 / 他言語: Google」 */
export const VoiceHint = ({ route, models, wide }) => {
    const T = useT();
    const chara = voiceCharacter(route, models);
    const text = route.voice.engine === "google" ? T.voice_hint_google : chara ? T.voice_hint(chara.name) : "";
    return text && <p className={wide ? c.hint_wide : c.hint}>{text}</p>;
};

/** 仮想デバイスを先頭に。`none` を渡すと「なし」(値 null) を先頭に置く */
export const DeviceSelect = ({ id, value, devices, onChange, none }) => {
    const T = useT();
    const sorted = [...devices].sort((a, b) => b.isVirtual - a.isVirtual);
    const known = value == null || value === "" || devices.some((d) => d.id === value);
    return (
        <select id={id} className={c.field} value={value ?? "__none"}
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
        <>
            <input id={id} type="range" className={c.range} min={min} max={max} step={step} value={v}
                onChange={(e) => change(Number(e.target.value))} />
            <span className={c.range_value}>{format(v)}</span>
        </>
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
