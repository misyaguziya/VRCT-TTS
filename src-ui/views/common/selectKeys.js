/**
 * 選択欄 (select) のキー操作を今までの Chromium の動き (従来のポップアップ。list_picker.js と popup-menu-key-operations) に戻す。
 * appearance: base-select (controls.module.css) にすると変わってしまう点だけを、ここ 1 か所で受ける。base-select が使えない WebView2 では何もしない。
 *
 * 閉じている選択欄:
 *  - ↑↓←→・PageUp/Down・Home・End・文字入力 (先頭一致): 一覧を開かずに値が変わる (change 1 回)。IME の変換中は触らない
 *  - Shift / Ctrl / Meta 付きの移動、Alt+←→ など: 何もしない (一覧も開かない)。Alt+↑↓ だけ標準 (一覧を開く)
 * 開いた一覧 (焦点は項目にある。矢印などで動かした項目は「仮の選択」で、閉じるときに確定する):
 *  - 一覧から焦点が出るとき (Esc・Tab・外を押す・Alt+↑↓): 動かした項目を確定する。マウスを載せただけの項目は確定しない (載せても焦点は動かない)
 *  - Tab / Shift+Tab: 確定して閉じ、焦点は選択欄に残す (Chromium の従来の一覧は Tab を Enter と同じに消費する)
 *  - Alt+↑↓: 確定して一覧を閉じる
 *  - Shift / Ctrl / Meta 付きの ↑↓・Home・End・PageUp/Down: 付かないときと同じに動かす (従来の一覧は修飾キーを見ない)
 *  - Space: 文字検索の途中でなければ何もしない (従来の一覧は Space で閉じない。base-select は選んで閉じてしまう)
 */
const STEP = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 };
const PAGE = 3; // PageUp / PageDown: ネイティブ (Chrome の menulist) と同じく、optgroup の見出しも 1 項目と数えて 3 つぶん (端で止まる)
const MOVE = new Set([...Object.keys(STEP), "PageDown", "PageUp", "Home", "End"]);
const VERTICAL = new Set(["ArrowDown", "ArrowUp", "PageDown", "PageUp", "Home", "End"]); // 開いた一覧で動かす (左右は従来の一覧でも動かない)
let typed = "", typedAt = 0, typedFor = null; // 文字検索の状態 (どの欄の・いつ)。欄を離れたら捨てる

const choose = (select, index) => {
    if (!(index >= 0) || index === select.selectedIndex) return;
    select.selectedIndex = index;
    select.dispatchEvent(new Event("input", { bubbles: true }));
    select.dispatchEvent(new Event("change", { bubbles: true }));
};

const enabled = (select) => [...select.options].map((o, i) => (o.matches(":disabled") ? -1 : i)).filter((i) => i >= 0);

/** key で動かす先の選択肢の番号 (from = 今の番号)。動かないキーなら undefined */
const target = (select, key, from) => {
    const ok = enabled(select);
    if (!ok.length) return undefined;
    const at = ok.indexOf(from);
    if (key === "PageDown" || key === "PageUp") {
        const dir = key === "PageDown" ? 1 : -1;
        const items = [...select.querySelectorAll("option, optgroup")]; // 見出しを含む表示順
        const okItem = (el) => el instanceof HTMLOptionElement && !el.matches(":disabled");
        let i = Math.min(items.length - 1, Math.max(0, items.indexOf(select.options[from]) + PAGE * dir));
        while (i >= 0 && i < items.length && !okItem(items[i])) i += dir;
        if (i < 0 || i >= items.length) { i = Math.min(items.length - 1, Math.max(0, i)); while (i >= 0 && i < items.length && !okItem(items[i])) i -= dir; }
        return items[i]?.index;
    }
    if (key in STEP) return ok[Math.min(ok.length - 1, Math.max(0, at < 0 ? (STEP[key] > 0 ? 0 : ok.length - 1) : at + STEP[key]))];
    if (key === "Home") return ok[0];
    if (key === "End") return ok.at(-1);
    return undefined;
};

/** 先頭一致: 同じ文字の連打は次の候補へ、続けて打てば文字列で探す (1 秒空く・別の欄へ移るとやり直し)。入力の大小は保って連打を判定し、候補とは大小を区別せず比べる。
 *  戻り値: 候補の番号 / null (一致なし) / undefined (検索に使えないキー)。検索の途中でない Space は undefined */
const search = (select, e, from) => {
    if (e.key.length !== 1) return undefined;
    const now = e.timeStamp;
    const live = typedFor === select && typed && now - typedAt <= 1000;
    if (e.key === " " && !live) return undefined;
    typed = live ? typed + e.key : e.key;
    typedAt = now;
    typedFor = select;
    const ok = enabled(select);
    const at = ok.indexOf(from);
    const same = [...typed].every((ch) => ch === typed[0]);
    const want = typed.toLowerCase();
    const order = same ? [...ok.slice(at + 1), ...ok.slice(0, at + 1)] : [...ok.slice(Math.max(at, 0)), ...ok.slice(0, Math.max(at, 0))];
    return order.find((i) => select.options[i].text.trim().toLowerCase().startsWith(same ? want[0] : want)) ?? null;
};

/** 開いた一覧を閉じる (base-select には閉じる API が無いので、一瞬 base-select を外して戻す。描画の前に戻るので見えない)。仮の選択の確定は呼ぶ側 */
const closePicker = (select) => {
    select.style.appearance = "auto";
    select.offsetHeight; // 反映させる (これで一覧が閉じる)
    select.style.appearance = "";
    select.focus();
};

const onKeyDown = (e) => {
    if (e.defaultPrevented || e.isComposing || e.keyCode === 229) return; // IME の変換中は触らない
    const t = e.target;
    const plainMod = !e.ctrlKey && !e.altKey && !e.metaKey;
    if (t instanceof HTMLOptionElement) { // 開いた一覧の中
        const select = t.closest("select");
        if (!select?.matches(":open")) return;
        if (e.key === "Tab" && plainMod) {
            if (!t.matches(":disabled")) choose(select, t.index); // 閉じるのと焦点が選択欄に戻るのは標準の動き
        } else if (e.altKey && (e.key === "ArrowDown" || e.key === "ArrowUp")) { // 従来の一覧は他の修飾キーが付いていても閉じる
            e.preventDefault();
            if (!t.matches(":disabled")) choose(select, t.index);
            closePicker(select);
        } else if (VERTICAL.has(e.key) && !e.altKey && (e.shiftKey || e.ctrlKey || e.metaKey)) { // 修飾キー付きでも、付かないときと同じに動かす
            e.preventDefault();
            const to = target(select, e.key, t.index);
            if (to !== undefined) { select.options[to].focus(); select.options[to].scrollIntoView({ block: "nearest" }); }
        } else if (e.key === " " && plainMod) {
            e.preventDefault();
            const to = search(select, e, t.index);
            if (typeof to === "number") { select.options[to].focus(); select.options[to].scrollIntoView({ block: "nearest" }); }
        } else if (e.key.length === 1 && plainMod) {
            search(select, e, t.index); // 検索そのものはブラウザーに任せる。続く Space を「検索の続き」と見分けるために、打った文字だけ覚える
        }
        return;
    }
    if (!(t instanceof HTMLSelectElement) || t.disabled || t.matches(":open")) return;
    if (MOVE.has(e.key)) {
        if (e.altKey && (e.key === "ArrowDown" || e.key === "ArrowUp")) return; // Alt+↑↓ だけ標準 (一覧を開く。従来の Chromium は他の修飾キーが付いていても開く)
        if (e.shiftKey || e.ctrlKey || e.altKey || e.metaKey) { e.preventDefault(); return; } // 修飾キー付きの移動は無視 (一覧も開かない)
    } else if (e.ctrlKey || e.altKey || e.metaKey) return;
    let to;
    if (MOVE.has(e.key)) to = target(t, e.key, t.selectedIndex);
    else {
        to = search(t, e, t.selectedIndex);
        if (to === undefined) return; // Enter / Space / Tab / Esc などは標準の動き
        if (to === null) { e.preventDefault(); return; }
    }
    e.preventDefault();
    choose(t, to);
};

/** 一覧から焦点が出るとき (Esc・外を押す・Tab ほか)、矢印や文字検索で動かした項目を確定する。項目から項目への移動 (矢印) は対象外。ポインターを載せただけでは焦点は動かないので確定しない */
const onFocusOut = (e) => {
    const o = e.target;
    const select = o instanceof HTMLOptionElement ? o.closest("select") : null;
    const next = e.relatedTarget;
    if (select && next instanceof HTMLOptionElement && next.closest("select") === select) return; // 項目から項目への移動
    typed = ""; typedFor = null; // 欄を離れたら文字検索を捨てる
    if (select && !o.matches(":disabled")) choose(select, o.index);
};

export const installSelectKeys = () => {
    if (!CSS.supports("appearance", "base-select")) return;
    document.addEventListener("keydown", onKeyDown);
    document.addEventListener("focusout", onFocusOut);
};
