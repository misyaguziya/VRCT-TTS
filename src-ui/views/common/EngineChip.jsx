import { useT } from "../../store.js";
import s from "./EngineChip.module.css";

export const EngineChip = ({ engine }) => {
    const T = useT();
    return (
        <span className={`${s.chip} ${s[engine.state]}`} role="status" title={engine.message}>
            {T.engine_prefix} · {T.engine[engine.state]}
        </span>
    );
};

/** 1 モデルの状態。`engine` = `{ model, state, message }` */
export const SpeechStateChip = ({ engine }) => {
    const T = useT();
    const preparing = engine.state === "loading" || engine.state === "warming";
    return (
        <span className={`${s.chip} ${s[engine.state]}`} role="status" title={engine.message ?? (preparing ? T.speech_preparing : undefined)}>
            {T.speech_state[engine.state]}
        </span>
    );
};

/** 状態の重さ (いちばん重いものをまとめて出す) */
const RANK = ["ready", "downloading", "warming", "loading", "error", "unavailable"];

/** メイン: ローカル TTS のまとめ。使っているモデルが無ければ出さない */
export const SpeechChip = ({ speech }) => {
    const T = useT();
    const active = (speech?.engines ?? []).filter((e) => RANK.includes(e.state));
    if (active.length === 0) return null;
    const top = active.reduce((a, e) => (RANK.indexOf(e.state) > RANK.indexOf(a.state) ? e : a));
    const preparing = top.state === "loading" || top.state === "warming";
    return (
        <span className={`${s.chip} ${s[top.state]}`} role="status" title={top.message ?? (preparing ? T.speech_preparing : undefined)}>
            {T.speech_prefix} · {T.speech_state[top.state]}
        </span>
    );
};
