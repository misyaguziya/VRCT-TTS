import { useT } from "../../store.js";
import { localizeError } from "../../texts.js";
import s from "./EngineChip.module.css";

/**
 * 状態チップ。`onClick` があればボタン (メインのヘッダ: 設定の「声とエンジン」へ)、無ければ状態表示だけ。
 * `title` は理由 (エラー文など) を表示言語で。
 */
const Chip = ({ state, text, title, onClick }) => {
    const T = useT();
    return onClick ? (
        <button type="button" className={`${s.chip} ${s.button} ${s[state]}`} onClick={onClick}
            title={T.open_engine_settings(title ? `${text}: ${title}` : text)}>
            {text}
        </button>
    ) : (
        <span className={`${s.chip} ${s[state]}`} role="status" title={title}>{text}</span>
    );
};

/** VOICEVOX エンジン。`short` はメインのヘッダ用 (「内蔵」を省いて幅を詰める) */
export const EngineChip = ({ engine, onClick, short }) => {
    const T = useT();
    return (
        <Chip state={engine.state} onClick={onClick} title={engine.message && localizeError(engine.message, T)}
            text={`${short ? "VOICEVOX" : T.engine_prefix} · ${T.engine[engine.state]}`} />
    );
};

const preparingTitle = (engine, T) =>
    engine.message ? localizeError(engine.message, T) : ["loading", "warming"].includes(engine.state) ? T.speech_preparing : undefined;

/** 1 モデルの状態。`engine` = `{ model, state, message }` */
export const SpeechStateChip = ({ engine }) => {
    const T = useT();
    return <Chip state={engine.state} text={T.speech_state[engine.state]} title={preparingTitle(engine, T)} />;
};

/** 状態の重さ (いちばん重いものをまとめて出す) */
const RANK = ["ready", "downloading", "warming", "loading", "error", "unavailable"];

/** メイン: ローカル TTS のまとめ。使っているモデルが無ければ出さない */
export const SpeechChip = ({ speech, onClick }) => {
    const T = useT();
    const active = (speech?.engines ?? []).filter((e) => RANK.includes(e.state));
    if (active.length === 0) return null;
    const top = active.reduce((a, e) => (RANK.indexOf(e.state) > RANK.indexOf(a.state) ? e : a));
    return (
        <Chip state={top.state} onClick={onClick} title={preparingTitle(top, T)}
            text={`${T.speech_prefix} · ${T.speech_state[top.state]}`} />
    );
};
