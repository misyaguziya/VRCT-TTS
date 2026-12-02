import { useEffect } from "react";
import { useAtom, useAtomValue } from "jotai";
import { appStateAtom, langAtom, useBackendSync, useT, viewAtom } from "./store.js";
import { TitleBar } from "./views/common/TitleBar.jsx";
import { useNavigationMotion } from "./views/common/useNavigationMotion.js";
import { Main } from "./views/main/Main.jsx";
import { Settings } from "./views/settings/Settings.jsx";
import { Setup } from "./views/setup/Setup.jsx";

const screens = { setup: Setup, main: Main, settings: Settings };
const screenOrder = Object.keys(screens);

export const App = () => {
    useBackendSync();
    const state = useAtomValue(appStateAtom);
    const [view, setView] = useAtom(viewAtom);
    const engineState = state?.engine.state;
    const lang = useAtomValue(langAtom);
    const T = useT();
    const Screen = screens[view];
    const screenRef = useNavigationMotion(screenOrder.indexOf(view));

    useEffect(() => {
        document.documentElement.lang = lang;
    }, [lang]);

    // エンジン (onnxruntime / 辞書 / VVM) が無ければ初回セットアップへ
    useEffect(() => {
        if (engineState === "notInstalled") setView("setup");
    }, [engineState, setView]);

    return (
        <>
            <TitleBar title={view === "settings" ? T.settings_title : T.app_name} />
            {state && <div className="app-view" ref={screenRef}><Screen /></div>}
        </>
    );
};
