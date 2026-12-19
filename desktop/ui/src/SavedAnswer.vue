<script setup lang="ts">
import { ref } from "vue";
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
const status = ref("");
let generation = 0;
const beforePrevious = ref(false);
defineExpose({ select: (cursor: number[]) => open(null, cursor) });
async function open(before: number[] | null = null, cursor?: number[]) {
  const turn = ++generation;
  item.value = null;
  status.value = "正在核对本机回执…";
  if (!dialog.value?.open) dialog.value?.showModal();
  try {
    const saved = cursor
      ? await invoke<Saved>("selected_answer", { cursor })
      : await invoke<Saved | null>("latest_answer", { before });
    if (turn !== generation) return;
    beforePrevious.value = before !== null || !!cursor;
    item.value = saved;
    status.value = saved ? "" : "暂无已保存的文本结果";
  } catch {
    if (turn === generation)
      status.value = "无法核对本机结果，未重新调用模型。";
  }
}
function clear() {
  generation++;
  item.value = null;
}
</script>
<template>
  <button data-saved @click="open()">上次文本结果</button>
  <dialog ref="dialog" aria-labelledby="saved-title" @close="clear">
    <div class="top">
      <h2 id="saved-title">本机文本结果</h2>
      <button @click="dialog?.close()">关闭</button>
    </div>
    <p v-if="status" role="status">{{ status }}</p>
    <template v-if="item">
      <strong
        >{{ item.tool }} ·
        {{ item.pending ? "回执待同步" : "回执已送达" }}</strong
      >
      <p>
        项目 {{ item.project }}<br />工单 {{ item.ticket }}<br />请求
        {{ item.request }}
      </p>
      <button v-if="item.older" data-older @click="open(item.cursor)">
        更早一条
      </button>
      <button v-if="beforePrevious" @click="open()">回到最新</button>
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
