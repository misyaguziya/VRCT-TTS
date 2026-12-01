import { getCurrentWindow } from "@tauri-apps/api/window";
import { useT } from "../../store.js";
import s from "./TitleBar.module.css";

/** decorations: false の自前タイトルバー。`onBack` があれば左に戻るボタン */
export const TitleBar = ({ title, onBack }) => {
    const T = useT();
    const win = getCurrentWindow();
    return (
        <header className={s.bar} data-tauri-drag-region>
            <div className={s.title} data-tauri-drag-region>
                {onBack && <button type="button" className={s.back} onClick={onBack} aria-label={T.back_to_main}>←</button>}
                <span data-tauri-drag-region>{title ?? T.app_name}</span>
            </div>
            <div className={s.buttons}>
                <button type="button" className={s.button} onClick={() => win.minimize()} aria-label={T.minimize}>—</button>
                <button type="button" className={s.close} onClick={() => win.close()} aria-label={T.close}>✕</button>
            </div>
        </header>
    );
};
