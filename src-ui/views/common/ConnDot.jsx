import { useT } from "../../store.js";
import s from "./ConnDot.module.css";

/** 接続状態の丸 + 文言 + URL */
export const ConnDot = ({ connection }) => {
    const T = useT();
    const host = connection.url.replace(/^wss?:\/\//, "");
    return (
        <div className={s.wrap} role="status">
            <span className={`${s.dot} ${s[connection.state]}`} aria-hidden="true" />
            <div className={s.text}>
                <span className={s.label}>{T.conn[connection.state]}</span>
                <span className={s.sub}>{host} · {T.conn_sub_auto}</span>
            </div>
        </div>
    );
};
