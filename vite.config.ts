import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const env =
  (globalThis as { process?: { env?: Record<string, string | undefined> } })
    .process?.env ?? {};
const isTauriDev = Boolean(env.TAURI_ENV_PLATFORM);

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    host: env.TAURI_DEV_HOST || (isTauriDev ? "127.0.0.1" : "0.0.0.0"),
    port: Number(env.PORT) || 1420,
    strictPort: isTauriDev,
    hmr: env.DISABLE_HMR === "true" ? false : undefined,
  },
  test: {
    environment: "jsdom",
    globals: true,
  },
});
