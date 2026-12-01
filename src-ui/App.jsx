import { useEffect } from "react";
import { useAtom, useAtomValue } from "jotai";
import { appStateAtom, langAtom, useBackendSync, viewAtom } from "./store.js";
import { TitleBar } from "./views/common/TitleBar.jsx";
import { Main } from "./views/main/Main.jsx";
import { Settings } from "./views/settings/Settings.jsx";
import { Setup } from "./views/setup/Setup.jsx";

export const App = () => {
    useBackendSync();
    const state = useAtomValue(appStateAtom);
    const [view, setView] = useAtom(viewAtom);
    const engineState = state?.engine.state;
    const lang = useAtomValue(langAtom);

    useEffect(() => {
        document.documentElement.lang = lang;
    }, [lang]);

    // エンジン (onnxruntime / 辞書 / VVM) が無ければ初回セットアップへ
    useEffect(() => {
        if (engineState === "notInstalled") setView("setup");
    }, [engineState, setView]);

    if (!state) return <TitleBar />;
    if (view === "setup") return <Setup />;
    if (view === "settings") return <Settings />;
    return <Main />;
};
