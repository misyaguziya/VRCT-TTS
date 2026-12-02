import { useLayoutEffect, useRef } from "react";

/** 新しいパネルだけを動かし、連続して移動したときは前のアニメーションを取り消す。 */
export const useNavigationMotion = (position, axis = "x") => {
    const panel = useRef(null);
    const previous = useRef(position);

    useLayoutEffect(() => {
        const from = previous.current;
        previous.current = position;
        if (from === position || !panel.current || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;

        const vertical = axis === "y";
        const offset = Math.sign(position - from) * (vertical ? 8 : 16);
        const animation = panel.current.animate([
            { opacity: 0.55, transform: vertical ? `translateY(${offset}px)` : `translateX(${offset}px)` },
            { opacity: 1, transform: "none" },
        ], { duration: vertical ? 150 : 180, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" });
        return () => animation.cancel();
    }, [position, axis]);

    return panel;
};
