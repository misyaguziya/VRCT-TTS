import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useT } from "../../store.js";
import appIcon from "../../../src-tauri/icons/128x128.png?inline";
import { Icon } from "./Icon.jsx";
import s from "./TitleBar.module.css";

export const TitleBar = ({ title }) => {
    const T = useT();
    const [win] = useState(getCurrentWindow);
    const [maximized, setMaximized] = useState(false);

    useEffect(() => {
        let active = true;
        const refresh = () => win.isMaximized().then((value) => {
            if (active) setMaximized(value);
        }).catch(console.error);
        refresh();
        window.addEventListener("resize", refresh);
        return () => {
            active = false;
            window.removeEventListener("resize", refresh);
        };
    }, [win]);

    const sizeLabel = maximized ? T.restore_window : T.maximize;
    return (
        <header className={s.bar} data-tauri-drag-region>
            <span className={s.title} data-tauri-drag-region>
                <img className={s.logo} src={appIcon} alt="" draggable={false} />
                {title ?? T.app_name}
            </span>
            <div className={s.buttons}>
                <button type="button" className={s.button} onClick={() => win.minimize()} aria-label={T.minimize} title={T.minimize}>
                    <Icon name="minimize" className={s.line} />
                </button>
                <button type="button" className={s.button} onClick={() => win.toggleMaximize()} aria-label={sizeLabel} title={sizeLabel}>
                    <Icon name={maximized ? "restore" : "maximize"} className={s.square} />
                </button>
                <button type="button" className={s.close} onClick={() => win.close()} aria-label={T.close} title={T.close}>
                    <Icon name="close" className={s.x_mark} />
                </button>
            </div>
        </header>
    );
};
