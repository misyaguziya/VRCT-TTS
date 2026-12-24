import { useLayoutEffect } from "react";

// 画面を移ると、押したボタンが消えて焦点が body に落ちる。移る前に「次の画面で焦点を受ける場所」を印しておき、移った先で焦点を移す
// (起動直後の Main など、押して来たのではないときは印が無いので、焦点を奪わない)
let arrival = null;

export const markArrival = (name) => {
    arrival = name;
};

export const useArrivalFocus = (name, find) => {
    useLayoutEffect(() => {
        if (arrival !== name) return;
        arrival = null;
        find()?.focus();
    }, []); // eslint-disable-line react-hooks/exhaustive-deps
};
