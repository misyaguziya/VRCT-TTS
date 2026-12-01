import { useState } from "react";
import { useAtomValue } from "jotai";
import { appStateAtom, useCall, useT } from "../../store.js";
import { Row, controls as c } from "./controls.jsx";
import { ConnDot } from "./ConnDot.jsx";

export const ConnectionForm = () => {
    const T = useT();
    const state = useAtomValue(appStateAtom);
    const call = useCall();
    const [url, setUrl] = useState(state.wsUrl);
    const [token, setToken] = useState("");
    const save = async (e) => {
        e.preventDefault();
        await call("set_connection", { url, token: token || null });
        setToken("");
    };
    return (
        <form className={c.box} onSubmit={save}>
            <ConnDot connection={state.connection} />
            <Row label={T.ws_url}>{(id) => (
                <input id={id} className={c.input} value={url} onChange={(e) => setUrl(e.target.value)}
                    spellCheck={false} placeholder="ws://127.0.0.1:2231" />
            )}</Row>
            <Row label={T.ws_token}>{(id) => (
                <input id={id} className={c.input} type="password" value={token} autoComplete="off"
                    placeholder={state.hasToken ? T.token_set : T.token_none} onChange={(e) => setToken(e.target.value)} />
            )}</Row>
            <div className={c.actions}>
                <button type="button" className={c.ghost} onClick={() => call("disconnect")}>{T.disconnect}</button>
                <button type="submit" className={c.ghost}>{T.save_connect}</button>
            </div>
        </form>
    );
};
