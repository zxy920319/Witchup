import { createApp } from "vue";
import { createPinia } from "pinia";
import App from "./App.vue";
import "./style.css";
import "./workspace.css";
import { getCurrentWindow } from "@tauri-apps/api/window";
import Workspace from "./Workspace.vue";
createApp(getCurrentWindow().label === "worktrees" ? Workspace : App)
  .use(createPinia())
  .mount("#app");
