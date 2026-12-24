import { useState } from "react";
import { useAtom } from "jotai";
import { appStateAtom, useCall, useT } from "../../store.js";
import { Row, controls as c } from "./controls.jsx";
import { ConnDot } from "./ConnDot.jsx";

export const ConnectionForm = () => {
    const T = useT();
    const [state, setState] = useAtom(appStateAtom);
    const call = useCall();
    const [url, setUrl] = useState(state.wsUrl);
    const [token, setToken] = useState("");
    const [saving, setSaving] = useState(false);
    const save = async (e) => {
        e.preventDefault();
        setSaving(true);
        const saved = await call("set_connection", { url, token: token || null });
        setSaving(false);
        if (saved) {
            setState((prev) => ({ ...prev, wsUrl: saved.wsUrl, hasToken: saved.hasToken }));
            setUrl(saved.wsUrl);
            setToken("");
        }
    };
    return (
        <form className={c.box} onSubmit={save}>
            <ConnDot connection={state.connection} />
            {state.connection.state === "forbidden" && <p className={c.warning}>{T.errors.token_url}</p>}
            <Row label={T.ws_url}>{(id) => (
                <input id={id} className={c.input} value={url} onChange={(e) => setUrl(e.target.value)}
                    disabled={saving} spellCheck={false} placeholder="ws://127.0.0.1:2231" />
            )}</Row>
            <Row label={T.ws_token}>{(id) => (
                <input id={id} className={c.input} type="password" value={token} autoComplete="off" disabled={saving}
                    placeholder={state.hasToken ? T.token_set : T.token_none} onChange={(e) => setToken(e.target.value)} />
            )}</Row>
            <div className={c.actions}>
                <button type="button" className={c.ghost} disabled={saving} onClick={() => call("disconnect")}>{T.disconnect}</button>
                <button type="submit" className={c.primary} disabled={saving}>{T.save_connect}</button>
            </div>
        </form>
    );
};
