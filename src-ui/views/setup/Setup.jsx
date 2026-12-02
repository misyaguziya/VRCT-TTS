// 初回セットアップ: 1 VRCT と接続 → 2 声を選ぶ (DL) → 3 出力先。エンジン未インストール時に表示する。
import { useEffect, useState } from "react";
import { useAtomValue, useSetAtom } from "jotai";
import { appStateAtom, errorAtom, installedStyles, useSaveRoute, useT, viewAtom, voiceModelsAtom } from "../../store.js";
import { useNavigationMotion } from "../common/useNavigationMotion.js";
import { Icon } from "../common/Icon.jsx";
import { ConnectionForm } from "../common/ConnectionForm.jsx";
import { VoiceModels } from "../common/VoiceModels.jsx";
import { OutputsForm } from "../common/OutputsForm.jsx";
import { ErrorBox, controls as c } from "../common/controls.jsx";
import s from "./Setup.module.css";

export const Setup = () => {
    const T = useT();
    const [step, setStep] = useState(0);
    const bodyRef = useNavigationMotion(step);
    const engine = useAtomValue(appStateAtom).engine;
    const error = useAtomValue(errorAtom);
    const [waiting, setWaiting] = useState(false);

    // DL 完了後、エンジンの読み込みが終わったら次へ
    useEffect(() => {
        if (waiting && engine.state === "ready") {
            setWaiting(false);
            setStep(2);
        }
    }, [waiting, engine.state]);

    const titles = [[T.setup1_title, T.setup1_desc], [T.setup2_title, T.setup2_desc], [T.setup3_title, T.setup3_desc]];
    return (
        <div className={s.page}>
            <div className={s.head}>
                <ol className={s.steps} aria-label={T.setup_steps_label}>
                    {T.setup_steps.map((name, i) => (
                        <li key={name} className={s.step} aria-current={i === step ? "step" : undefined}>
                            <span className={i <= step ? s.bar_on : s.bar} />
                            <span className={i === step ? s.step_name_on : s.step_name}>{i + 1} {name}</span>
                        </li>
                    ))}
                </ol>
                <div>
                    <h1 className={s.h1}>{titles[step][0]}</h1>
                    <p className={s.desc}>{titles[step][1]}</p>
                </div>
                <ErrorBox message={error} />
            </div>
            <div key={step} className={s.body} ref={bodyRef}>
                {step === 0 && <ConnectionForm />}
                {step === 1 && (
                    <VoiceModels initial={["0.vvm"]} downloadLabel={T.download_next} onDone={() => setWaiting(true)} />
                )}
                {step === 2 && <><FixVoices /><OutputsForm withVolume={false} /></>}
            </div>
            <Nav step={step} setStep={setStep} engineReady={engine.state === "ready"} />
        </div>
    );
};

const Nav = ({ step, setStep, engineReady }) => {
    const T = useT();
    const setView = useSetAtom(viewAtom);
    return (
        <div className={s.nav}>
            {step > 0 && <button type="button" className={c.secondary} onClick={() => setStep(step - 1)}><Icon name="back" />{T.prev}</button>}
            {step === 0 && <button type="button" className={c.primary} onClick={() => setStep(1)}>{T.next}<Icon name="forward" /></button>}
            {/* 2 は VoiceModels の「ダウンロードして次へ」で進む。インストール済みなら DL せず進める */}
            {step === 1 && engineReady && <button type="button" className={c.primary} onClick={() => setStep(2)}>{T.next}<Icon name="forward" /></button>}
            {step === 2 && <button type="button" className={c.primary} onClick={() => setView("main")}><Icon name="check" />{T.finish}</button>}
        </div>
    );
};

/** 既定の声 (0.vvm のずんだもん) を DL しなかったとき、ルートの声をインストール済みの最初の声に寄せる */
const FixVoices = () => {
    const routes = useAtomValue(appStateAtom).routes;
    const models = useAtomValue(voiceModelsAtom);
    const save = useSaveRoute();
    useEffect(() => {
        const styles = installedStyles(models);
        if (styles.length === 0) return;
        for (const r of routes) {
            if (r.voice.engine === "voicevox" && !styles.some((st) => st.id === r.voice.styleId)) {
                save({ ...r, voice: { engine: "voicevox", styleId: styles[0].id } });
            }
        }
    }, [routes, models, save]);
    return null;
};
