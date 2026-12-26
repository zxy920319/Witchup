import { locale, syncLanguage } from "./i18n";
import { createApp, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { createPinia } from "pinia";
import App from "./App.vue";
import "./style.css";
import "./workspace.css";
import { getCurrentWindow } from "@tauri-apps/api/window";
import Workspace from "./Workspace.vue";
const stopSync = syncLanguage();
if (import.meta.hot) import.meta.hot.dispose(stopSync);
const isWorkspace = getCurrentWindow().label === "worktrees";
if (!isWorkspace) {
  const stopTraySync = watch(locale, (value) => {
    void invoke("set_deck_language", { locale: value }).catch(() => {
      console.warn("Native language sync unavailable");
    });
  }, { immediate: true });
  if (import.meta.hot) import.meta.hot.dispose(stopTraySync);
}
createApp(isWorkspace ? Workspace : App)
  .use(createPinia())
  .mount("#app");
