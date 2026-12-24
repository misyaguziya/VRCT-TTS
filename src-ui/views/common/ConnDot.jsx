import { useT } from "../../store.js";
import s from "./ConnDot.module.css";

/** 接続状態の丸 + 文言 + URL。`onOpenSettings` があれば、つながらないときにヒントと接続設定への導線を出す (メイン。ヒントはヘッダの別の行に全幅で置く) */
export const ConnDot = ({ connection, onOpenSettings }) => {
    const T = useT();
    const host = connection.url.replace(/^wss?:\/\//, "");
    const hint = onOpenSettings && T.conn_hint[connection.state];
    return (
        <>
            <div className={s.wrap}>
                <span className={`${s.dot} ${s[connection.state]}`} aria-hidden="true" />
                <div className={s.text}>
                    <span className={s.label} role="status">{T.conn[connection.state]}</span>
                    <span className={s.sub}>{host}{connection.state !== "forbidden" && connection.state !== "disconnected" && ` · ${T.conn_sub_auto}`}</span>
                </div>
            </div>
            {hint && (
                <p className={s.hint}>
                    {hint}{" "}
                    <button type="button" className={s.link} onClick={onOpenSettings}>{T.conn_settings}</button>
                </p>
            )}
        </>
    );
};
