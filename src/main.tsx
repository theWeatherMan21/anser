import React from "react";
import ReactDOM from "react-dom/client";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import App from "./App";
import { enterDemo } from "./lib/api";
import { runFolderSwitchProbe } from "./lib/probe-folder-switch";
import { AppErrorBoundary } from "./components/app-error-boundary";
import { ExternalMailWindow } from "./components/external-mail-window";
import "./index.css";
import { isWindows } from "./lib/platform";
import { initializeAppearance } from "./lib/theme";
import { installBackspaceGuard, trackPointerFocus } from "./lib/webview-keys";
document.documentElement.dataset.platform = isWindows() ? "windows" : "macos";
document.documentElement.dataset.desktop = String(isTauri());
installBackspaceGuard();
trackPointerFocus(document);
initializeAppearance();
// 无屏取样入口：只在 DEV 构建且主进程置了 ANSER_PROBE_AUTODEMO 时生效，
// 先进演示（合成 40 封长对话）再渲染。release 产物里这段被
// import.meta.env.DEV 消除，不含 __ANSER_PROBE_AUTO__。
async function startProbeDemo() {
  if (!import.meta.env.DEV || !isTauri()) return;
  try {
    const probe = await invoke<{
      auto?: boolean;
      folders?: boolean;
      tokens?: string[];
    }>("ui_probe");
    if (probe?.folders) {
      const tokens = Array.isArray(probe.tokens) ? probe.tokens : [];
      setTimeout(() => {
        void runFolderSwitchProbe(
          (line) => invoke("ui_probe_write", { line }),
          tokens,
        );
      }, 500);
    }
    if (!probe?.auto) return;
    (
      window as unknown as { __ANSER_PROBE_AUTO__?: boolean }
    ).__ANSER_PROBE_AUTO__ = true;
    enterDemo();
  } catch {
    // 取样失败不影响正常启动
  }
}

const label = isTauri() ? getCurrentWebviewWindow().label : "main";
const trackMainWindow =
  isTauri() &&
  label === "main" &&
  document.documentElement.dataset.platform === "macos";
function MainWindowReady() {
  React.useLayoutEffect(() => {
    if (trackMainWindow) {
      void invoke("main_window_ready").catch(console.error);
    }
  }, []);
  React.useEffect(() => {
    if (!trackMainWindow) return;
    let live = true;
    let frame = 0;
    const subscription = getCurrentWebviewWindow()
      .listen<number>("anser-main-window-resumed", ({ payload: id }) => {
        if (!live) return;
        cancelAnimationFrame(frame);
        frame = requestAnimationFrame(() => {
          frame = requestAnimationFrame(() => {
            void invoke("main_window_frame_sample", { id }).catch(
              console.error,
            );
          });
        });
      })
      .catch(console.error);
    return () => {
      live = false;
      cancelAnimationFrame(frame);
      void subscription.then((unlisten) => unlisten?.()).catch(console.error);
    };
  }, []);
  return null;
}
void startProbeDemo().finally(() => {
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <AppErrorBoundary>
        {label?.startsWith("external-mail-") ? <ExternalMailWindow /> : <App />}
      </AppErrorBoundary>
      <MainWindowReady />
    </React.StrictMode>,
  );
});
