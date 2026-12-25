/**
 * 選択欄 (select) のキー操作を今までのネイティブ (Windows) の動きに戻す。appearance: base-select (controls.module.css) にすると変わってしまう 2 点だけ:
 *  1. 閉じている選択欄で ↑↓←→・PageUp/Down・Home・End・文字入力 (先頭一致) を押すと、一覧を開かずに値が変わる (change が 1 回)
 *  2. 開いた一覧で Tab / Shift+Tab を押すと、焦点の項目で確定して、次 / 前の部品へ移る
 * base-select が使えない WebView2 では何もしない (ネイティブの動きのまま)。全部の select は同じ見た目 (select.field) なので、ここ 1 か所で受ける。
 */
const STEP = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 };
const PAGE = 3; // PageUp / PageDown: ネイティブ (Chrome の menulist) と同じく、optgroup の見出しも 1 項目と数えて 3 つぶん (端で止まる)
const TABBABLE = "a[href], button, input, select, textarea, [tabindex]";
let typed = "", typedAt = 0;

const choose = (select, index) => {
    if (!(index >= 0) || index === select.selectedIndex) return;
    select.selectedIndex = index;
    select.dispatchEvent(new Event("input", { bubbles: true }));
    select.dispatchEvent(new Event("change", { bubbles: true }));
};

const enabled = (select) => [...select.options].map((o, i) => (o.matches(":disabled") ? -1 : i)).filter((i) => i >= 0);

const onKeyDown = (e) => {
    if (e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey) return;
    const t = e.target;
    if (t instanceof HTMLOptionElement) { // 開いた一覧の中
        const select = t.closest("select");
        if (e.key === "Tab" && select?.matches(":open")) {
            if (!t.matches(":disabled")) choose(select, t.index);
            // Tab の標準の動きで一覧は閉じて、焦点は選択欄に戻る (base-select の標準)。戻ったあとで次 / 前の部品へ送る
            setTimeout(() => {
                if (document.activeElement !== select) return;
                const all = [...document.querySelectorAll(TABBABLE)].filter((el) => !el.matches(":disabled") && !el.closest("[inert]") && el.tabIndex >= 0 && el.getClientRects().length);
                all[all.indexOf(select) + (e.shiftKey ? -1 : 1)]?.focus();
            }, 0);
        }
        return;
    }
    if (!(t instanceof HTMLSelectElement) || t.disabled || t.matches(":open")) return;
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
    else if (e.key.length === 1 && e.key !== " ") { // 先頭一致: 同じ文字の連打は次の候補へ、続けて打てば文字列で探す (1 秒空くとやり直し)
        const now = e.timeStamp;
        typed = now - typedAt > 1000 ? e.key.toLowerCase() : typed + e.key.toLowerCase();
        typedAt = now;
        const same = [...typed].every((ch) => ch === typed[0]);
        const label = (i) => t.options[i].text.trim().toLowerCase();
        const order = same ? [...ok.slice(at + 1), ...ok.slice(0, at + 1)] : [...ok.slice(Math.max(at, 0)), ...ok.slice(0, Math.max(at, 0))];
        to = order.find((i) => label(i).startsWith(same ? typed[0] : typed));
        if (to === undefined) { e.preventDefault(); return; }
    } else return; // Enter / Space / Tab / Esc などは標準の動き (開く・移る)
    e.preventDefault();
    choose(t, to);
};

export const installSelectKeys = () => {
    if (!CSS.supports("appearance", "base-select")) return;
    document.addEventListener("keydown", onKeyDown);
};
