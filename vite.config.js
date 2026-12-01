import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri 用: ポート固定 (VRCT 本体の 1420 と被らないよう 1430)、Rust 側は監視しない
export default defineConfig({
    plugins: [react()],
    clearScreen: false,
    server: {
        port: 1430,
        strictPort: true,
        watch: { ignored: ["**/src-tauri/**", "**/spike/**"] },
    },
});
