<script setup lang="ts">
import BindingStatus from "./BindingStatus.vue";

import VolumeSnapshot from "./VolumeSnapshot.vue";
import { ref, computed, onBeforeUnmount } from "vue";
import { useInventory } from "./inventory";
const inventory = useInventory();
const dialog = ref<HTMLDialogElement>();
const titles = {
  inbox: "需处理",

  help: "键盘快捷键",
};
type Page = keyof typeof titles;
const page = ref<Page>("inbox");
const emit = defineEmits<{ tasks: [request?: string] }>();
const now = ref(0);
let timer = 0;
onBeforeUnmount(() => clearInterval(timer));
const summary = computed(() => {
  const age = Math.max(Date.now(), now.value) - inventory.lastSnapshotAt;
  if (age < 0 || age > 4000) return null;
  const s = inventory.state;
  const cards = [s.proposal, ...(s.batch ?? []).map((b) => b.card)];
  const byRequest = new Map<string, string>();
  for (const card of cards) {
    if (!card) continue;
    if (
      ![
        "checking",
        "waiting",
        "review",
        "starting",
        "running",
        "stopping",
        "reconciling",
        "declined",
        "withdrawn",
        "stopped_pending",
        "stopped",
        "proposed",
        "change_review",
        "applying",
        "applied",
        "unknown",
      ].includes(card.phase)
    )
      return null;
    const old = byRequest.get(card.request);
    if (!card.request || (old && old !== card.phase)) return null;
    byRequest.set(card.request, card.phase);
  }
  const phases = [...byRequest.values()];
  return {
    entries: [...byRequest].filter(([, p]) =>
      ["review", "change_review", "unknown", "stopped_pending"].includes(p),
    ),
    pending: phases.filter((p) => p === "review" || p === "change_review")
      .length,
    running: phases.filter((p) => p === "running").length,
    starting: phases.filter((p) => p === "starting").length,
    stopping: phases.filter((p) => p === "stopping").length,
    applying: phases.filter((p) => p === "applying").length,
    checking: phases.filter(
      (p) => p === "checking" || p === "waiting" || p === "reconciling",
    ).length,
    unknown: phases.filter((p) => p === "unknown" || p === "stopped_pending")
      .length,
  };
});
const showing = ref(false);
let origin: HTMLElement | null = null;
function open(next: Page) {
  if (!dialog.value || dialog.value.open) return;
  origin =
    document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null;
  page.value = next;
  showing.value = true;
  now.value = Date.now();
  clearInterval(timer);
  timer = window.setInterval(() => {
    now.value = Date.now();
  }, 500);
  dialog.value.showModal();
}
function restore() {
  showing.value = false;
  clearInterval(timer);
  if (origin?.isConnected) origin.focus();
  origin = null;
}
function tasks(request?: string) {
  origin = null;
  dialog.value?.close();
  emit("tasks", request);
}
defineExpose({ open });
</script>
<template>
  <dialog ref="dialog" aria-labelledby="desk-title" @close="restore">
    <header>
      <h2 id="desk-title">{{ titles[page] }}</h2>
      <button class="outline" autofocus @click="dialog?.close()">关闭</button>
    </header>
    <template v-if="page === 'help'">
      <dl>
        <dt>F1</dt>
        <dd>打开快捷键帮助</dd>
        <dt>Alt + Home</dt>
        <dd>查看需处理</dd>
        <dt>Ctrl + Shift + E</dt>
        <dd>打开设置</dd>
        <dt>Ctrl + F</dt>
        <dd>筛选当前文件或受托任务</dd>
        <dt>Enter</dt>
        <dd>打开聚焦项或展开清理建议</dd>
        <dt>↑ / ↓</dt>
        <dd>切换目录或文件</dd>
        <dt>Backspace</dt>
        <dd>在目录列表中返回上一级</dd>
        <dt>Esc</dt>
        <dd>关闭弹窗、收起建议或清空当前搜索</dd>
      </dl>
    </template>
    <template v-else>
      <p v-if="inventory.state.failure || !summary" role="status">
        当前状态待核对 ·
        {{
          inventory.state.failure
            ? "读取失败，请重试"
            : inventory.lastSnapshotAt
              ? "记录已过期或不一致"
              : "正在读取本机记录"
        }}
      </p>
      <template v-else>
        <p>
          本机受托请求 · 待审批 {{ summary.pending }} · 运行中
          {{ summary.running }} · 待核对 {{ summary.unknown }}
          <span v-if="summary.starting"> · 启动中 {{ summary.starting }}</span>
          <span v-if="summary.stopping"> · 停止中 {{ summary.stopping }}</span>
          <span v-if="summary.applying"> · 写入中 {{ summary.applying }}</span>
          <span v-if="summary.checking">
            · 等待或核对中 {{ summary.checking }}</span
          >
        </p>
        <p>
          文件盘点 · {{ inventory.state.busy ? "处理中" : "空闲" }} ·
          {{ inventory.state.paused ? "已暂停" : "未暂停" }}
        </p>
      </template>
      <template v-if="summary && !inventory.state.failure">
        <button
          class="outline"
          v-for="[id, phase] in summary.entries"
          :key="id"
          @click="tasks(id)"
        >
          {{
            phase === "review"
              ? "查看运行任务"
              : phase === "change_review"
                ? "检查修改"
                : "核对结果"
          }}
          · {{ id }}
        </button>
      </template>
      <button
        v-if="!summary || inventory.state.failure"
        class="outline"
        @click="inventory.refresh(true)"
      >
        重新读取本机记录
      </button>
      <BindingStatus
        v-if="page === 'inbox' && summary && !inventory.state.failure"
      />
      <p>
        只统计本机最近一次收到的任务卡片。未同步的任务不计入。远端待办尚未核对。
      </p>
      <VolumeSnapshot v-if="showing && page === 'inbox'" />
      <button class="outline" @click="tasks()">打开任务中心</button>
    </template>
  </dialog>
</template>
<style scoped>
dialog {
  width: min(490px, 90vw);
  border: 0;
  border-radius: 16px;
  padding: 24px;
  color: inherit;
}
dialog::backdrop {
  background: #21183466;
}
h2 {
  font-size: 20px;
  margin: 0;
}
dl {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: 12px;
}
dt {
  font-weight: 600;
  color: #543794;
}
dd {
  margin: 0;
}
</style>
