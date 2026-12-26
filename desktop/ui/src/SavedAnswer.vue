<script setup lang="ts">
import { ui } from "./i18n";
import { ref, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
type Saved = {
  cursor: number[];
  older: boolean;
  request: string;
  project: string;
  ticket: string;
  tool: string;
  pending: boolean;
  answer: string;
};
const dialog = ref<HTMLDialogElement>();
const item = ref<Saved | null>(null);
const status = ref<"receiptChecking" | "receiptMissing" | "receiptError" | "">("");
let generation = 0;
const beforePrevious = ref(false);
defineExpose({ select: (cursor: number[]) => open(null, cursor) });
async function open(before: number[] | null = null, cursor?: number[]) {
  if (document.hidden) return;
  const turn = ++generation;
  item.value = null;
  status.value = "receiptChecking";
  if (!dialog.value?.open) dialog.value?.showModal();
  let deadline = 0;
  try {
    const saved = await Promise.race([
      cursor
        ? invoke<Saved>("selected_answer", { cursor })
        : invoke<Saved | null>("latest_answer", { before }),
      new Promise<never>((_, reject) => {
        deadline = window.setTimeout(reject, 6000);
      }),
    ]);
    if (turn !== generation) return;
    beforePrevious.value = before !== null || !!cursor;
    item.value = saved;
    status.value = saved ? "" : "receiptMissing";
  } catch {
    if (turn === generation)
      status.value = "receiptError";
  } finally {
    clearTimeout(deadline);
  }
}
function clear() {
  generation++;
  item.value = null;
  status.value = "";
}
function hide() {
  if (!document.hidden) return;
  clear();
  if (dialog.value?.open) dialog.value.close();
}
onMounted(() => document.addEventListener("visibilitychange", hide));
onUnmounted(() => {
  clear();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <dialog ref="dialog" aria-labelledby="saved-title" @close="clear">
    <div class="top">
      <h2 id="saved-title">{{ ui.savedTitle }}</h2>
      <button @click="dialog?.close()">{{ ui.close }}</button>
    </div>
    <p v-if="status" role="status">{{ ui[status] }}</p>
    <template v-if="item">
      <strong
        >{{ item.tool }} ·
        {{ item.pending ? ui.receiptPending : ui.receiptDelivered }}</strong
      >
      <p>
        {{ ui.project }} {{ item.project }}<br />{{ ui.ticket }} {{ item.ticket }}<br />{{ ui.request }}
        {{ item.request }}
      </p>
      <button v-if="item.older" data-older @click="open(item.cursor)">
        {{ ui.older }}
      </button>
      <button v-if="beforePrevious" @click="open()">{{ ui.latest }}</button>
      <pre data-restored>{{ item.answer }}</pre>
    </template>
  </dialog>
</template>
<style scoped>
dialog {
  width: min(680px, 85vw);
  max-height: 80vh;
  border: 1px solid #8794ab;
  border-radius: 14px;
  padding: 22px;
  background: #fff;
  color: #17233b;
}
dialog::backdrop {
  background: #14213d66;
}
.top {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
dialog button {
  color: #17233b;
}
dialog button:hover {
  color: white;
  background: #453260;
}
p {
  color: #485974;
  padding: 0;
  font-size: 13px;
  overflow-wrap: anywhere;
}
pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  font: inherit;
  line-height: 1.65;
}
</style>
