import { useState } from "react";
import { useAtomValue, useSetAtom } from "jotai";
import {
    appStateAtom, errorAtom, routeName, useCall, useDeleteRoute, useDevices, useSaveRoute, useT, viewAtom, voiceModelsAtom,
} from "../../store.js";
import { TitleBar } from "../common/TitleBar.jsx";
import { ConnDot } from "../common/ConnDot.jsx";
import { EngineChip, SpeechChip } from "../common/EngineChip.jsx";
import { hasMonitor } from "../common/OutputsForm.jsx";
import { DeviceSelect, Row, Segmented, VoiceHint, VoiceSelect, controls as c, setOutput } from "../common/controls.jsx";
import s from "./Main.module.css";

const MSG_TYPES = ["SENT", "RECEIVED", "CHAT"];
/** 既定の2本 (ボイチェン・読み上げ) は消せない */
const BUILTIN_ROUTES = ["voice_changer", "reader"];

export const Main = () => {
    const T = useT();
    const state = useAtomValue(appStateAtom);
    const setView = useSetAtom(viewAtom);
    const error = useAtomValue(errorAtom);
    const devices = useDevices();
    return (
        <div className={s.page}>
            <TitleBar />
            <header className={s.header}>
                <ConnDot connection={state.connection} />
                <div className={s.header_right}>
                    <EngineChip engine={state.engine} />
                    <SpeechChip speech={state.speech} />
                    <button type="button" className={c.ghost} onClick={() => setView("settings")} aria-label={T.open_settings}>
                        {T.settings}
                    </button>
                </div>
            </header>
            <div className={s.routes}>
                {state.routes.map((r) => <RouteCard key={r.id} route={r} devices={devices} />)}
                <AddRoute routes={state.routes} />
            </div>
            <LogList log={state.log} routes={state.routes} />
            <footer className={s.footer}>
                {error && <div className={c.error} role="alert">{error}</div>}
                <SpeakBar routes={state.routes} />
                <div className={s.credits}>{state.credits.join(" / ")}</div>
            </footer>
        </div>
    );
};

const describe = (route, T) => T.route_desc(route.types.map((t) => T.msg_types[t] ?? t).join(T.msg_type_sep), route.types.join(", "));

const RouteCard = ({ route, devices }) => {
    const T = useT();
    const models = useAtomValue(voiceModelsAtom);
    const save = useSaveRoute();
    const remove = useDeleteRoute();
    const name = routeName(route, T);
    return (
        <section className={route.enabled ? s.card_on : s.card} aria-label={name}>
            <div className={c.head}>
                <div className={s.card_title}>
                    <h2 className={s.route_name}>{name}</h2>
                    <span className={c.muted}>{describe(route, T)}</span>
                </div>
                <div className={c.actions}>
                    {!BUILTIN_ROUTES.includes(route.id) && (
                        <button type="button" className={c.ghost} aria-label={T.delete_route(name)} onClick={() => remove(route.id)}>
                            {T.delete}
                        </button>
                    )}
                    <label className={c.check}>
                        <input type="checkbox" checked={route.enabled} onChange={(e) => save({ ...route, enabled: e.target.checked })} />
                        {T.route_on}
                    </label>
                </div>
            </div>
            <Row label={T.voice}>{(id) => <VoiceSelect id={id} route={route} models={models} onSave={save} />}</Row>
            <VoiceHint route={route} models={models} />
            <div className={c.row}>
                <span className={c.label}>{T.text_kind}</span>
                <Segmented label={T.text_kind} value={route.text} onChange={(text) => save({ ...route, text })}
                    options={[["source", T.text_source], ["translation", T.text_translation]]} />
            </div>
            <Row label={T.output}>{(id) => (
                <DeviceSelect id={id} value={route.outputs[0] ?? ""} devices={devices} onChange={(v) => save(setOutput(route, 0, v))} />
            )}</Row>
            {hasMonitor(route) && (
                <Row label={T.monitor}>{(id) => (
                    <DeviceSelect id={id} value={route.outputs[1] ?? null} devices={devices} none={T.monitor_none}
                        onChange={(v) => save(setOutput(route, 1, v))} />
                )}</Row>
            )}
        </section>
    );
};

/** 任意のルート (CHAT など) を作る。声・音量・速さは読み上げ (無ければ先頭) のルートから引き継ぐ */
const AddRoute = ({ routes }) => {
    const T = useT();
    const save = useSaveRoute();
    const [open, setOpen] = useState(false);
    const [name, setName] = useState("");
    const [types, setTypes] = useState(["CHAT"]);
    if (!open) {
        return <button type="button" className={s.add_route} onClick={() => setOpen(true)}>{T.add_route}</button>;
    }
    const toggle = (t) => setTypes((prev) => MSG_TYPES.filter((x) => (x === t ? !prev.includes(t) : prev.includes(x))));
    const base = routes.find((r) => r.id === "reader") ?? routes[0];
    const close = () => {
        setOpen(false);
        setName("");
        setTypes(["CHAT"]);
    };
    const create = (e) => {
        e.preventDefault();
        save({
            id: `route_${Date.now().toString(36)}`,
            name: name.trim() || T.new_route,
            enabled: true,
            types,
            text: "translation",
            voice: base?.voice ?? { engine: "google" },
            outputs: [],
            volume: base?.volume ?? 0.8,
            speed: base?.speed ?? 1,
        });
        close();
    };
    return (
        <form className={s.card} onSubmit={create} aria-label={T.add_route}>
            <Row label={T.route_name}>{(id) => (
                <input id={id} className={c.input} value={name} placeholder={T.new_route} autoFocus
                    onChange={(e) => setName(e.target.value)} />
            )}</Row>
            <div className={`${c.row} ${s.wrap}`} role="group" aria-label={T.route_types}>
                <span className={c.label}>{T.route_types}</span>
                {MSG_TYPES.map((t) => (
                    <label key={t} className={c.check}>
                        <input type="checkbox" checked={types.includes(t)} onChange={() => toggle(t)} />
                        {T.msg_types[t]}
                    </label>
                ))}
            </div>
            <div className={c.actions}>
                <button type="button" className={c.ghost} onClick={close}>{T.cancel}</button>
                <button type="submit" className={c.primary} disabled={types.length === 0}>{T.create}</button>
            </div>
        </form>
    );
};

/** 未完了 (待機・合成中・再生中) を古い順に上へ、終わったものを新しい順に下へ */
const LogList = ({ log, routes }) => {
    const T = useT();
    const call = useCall();
    const active = log.filter((i) => ["queued", "synthesizing", "playing"].includes(i.status));
    const finished = log.filter((i) => !active.includes(i)).reverse().slice(0, 50);
    const pending = active.filter((i) => i.status !== "playing").length;
    const chip = (routeId) => {
        const r = routes.find((x) => x.id === routeId);
        const type = r?.types[0];
        return { text: T.log_chip[type] ?? (r ? routeName(r, T) : routeId), cls: s[`chip_${type}`] ?? s.chip_other };
    };
    return (
        <section className={s.log_wrap} aria-label={T.log_title}>
            <div className={c.head}>
                <h2 className={s.log_title}>{T.log_title}</h2>
                <span className={s.small}>{T.log_pending(pending)}</span>
            </div>
            <ul className={s.log} aria-live="polite">
                {log.length === 0 && <li className={s.small}>{T.log_empty}</li>}
                {[...active, ...finished].map((i) => {
                    const ch = chip(i.routeId);
                    return (
                        <li key={i.id} className={i.status === "playing" ? s.item_playing : s.item}>
                            <span className={`${s.chip} ${ch.cls}`}>{ch.text}</span>
                            <span className={active.includes(i) ? s.item_text : s.item_text_done}>{i.text}</span>
                            <span className={i.status === "error" ? s.status_error : s.status} title={i.error}>
                                {T.status[i.status]}{i.error && `: ${i.error}`}
                            </span>
                            {i.status === "playing" && (
                                <button type="button" className={s.skip} onClick={() => call("skip")}>{T.skip}</button>
                            )}
                        </li>
                    );
                })}
            </ul>
        </section>
    );
};

/** 手入力はボイチェン (無ければ最初のルート) の声と出力先で読む */
const SpeakBar = ({ routes }) => {
    const T = useT();
    const call = useCall();
    const [text, setText] = useState("");
    const route = routes.find((r) => r.id === "voice_changer") ?? routes[0];
    const submit = async (e) => {
        e.preventDefault();
        if (!route || !text.trim()) return;
        await call("speak", { text, routeId: route.id });
        setText("");
    };
    return (
        <form className={s.speak} onSubmit={submit}>
            <label htmlFor="speak_text" className={c.visually_hidden}>{T.speak_label}</label>
            <input id="speak_text" className={s.speak_input} value={text} onChange={(e) => setText(e.target.value)}
                placeholder={T.speak_placeholder(route ? routeName(route, T) : "")} />
            <button type="submit" className={c.primary} disabled={!text.trim()}>{T.speak}</button>
            <button type="button" className={c.danger} onClick={() => call("stop_all")} aria-label={T.stop_all}>{T.stop}</button>
        </form>
    );
};
