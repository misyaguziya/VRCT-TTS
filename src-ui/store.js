import { atom, useAtom, useAtomValue, useSetAtom } from "jotai";
import { useCallback, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { TEXTS, osLanguage } from "./texts.js";

// get_state のスナップショット。event で部分更新する
export const appStateAtom = atom(null);
/** null = まだ取得していない */
export const devicesAtom = atom(null);
export const voiceModelsAtom = atom([]);
export const errorAtom = atom("");
/** "main" | "settings" | "setup" */
export const viewAtom = atom("main");
/** 設定で開いている項目 (メインのチップ・ヒントから直接開けるように atom に置く) */
export const settingsPageAtom = atom("connection");
/** download_progress event の最新値 `{ file, done, total }` */
export const progressAtom = atom(null);
/** Irodori の参照声 `{ id, name, consentAt }[]` */
export const refVoicesAtom = atom([]);

const LOG_CAP = 200;

/** 表示言語。config に無ければ OS のロケールから */
export const langAtom = atom((get) => get(appStateAtom)?.language || osLanguage());
/** 現在の言語の文言辞書 */
export const useT = () => TEXTS[useAtomValue(langAtom)] ?? TEXTS.en;

/** 既定の2ルートは、名前を変えていなければ表示言語で出す (config には作成時の日本語名が入っている) */
const DEFAULT_ROUTE_NAMES = { voice_changer: "ボイチェン", reader: "読み上げ" };
export const routeName = (route, T) =>
    DEFAULT_ROUTE_NAMES[route.id] !== undefined && (!route.name || route.name === DEFAULT_ROUTE_NAMES[route.id])
        ? T.route_names[route.id]
        : route.name;

/** invoke してエラー (Rust の `{ code, message }`) を errorAtom に出す。失敗時は undefined を返す */
export const useCall = () => {
    const setError = useSetAtom(errorAtom);
    return useCallback(async (cmd, args) => {
        try {
            setError("");
            return await invoke(cmd, args);
        } catch (e) {
            // 原文 (title) にはどの command かを残す
            setError(e?.code ? { ...e, message: `${cmd}: ${e.message}` } : `${cmd}: ${e}`);
        }
    }, [setError]);
};

/** route を楽観的に更新して保存する */
export const useSaveRoute = () => {
    const setState = useSetAtom(appStateAtom);
    const call = useCall();
    return useCallback((route) => {
        setState((s) => s && {
            ...s,
            routes: s.routes.some((r) => r.id === route.id) ? s.routes.map((r) => (r.id === route.id ? route : r)) : [...s.routes, route],
        });
        return call("save_route", { route })
            // 声が変わるとクレジットが変わる
            .then(() => invoke("get_state"))
            .then((snap) => setState((s) => s && { ...s, credits: snap.credits }))
            .catch(console.error);
    }, [setState, call]);
};

export const useDeleteRoute = () => {
    const setState = useSetAtom(appStateAtom);
    const call = useCall();
    return useCallback((id) => {
        setState((s) => s && { ...s, routes: s.routes.filter((r) => r.id !== id) });
        return call("delete_route", { id })
            .then(() => invoke("get_state"))
            .then((snap) => setState((s) => s && { ...s, routes: snap.routes, credits: snap.credits }))
            .catch(console.error);
    }, [setState, call]);
};

export const useSetLanguage = () => {
    const setState = useSetAtom(appStateAtom);
    const call = useCall();
    return useCallback((language) => {
        setState((s) => s && { ...s, language });
        return call("set_language", { language });
    }, [setState, call]);
};

/**
 * デバイス一覧: マウント時とウィンドウに戻ったときに取り直す。
 * ponytail: devices_changed event (OS 通知の購読) の代わり。抜き差しを即時に反映したくなったら Rust 側で通知する。
 */
export const useDevices = () => {
    const [devices, setDevices] = useAtom(devicesAtom);
    useEffect(() => {
        const refresh = () => invoke("list_devices").then(setDevices).catch(console.error);
        refresh();
        window.addEventListener("focus", refresh);
        return () => window.removeEventListener("focus", refresh);
    }, [setDevices]);
    return devices ?? [];
};

/** 設定の項目を開く (`page` = "connection" | "voices" | …) */
export const useOpenSettings = () => {
    const setView = useSetAtom(viewAtom);
    const setPage = useSetAtom(settingsPageAtom);
    return useCallback((page) => {
        setPage(page);
        setView("settings");
    }, [setView, setPage]);
};

/** 起動時に状態を取得し、Rust からの event を購読する */
export const useBackendSync = () => {
    const setState = useSetAtom(appStateAtom);
    const setModels = useSetAtom(voiceModelsAtom);
    const setProgress = useSetAtom(progressAtom);
    const setRefVoices = useSetAtom(refVoicesAtom);

    useEffect(() => {
        const refresh = async () => {
            setState(await invoke("get_state"));
            setModels(await invoke("list_voice_models").catch(() => []));
            setRefVoices(await invoke("list_reference_voices").catch(() => []));
        };

        const unlisten = Promise.all([
            listen("connection", (e) => setState((s) => s && { ...s, connection: e.payload })),
            // モデル読み込み完了で声一覧とクレジットが変わる
            listen("engine", (e) => {
                setState((s) => s && { ...s, engine: e.payload });
                if (e.payload.state !== "downloading") refresh();
            }),
            listen("download_progress", (e) => setProgress(e.payload)),
            // ローカル TTS (speech.cpp) の状態 `{ gpu, runtimeInstalled, engines: [{ model, state, message }], qwenSpeakers, supertonicVoices }`
            listen("speech", (e) => setState((s) => s && { ...s, speech: e.payload })),
            listen("log", (e) =>
                setState((s) => {
                    if (!s) return s;
                    const i = s.log.findIndex((x) => x.id === e.payload.id);
                    const log = i < 0 ? [...s.log, e.payload].slice(-LOG_CAP) : s.log.with(i, e.payload);
                    return { ...s, log };
                })
            ),
        ]);
        // 購読してから取得する (先に取得すると、その間に来た engine ready を取りこぼす)
        unlisten.then(refresh);
        return () => { unlisten.then((fns) => fns.forEach((f) => f())); };
    }, [setState, setModels, setProgress, setRefVoices]);
};

/** ローカル TTS のモデルの状態 (`model` = "qwen3-0.6b" | "irodori-mf" | "supertonic-3") */
export const speechEngine = (state, model) => state?.speech?.engines.find((e) => e.model === model) ?? { model, state: "notInstalled" };

/** 読み込み済みの声 (スタイル) を平らにした一覧 */
export const installedStyles = (models) =>
    models.filter((m) => m.installed).flatMap((m) => m.characters.flatMap((c) => c.styles.map((s) => ({ ...s, character: c.name }))));
