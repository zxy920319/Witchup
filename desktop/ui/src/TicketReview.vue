<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
const labels = {
  evidence: "原文依据",
  issues: "问题",
  impact: "影响",
  suggestions: "建议",
  unverified: "尚未验证",
};
type Review = {
  review: string;
  version: string;
  model: string;
  at: number;
  report: Record<keyof typeof labels, string[]>;
};
const input = ref(""),
  items = ref<Review[]>([]),
  busy = ref(false),
  error = ref("");
let generation = 0,
  opened = false;
function stop() {
  generation++;
  input.value = "";
  items.value = [];
  error.value = "";
  busy.value = false;
  if (opened) void Promise.resolve(invoke("close_explanation")).catch(() => {});
  opened = false;
}
async function run(history = false) {
  if (busy.value) return;
  opened = true;
  busy.value = true;
  items.value = [];
  error.value = "";
  const current = ++generation;
  try {
    const result = await invoke<Review[]>("ticket_review", {
      input: history ? null : input.value,
    });
    if (current === generation) {
      items.value = result;
      input.value = "";
      if (!result.length) error.value = "暂无已保存的报告";
    }
  } catch (e) {
    if (current === generation) error.value = String(e);
  } finally {
    if (current === generation) busy.value = false;
  }
}
function hide() {
  if (document.hidden) stop();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", hide);
  stop();
});
</script>
<template>
  <details
    data-ticket-review
    @toggle="!($event.target as HTMLDetailsElement).open && stop()"
  >
    <summary>{{ tr('本机工单审核') }}</summary>
    <p>{{ tr(' 请先在“本机审核模型设置”单独选择模型。粘贴含 reviewId、version 和 snapshot.Ticket 的审核任务。仅在你确认后发送允许的工单字段，不认领、不回传。 ') }}</p>
    <textarea
      v-model="input"
      :disabled="busy"
      :aria-label="tr('审核任务 JSON')"
      maxlength="65536"
      spellcheck="false"
    />
    <div class="tools">
      <button data-review :disabled="busy || !input.trim()" @click="run()">{{ tr(' 核对并审核… ') }}</button>
      <button data-review-history :disabled="busy" @click="run(true)">{{ tr(' 读取本机历史 ') }}</button>
      <button @click="stop()">{{ tr('清空并停止接收') }}</button>
    </div>
    <p role="status">{{ displayMessage(error) || (busy ? tr('正在核对…') : "") }}</p>
    <article v-for="r in items" :key="r.review">
      <h3>{{ r.review }} · {{ r.model }}</h3>
      <p>{{ tr(' 版本 {0} · {1} · 仅本机保存 · 未提交 Hub ', r.version, new Date(r.at * 1000).toLocaleString(language())) }}</p>
      <template v-for="(label, key) in labels" :key="key"
        ><b>{{ displayMessage(label) }}</b>
        <ul>
          <li v-for="(v, i) in r.report[key]" :key="i">{{ v }}</li>
          <li v-if="!r.report[key].length">{{ tr('无') }}</li>
        </ul></template
      >
    </article>
  </details>
</template>
<style scoped>
details {
  padding: 10px 0;
  overflow-wrap: anywhere;
}
summary {
  cursor: pointer;
  color: #543794;
  font-weight: 600;
}
textarea {
  width: 100%;
  min-height: 110px;
}
</style>
