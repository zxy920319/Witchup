<script setup lang="ts">
import { invoke } from "@tauri-apps/api/core";
import { ref, onMounted, onUnmounted } from "vue";

const count = ref<number>();
const checked = ref("");
const reading = ref(false);
const opening = ref(false);
const error = ref("");
let again = false;
async function refresh() {
  if (reading.value) { again = true; return; }
  reading.value = true;
  try {
    const { pending } = await invoke<{pending:number}>("worktree_manager", { action: "summary", values: [] });
    if (!Number.isSafeInteger(pending) || pending < 0) throw new Error();
    count.value = pending;
    checked.value = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  } catch {
    count.value = undefined;
    checked.value = "";
  } finally {
    reading.value = false;
    if (again) { again = false; void refresh(); }
  }
}
async function open() {
  if (opening.value) return;
  error.value = "";
  opening.value = true;
  try {
    await invoke("worktree_manager", { action: "window", values: ["pending"] });

  } catch { error.value = "无法打开工作区，请重试。"; }
  finally { opening.value = false; }
}
onMounted(() => { void refresh(); window.addEventListener("focus", refresh); });
onUnmounted(() => window.removeEventListener("focus", refresh));
</script>
<template>
  <div class="workspace-queue">
    <div role="status"><b>工作区待确认</b>
      <small>{{ reading ? "正在核对…" : checked ? checked + " 核对" : "尚未核对" }}</small>
    </div>
    <button v-if="!reading && count === undefined" class="inv-link" @click="refresh">重试</button>
    <button :class="count && !reading ? 'primary' : 'outline'" :disabled="opening" data-workspace-pending @click="open">
      {{ count === undefined || reading ? "查看待确认项" : "查看 " + count + " 项待确认" }} ↗
    </button>
    <span v-if="error" role="alert">{{ error }}</span>
  </div>
</template>
<style scoped>
.workspace-queue { display:flex; gap:12px; align-items:center; flex-wrap:wrap; padding:16px 0; border-bottom:1px solid var(--wu-divider); }
.workspace-queue div { margin-right:auto; }
.workspace-queue small { display:block; margin:4px 0 0; padding:0; color:#665974; }
.workspace-queue [role=alert] { color:#98352b; width:100%; }
</style>
