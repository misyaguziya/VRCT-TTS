/**
 * 選択欄 (select) のキー操作を今までの Chromium の動きに戻す。appearance: base-select (controls.module.css) にすると変わってしまう点だけ:
 *  1. 閉じている選択欄の ↑↓←→・PageUp/Down・Home・End・文字入力 (先頭一致) は、一覧を開かずに値が変わる (change が 1 回)。
 *     Shift / Ctrl / Meta 付きの移動は何もしない (従来の Chromium は無視)。Alt+↑↓ は標準のまま (一覧が開く)。IME の変換中は触らない
 *  2. 開いた一覧の Tab / Shift+Tab は、焦点の項目で確定して一覧を閉じる。焦点は選択欄に残す (従来の Chromium は Enter と同じ確定・閉じる処理で Tab を消費する)
 * base-select が使えない WebView2 では何もしない (ネイティブの動きのまま)。全部の select は同じ見た目 (select.field) なので、ここ 1 か所で受ける。
 */
const STEP = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 };
const PAGE = 3; // PageUp / PageDown: ネイティブ (Chrome の menulist) と同じく、optgroup の見出しも 1 項目と数えて 3 つぶん (端で止まる)
const MOVE = new Set([...Object.keys(STEP), "PageDown", "PageUp", "Home", "End"]);
let typed = "", typedAt = 0, typedFor = null; // 文字検索の状態 (どの欄の・いつ)。欄を離れたら捨てる

const choose = (select, index) => {
    if (!(index >= 0) || index === select.selectedIndex) return;
    select.selectedIndex = index;
    select.dispatchEvent(new Event("input", { bubbles: true }));
    select.dispatchEvent(new Event("change", { bubbles: true }));
};

const enabled = (select) => [...select.options].map((o, i) => (o.matches(":disabled") ? -1 : i)).filter((i) => i >= 0);

const onKeyDown = (e) => {
    if (e.defaultPrevented || e.isComposing || e.keyCode === 229) return; // IME の変換中は触らない
    const t = e.target;
    if (t instanceof HTMLOptionElement) { // 開いた一覧の中
        const select = t.closest("select");
        if (e.key === "Tab" && !e.ctrlKey && !e.altKey && !e.metaKey && select?.matches(":open") && !t.matches(":disabled")) {
            choose(select, t.index); // 一覧は Tab の標準の動きで閉じ、焦点は選択欄に戻る (base-select の標準)
        }
        return;
    }
    if (!(t instanceof HTMLSelectElement) || t.disabled || t.matches(":open")) return;
    if (MOVE.has(e.key)) {
        if (e.altKey && !e.ctrlKey && !e.metaKey) return; // Alt+↑↓: 標準 (一覧を開く)
        if (e.shiftKey || e.ctrlKey || e.altKey || e.metaKey) { e.preventDefault(); return; } // 修飾キー付きの移動は無視 (一覧も開かない)
    } else if (e.ctrlKey || e.altKey || e.metaKey) return;
    const ok = enabled(t);
    if (!ok.length) return;
    const at = ok.indexOf(t.selectedIndex);
    let to;
    if (e.key === "PageDown" || e.key === "PageUp") {
        const dir = e.key === "PageDown" ? 1 : -1;
        const items = [...t.querySelectorAll("option, optgroup")]; // 見出しを含む表示順
        const okItem = (el) => el instanceof HTMLOptionElement && !el.matches(":disabled");
        let i = Math.min(items.length - 1, Math.max(0, items.indexOf(t.options[t.selectedIndex]) + PAGE * dir));
        while (i >= 0 && i < items.length && !okItem(items[i])) i += dir;
        if (i < 0 || i >= items.length) { i = Math.min(items.length - 1, Math.max(0, i)); while (i >= 0 && i < items.length && !okItem(items[i])) i -= dir; }
        to = items[i]?.index;
    } else if (e.key in STEP) to = ok[Math.min(ok.length - 1, Math.max(0, at < 0 ? (STEP[e.key] > 0 ? 0 : ok.length - 1) : at + STEP[e.key]))];
    else if (e.key === "Home") to = ok[0];
    else if (e.key === "End") to = ok.at(-1);
    else if (e.key.length === 1) { // 先頭一致: 同じ文字の連打は次の候補へ、続けて打てば文字列で探す (1 秒空く・別の欄へ移るとやり直し)。検索の途中の空白は文字として足す
        const now = e.timeStamp;
        const live = typedFor === t && typed && now - typedAt <= 1000;
        if (e.key === " " && !live) return; // 検索中でない空白は標準 (一覧を開く)
        typed = live ? typed + e.key.toLowerCase() : e.key.toLowerCase();
        typedAt = now;
        typedFor = t;
        const same = [...typed].every((ch) => ch === typed[0]);
        const label = (i) => t.options[i].text.trim().toLowerCase();
        const order = same ? [...ok.slice(at + 1), ...ok.slice(0, at + 1)] : [...ok.slice(Math.max(at, 0)), ...ok.slice(0, Math.max(at, 0))];
        to = order.find((i) => label(i).startsWith(same ? typed[0] : typed));
        if (to === undefined) { e.preventDefault(); return; }
    } else return; // Enter / Tab / Esc などは標準の動き
    e.preventDefault();
    choose(t, to);
};

export const installSelectKeys = () => {
    if (!CSS.supports("appearance", "base-select")) return;
    document.addEventListener("keydown", onKeyDown);
    document.addEventListener("focusout", () => { typed = ""; typedFor = null; }); // 欄を離れたら文字検索を捨てる
};
