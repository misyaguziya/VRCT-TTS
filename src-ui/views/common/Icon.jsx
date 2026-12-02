import s from "./controls.module.css";

// Windows の Segoe Fluent Icons / Segoe MDL2 Assets に共通のグリフ。
const glyphs = {
    settings: "\uE713", link: "\uE71B", microphone: "\uE720", book: "\uE82D",
    headphones: "\uE7F6", display: "\uE7F4", info: "\uE946", speaker: "\uE767",
    back: "\uE72B", forward: "\uE72A", chevron: "\uE76C", add: "\uE710",
    play: "\uE768", stop: "\uE71A", download: "\uE896", check: "\uE73E",
};

export const Icon = ({ name, className }) => (
    <span className={className ? `${s.icon} ${className}` : s.icon} aria-hidden="true">{glyphs[name]}</span>
);
