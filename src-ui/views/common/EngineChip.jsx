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
