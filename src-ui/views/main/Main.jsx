import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useAtomValue } from "jotai";
import {
    appStateAtom, errorAtom, progressAtom, routeName, useCall, useDeleteRoute, useDevices, useOpenSettings, useSaveRoute, useT, voiceModelsAtom,
} from "../../store.js";
import { errorText, localizeError } from "../../texts.js";
import { Icon } from "../common/Icon.jsx";
import { markArrival, useArrivalFocus } from "../common/arrivalFocus.js";
import { ConnDot } from "../common/ConnDot.jsx";
import { EngineChip, SpeechChip } from "../common/EngineChip.jsx";
import { hasMonitor } from "../common/OutputsForm.jsx";
import {
    DeviceSelect, ErrorBox, Row, Segmented, StandaloneLanguageSelect, Switch, VoiceSelect, controls as c, setOutput, useVoiceHint, useVoiceLabel,
} from "../common/controls.jsx";
import s from "./Main.module.css";

const MSG_TYPES = ["SENT", "RECEIVED", "CHAT"];
/** 既定の2本 (ボイチェン・読み上げ) は消せない */
const BUILTIN_ROUTES = ["voice_changer", "reader"];

export const Main = () => {
    const T = useT();
    const state = useAtomValue(appStateAtom);
    const open = useOpenSettings();
    const openSettings = (page) => {
        markArrival("settings");
        open(page);
    };
    const gear = useRef(null);
    useArrivalFocus("main", () => gear.current); // 設定から戻ったら「設定」ボタンへ
    const error = useAtomValue(errorAtom);
    const devices = useDevices();
    // 展開して編集できるルートは同時に1つ (残りは1行のサマリ)
    const [expanded, setExpanded] = useState(null);
    return (
        <div className={s.page}>
            <header className={s.header}>
                <ConnDot connection={state.connection} onOpenSettings={() => openSettings("connection")} />
                <div className={s.header_right}>
                    <EngineChip engine={state.engine} short onClick={() => openSettings("voices")} />
                    <SpeechChip speech={state.speech} onClick={() => openSettings("voices")} />
                    <button type="button" ref={gear} className={s.gear} onClick={() => openSettings("connection")} aria-label={T.open_settings}>
                        <Icon name="settings" className={s.gear_icon} /><span className={s.gear_text}>{T.settings}</span>
                    </button>
                </div>
            </header>
            <UpdateBanner />
            <ScrollHint className={s.routes_wrap} scrollClassName={s.routes}>
                {state.routes.length === 0 && <p className={s.empty}>{T.routes_empty}</p>}
                {state.routes.map((r) => (
                    <RouteCard key={r.id} route={r} devices={devices} expanded={expanded === r.id}
                        onToggle={() => setExpanded((id) => (id === r.id ? null : r.id))} />
                ))}
                <AddRoute routes={state.routes} />
            </ScrollHint>
            <LogList log={state.log} routes={state.routes} />
            <footer className={s.footer}>
                <ErrorBox message={error} />
                <StandaloneLanguageSelect inline />
                <SpeakBar routes={state.routes} language={state.standaloneLanguage} />
                <div className={s.credits}>{state.credits.join(" / ")}</div>
            </footer>
        </div>
    );
};

// 更新の確認は起動中に1回だけ。「後で」も次の起動まで覚えておく (設定から戻るたびに Main が作り直されるため)
let updateCheck;
let updateDismissed = false;

/** 新しい版があれば知らせ、押すとダウンロード → SHA-256 検証 → インストーラー起動 → 再起動 (update.rs) */
const UpdateBanner = () => {
    const T = useT();
    const [info, setInfo] = useState(null);
    const [hidden, setHidden] = useState(updateDismissed);
    const [installing, setInstalling] = useState(false);
    const progress = useAtomValue(progressAtom);
    const [error, setError] = useState("");
    useEffect(() => {
        // 確認の失敗 (オフライン・開発版など) は知らせない
        (updateCheck ??= invoke("check_update").catch((e) => (console.warn("update check:", e), null))).then(setInfo);
    }, []);
    if (!info || hidden) return null;
    const install = async () => {
        setError("");
        setInstalling(true);
        try {
            await invoke("install_update");
        } catch (e) {
            setError(e);
            setInstalling(false);
        }
    };
    const mb = (n) => Math.round(n / 1e6);
    return (
        <section className={`${c.notice} ${s.update}`} aria-label={T.update_available(info.version)}>
            <div className={c.head}>
                <span>{installing ? T.update_installing : T.update_available(info.version)}</span>
                {!installing && (
                    <div className={c.actions}>
                        <button type="button" className={c.link} onClick={() => invoke("open_url", { url: info.url })}>{T.update_notes}</button>
                        <button type="button" className={c.ghost} onClick={() => { updateDismissed = true; setHidden(true); }}>{T.later}</button>
                        <button type="button" className={c.primary} onClick={install}>{T.update_now}</button>
                    </div>
                )}
            </div>
            {installing && progress && (
                <progress max={progress.total} value={progress.done} aria-label={T.update_installing} style={{ width: "100%" }} />
            )}
            {installing && progress && <span>{mb(progress.done)} / {mb(progress.total)} MB</span>}
            <ErrorBox message={error} />
        </section>
    );
};

/**
 * 縦にスクロールする領域。上下に続きがあるときだけ、その端にフェードと矢印の印を出す (最小窓でルートの一覧が途中で切れても、続きがあると分かるように)。
 * 続きの有無は data-more で CSS へ渡す (見た目だけ。スクロールはブラウザ標準: ホイール・矢印キー・Tab で行の中の部品へ移ると自動で見える位置へ)。
 */
const ScrollHint = ({ className, scrollClassName, children }) => {
    const ref = useRef(null);
    const [more, setMore] = useState("");
    useLayoutEffect(() => { // 最初の描画から印が出るように (useEffect だと 1 フレーム遅れる)
        const el = ref.current;
        const update = () => {
            const below = el.scrollHeight - el.scrollTop - el.clientHeight > 12; // 数 px の切れ (余白ぶん) では印を出さない: 印が最後の行の文字に重なって汚い
            const above = el.scrollTop > 2;
            setMore(below && above ? "both" : below ? "below" : above ? "above" : "");
        };
        const ro = new ResizeObserver(update);
        const watch = () => { // 窓の大きさに加え、中身 (ルートの行) の高さの変化も見る: 設定を開閉している間の高さの変化でも印が追従するように
            ro.disconnect();
            ro.observe(el);
            for (const child of el.children) ro.observe(child);
        };
        update();
        watch();
        el.addEventListener("scroll", update, { passive: true });
        const mo = new MutationObserver(() => { watch(); update(); });
        mo.observe(el, { childList: true, subtree: true });
        return () => {
            el.removeEventListener("scroll", update);
            ro.disconnect();
            mo.disconnect();
        };
    }, []);
    return (
        <div className={className} data-more={more}>
            <div ref={ref} className={scrollClassName}>{children}</div>
            <span className={s.more_top} aria-hidden="true"><Icon name="chevron" className={`${s.more_icon} ${s.more_icon_up}`} /></span>
            <span className={s.more_bottom} aria-hidden="true"><Icon name="chevron" className={s.more_icon} /></span>
        </div>
    );
};

const describe = (route, T) => T.route_desc(route.types.map((t) => T.msg_types[t] ?? t).join(T.msg_type_sep), route.types.join(", "));

/** 設定を開く・閉じるときの動き: 高さを 0 ↔ 中身の高さへ 220ms / cubic-bezier(0.3, 0.7, 0.2, 1) で (開くのも閉じるのも同じ)。
 *  参照: VRCT の VR キーボード設定の「下へ広がる選択欄」(vr/KeyboardSettings.jsx:173-185) = VrKeyboardWindow.module.scss の --motion_base: 220ms / --ease_move の grid-template-rows (開閉とも)。
 *  開いている最中にもう一度押したら、その場の高さから逆向きに動き直す (飛ばない)。prefers-reduced-motion のときは動かさず、開くのも閉じるのも即座。
 *  中身 (panel) は開いている間と閉じる動きの間だけ DOM にある。閉じる動きの間は inert (操作・Tab の対象にしない)。 */
const PANEL_MS = 220;
const PANEL_EASE = "cubic-bezier(0.3, 0.7, 0.2, 1)";
const SHUT = { height: "0px", paddingTop: "0px", paddingBottom: "0px", borderTopWidth: "0px", overflow: "hidden" };
/** 今の高さ・上下の余白・上の線 (動かしている最中ならその途中の値)。動く間だけ overflow: hidden */
const snap = (el) => {
    const cs = getComputedStyle(el);
    return { height: `${el.getBoundingClientRect().height}px`, paddingTop: cs.paddingTop, paddingBottom: cs.paddingBottom, borderTopWidth: cs.borderTopWidth, overflow: "hidden" };
};
const usePanelMotion = (expanded) => {
    const [mounted, setMounted] = useState(expanded);
    const [closing, setClosing] = useState(false);
    const ref = useRef(null);
    const run = useRef(null); // 動いている最中のアニメーション { a, target, open (開いたときの値) }
    if (expanded && !mounted) setMounted(true);
    const go = (el, from, to, ms, target, open) => {
        const a = el.animate([from, to], { duration: ms, easing: PANEL_EASE, fill: "both" });
        const st = { a, target, open };
        run.current = st;
        a.onfinish = () => { // fill: "both" で終わりの形を保っているので、開き終えたら外して元の (中身に合わせて伸び縮みする) 高さへ、閉じ終えたら外す
            if (run.current !== st) return;
            run.current = null;
            if (target === "open") a.cancel();
            else { setMounted(false); setClosing(false); }
        };
    };
    useLayoutEffect(() => {
        const el = ref.current;
        if (!el) return;
        const target = expanded ? "open" : "shut";
        if (window.matchMedia("(prefers-reduced-motion: reduce)").matches || typeof el.animate !== "function") {
            run.current?.a.cancel();
            run.current = null;
            setClosing(false);
            if (!expanded) setMounted(false);
            return;
        }
        setClosing(!expanded);
        const cur = run.current;
        if (cur) { // 動いている最中にもう一度押された: その場の高さから、逆向きの残りの距離ぶんだけ動き直す (reverse() は開始直後に反対の端へ飛ぶので使わない)
            if (cur.target === target) return;
            const from = snap(el);
            const to = target === "open" ? cur.open : SHUT;
            const ratio = Math.abs(parseFloat(from.height) - parseFloat(to.height)) / Math.max(1, parseFloat(cur.open.height));
            cur.a.onfinish = null;
            cur.a.cancel();
            go(el, from, to, Math.max(40, PANEL_MS * ratio), target, cur.open);
            return;
        }
        const open = snap(el);
        go(el, expanded ? SHUT : open, expanded ? open : SHUT, PANEL_MS, target, open);
    }, [expanded, mounted]);
    useEffect(() => () => { // カードが消えるとき (ルートの削除・画面を離れる): 動きと完了処理を外す
        const cur = run.current;
        if (cur) { cur.a.onfinish = null; cur.a.cancel(); run.current = null; }
    }, []);
    return { mounted, closing, ref };
};

/** 既定は1行のサマリ (名前・種別・声・出力先・オン/オフ)。押すと展開して編集する */
const RouteCard = ({ route, devices, expanded, onToggle }) => {
    const T = useT();
    const models = useAtomValue(voiceModelsAtom);
    const save = useSaveRoute();
    const remove = useDeleteRoute();
    const name = routeName(route, T);
    const voice = useVoiceLabel(route, models);
    const panelId = useId();
    const motion = usePanelMotion(expanded);
    const hint = useVoiceHint(route, models);
    const main = route.outputs[0];
    const output = main ? devices.find((d) => d.id === main)?.name ?? main : T.route_output_default;
    return (
        <section className={`${s.card} ${route.enabled ? s.on : s.off}`} aria-label={name}>
            <div className={s.summary_row}>
                <h2 className={s.summary_heading}>
                    {/* 名前の部分を押しても「設定」ボタンと同じに開く (マウス用)。キーボード・読み上げは「設定」ボタンが受けるので、ここは button にしない (Tab 停止と二重の読み上げを増やさない) */}
                    <span className={s.summary} onClick={onToggle}>
                        <Icon name={route.id === "voice_changer" ? "microphone" : "speaker"} className={s.route_icon} />
                        <span className={s.summary_main}>
                            <span className={s.summary_title}>
                                <span className={s.route_name} title={name}>{name}</span>
                                {route.types.map((t) => <span key={t} className={`${s.chip} ${s[`chip_${t}`]}`}>{T.log_chip[t]}</span>)}
                            </span>
                            <span className={s.summary_sub} title={`${voice} → ${output}`}>{voice} → {output}</span>
                        </span>
                    </span>
                </h2>
                <button type="button" className={s.open_btn} aria-label={`${T.settings} ${name}`} aria-expanded={expanded} aria-controls={expanded ? panelId : undefined}
                        onClick={onToggle} title={expanded ? undefined : T.route_expand_hint}>
                    <span>{T.settings}</span>
                    <Icon name="chevron" className={expanded ? s.chevron_open : s.chevron} />
                </button>
                <label className={s.switch_zone}>
                    <Switch checked={route.enabled} label={name} onChange={(enabled) => save({ ...route, enabled })} />
                    <span className={s.state} aria-hidden="true">{route.enabled ? T.route_on : T.route_off}</span>
                </label>
            </div>
            {motion.mounted && (
                <div id={panelId} ref={motion.ref} className={s.panel} inert={motion.closing ? "" : undefined}>
                    <div className={c.head}>
                        <span className={c.muted}>{describe(route, T)}</span>
                        {!BUILTIN_ROUTES.includes(route.id) && (
                            <button type="button" className={c.ghost} aria-label={T.delete_route(name)} onClick={() => remove(route.id)}>
                                {T.delete}
                            </button>
                        )}
                    </div>
                    <Row label={T.voice} desc={hint} variant="compact">{(id) => <VoiceSelect id={id} route={route} models={models} onSave={save} />}</Row>
                    <div className={c.row_compact}>
                        <div className={c.card_label}><span className={c.label}>{T.text_kind}</span></div>
                        <div className={c.control}>
                            <Segmented label={T.text_kind} value={route.text} onChange={(text) => save({ ...route, text })}
                                options={[["source", T.text_source], ["translation", T.text_translation]]} />
                        </div>
                    </div>
                    <Row label={T.output} variant="compact">{(id) => (
                        <DeviceSelect id={id} value={route.outputs[0] ?? ""} devices={devices} onChange={(v) => save(setOutput(route, 0, v))} />
                    )}</Row>
                    {hasMonitor(route) && (
                        <Row label={T.monitor} variant="compact">{(id) => (
                            <DeviceSelect id={id} value={route.outputs[1] ?? null} devices={devices} none={T.monitor_none}
                                onChange={(v) => save(setOutput(route, 1, v))} />
                        )}</Row>
                    )}
                </div>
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
    const opener = useRef(null);
    const closed = useRef(false);
    useEffect(() => { // 閉じたら、開いたボタンへ焦点を戻す (フォームごと消えて body に落ちないように)
        if (!open && closed.current) {
            closed.current = false;
            opener.current?.focus();
        }
    }, [open]);
    if (!open) {
        return <button type="button" ref={opener} className={s.add_route} onClick={() => setOpen(true)}><Icon name="add" />{T.add_route}</button>;
    }
    const toggle = (t) => setTypes((prev) => MSG_TYPES.filter((x) => (x === t ? !prev.includes(t) : prev.includes(x))));
    const base = routes.find((r) => r.id === "reader") ?? routes[0];
    const close = () => {
        closed.current = true;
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
        <form className={s.card_form} onSubmit={create} aria-label={T.add_route}
              onKeyDown={(e) => e.key === "Escape" && !e.defaultPrevented && !e.nativeEvent.isComposing && e.keyCode !== 229 && close()}>
            <Row label={T.route_name} variant="compact">{(id) => (
                <input id={id} className={c.input} value={name} placeholder={T.new_route} autoFocus
                    onChange={(e) => setName(e.target.value)} />
            )}</Row>
            <div className={c.row_compact} role="group" aria-label={T.route_types}>
                <div className={c.card_label}><span className={c.label}>{T.route_types}</span></div>
                <div className={`${c.control} ${s.checks}`}>
                    {MSG_TYPES.map((t) => (
                        <label key={t} className={c.check}>
                            <input type="checkbox" checked={types.includes(t)} onChange={() => toggle(t)} />
                            {T.msg_types[t]}
                        </label>
                    ))}
                </div>
            </div>
            <div className={c.actions}>
                <button type="button" className={c.ghost} onClick={close}>{T.cancel}</button>
                <button type="submit" className={c.primary} disabled={types.length === 0}>{T.create}</button>
            </div>
        </form>
    );
};

/** ログのチップ: VRCT の発話は種別 (LogItem.msgType)、手入力・試聴はルート名 */
const logChip = (item, routes, T) => {
    if (item.msgType) return { text: T.log_chip[item.msgType], cls: s[`chip_${item.msgType}`] };
    const r = routes.find((x) => x.id === item.routeId);
    return r ? { text: routeName(r, T), cls: s.chip_other } : { text: T.log_deleted_route, cls: s.chip_other };
};

/** 未完了 (待機・合成中・再生中) を古い順に上へ、終わったものを新しい順に下へ */
const LogList = ({ log, routes }) => {
    const T = useT();
    const call = useCall();
    const active = log.filter((i) => ["queued", "synthesizing", "playing"].includes(i.status));
    const finished = log.filter((i) => !active.includes(i)).reverse().slice(0, 50);
    const pending = active.filter((i) => i.status !== "playing").length;
    return (
        <section className={s.log_wrap} aria-label={T.log_title}>
            <div className={c.head}>
                <h2 className={s.log_title}>{T.log_title}</h2>
                <span className={s.small}>{T.log_pending(pending)}</span>
            </div>
            <ul className={s.log} aria-live="polite">
                {log.length === 0 && <li className={s.log_empty}>{T.log_empty}</li>}
                {[...active, ...finished].map((i) => {
                    const ch = logChip(i, routes, T);
                    return (
                        <li key={i.id} className={i.status === "playing" ? s.item_playing : s.item}>
                            <span className={`${s.chip} ${ch.cls}`} title={i.msgType ? undefined : ch.text}>{ch.text}</span>
                            <span className={s.item_body}>
                                <span className={active.includes(i) ? s.item_text : s.item_text_done}>{i.text}</span>
                                {i.error && <span className={s.item_error} title={errorText(i.error)}>{localizeError(i.error, T)}</span>}
                            </span>
                            {i.status === "playing" && <span className={s.level} aria-hidden="true"><i /><i /><i /></span>}
                            <span className={i.status === "error" ? s.status_error : s.status}>{T.status[i.status]}</span>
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
const SpeakBar = ({ routes, language }) => {
    const T = useT();
    const call = useCall();
    const [text, setText] = useState("");
    const route = routes.find((r) => r.id === "voice_changer") ?? routes[0];
    const submit = async (e) => {
        e.preventDefault();
        if (!route || !text.trim()) return;
        await call("speak", { text, routeId: route.id, language });
        setText("");
    };
    return (
        <form className={s.speak} onSubmit={submit}>
            <label htmlFor="speak_text" className={c.visually_hidden}>{T.speak_label}</label>
            <input id="speak_text" className={s.speak_input} value={text} onChange={(e) => setText(e.target.value)}
                placeholder={T.speak_placeholder(route ? routeName(route, T) : "")} />
            <button type="submit" className={c.primary} disabled={!text.trim()}><Icon name="speaker" />{T.speak}</button>
            <button type="button" className={c.danger} onClick={() => call("stop_all")} aria-label={T.stop_all}><Icon name="stop" />{T.stop}</button>
        </form>
    );
};
