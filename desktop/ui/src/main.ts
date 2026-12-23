import { createApp } from "vue";
import { createPinia } from "pinia";
import App from "./App.vue";
import "./style.css";
import "./workspace.css";
import { getCurrentWindow } from "@tauri-apps/api/window";
import Worktrees from "./Worktrees.vue";
createApp(getCurrentWindow().label === "worktrees" ? Worktrees : App)
  .use(createPinia())
  .mount("#app");
