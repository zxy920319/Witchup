<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import Proposal from "./Proposal.vue";
import { useInventory } from "./inventory";
const inventory = useInventory(),
  limit = ref(1),
  notice = ref(""),
  pending = ref(false);
const tasks = computed(() => inventory.state.batch ?? []);
const ready = computed(
  () => tasks.value.filter((t) => t.status === "ready").length,
);
const busy = computed(() =>
  tasks.value.some((t) =>
    ["checking", "running", "queued", "sending", "syncing"].includes(t.status),
  ),
);
const unresolved = computed(() =>
  tasks.value.some(
    (t) =>
      t.status === "uncertain" ||
      ["unknown", "stopped_pending"].includes(t.card?.phase ?? ""),
  ),
);
const labels: Record<string, string> = {
  new: "等待核对",
  checking: "正在核对依赖",
  ready: "依赖已核对",
  blocked: "无法确认依赖、归属或连接",
  queued: "排队中",
  cancelled: "已取消，未发起调度",
  running: "请求处理中",
  finished: "本轮已结束",
  sending: "等待交接确认",
  sent: "Hub 已接受交接，待对方核对",
  uncertain: "交接未确认，请核对 Hub，勿重复发送",
  syncing: "核对停止回执",
};
async function act(action: string, request?: string) {
  if (pending.value || (inventory.stale && action !== "stop_proposal")) return;
  pending.value = true;
  notice.value = "";
  try {
    const ok = request
      ? await invoke("batch_action", { action, request })
      : await invoke("batch_start", { limit: limit.value });
    if (!ok) notice.value = "状态已变化，请刷新后核对。";
  } catch {
    notice.value = "操作未确认，请核对任务状态。";
  } finally {
    await inventory.refresh();
    pending.value = false;
  }
}
</script>
<template>
  <section class="queue">
    <div class="tools">
      <h2>{{ tr('并发调度') }}</h2>
      <select v-model="limit" :aria-label="tr('并发上限')" :disabled="busy">
        <option :value="1">{{ tr('串行 · 1 项') }}</option>
        <option :value="2">{{ tr('并发 · 2 项') }}</option>
      </select>
      <button
        class="primary"
        data-batch-start
        @click="act('start')"
        :disabled="
          !ready || pending || busy || unresolved || inventory.state.paused
        "
      >{{ tr(' 调度已核对任务（{0}） ', displayMessage(ready)) }}</button>
    </div>
    <p class="meta">{{ tr(' 仅调度本机计划中的独立文本任务。每项都要单独审批，开始前再次核对依赖。 ') }}</p>
    <p v-if="unresolved" role="status">{{ tr(' 有执行结果或交接待核对，已暂停新调度。请先核对回执。 ') }}</p>
    <p v-if="notice" role="status">{{ displayMessage(notice) }}</p>
    <article v-for="t in tasks" :key="t.request">
      <b>{{ t.tool }} · {{ t.ticket }}</b>
      <div class="row">
        <span
          >{{ displayMessage(labels[t.status]) }}
          <template v-if="t.count != null">{{ tr(' · {0} 个前置任务', t.count) }}</template
          ></span
        >
        <button
          class="outline"
          v-if="['new', 'ready', 'blocked'].includes(t.status)"
          :disabled="pending || inventory.state.paused"
          @click="act('check', t.request)"
        >{{ tr(' 核对依赖 ') }}</button>
        <button
          v-if="t.status === 'queued'"
          @click="act('stop_proposal', t.request)"
        >{{ tr(' 取消排队 ') }}</button>
      </div>
      <Proposal
        v-if="t.card"
        batch
        :card="t.card"
        :stale="inventory.stale"
        :paused="inventory.state.paused"
        @refresh="inventory.refresh"
      />
      <div
        class="row"
        v-if="
          t.recipient && t.status === 'finished' && t.card?.phase === 'stopped'
        "
      >
        <span>{{ tr('接收会话 {0}', t.recipient) }}</span
        ><button
          data-handoff
          :disabled="pending || inventory.state.paused"
          class="outline"
          @click="act('handoff', t.request)"
        >{{ tr(' 核对并交接 ') }}</button>
      </div>
    </article>
  </section>
</template>
<style scoped>
.queue {
  margin-bottom: 20px;
}
article {
  border-top: 1px solid #ded9e9;
  padding: 16px 22px;
  overflow-wrap: anywhere;
}
.row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-top: 8px;
  gap: 12px;
}
.row button {
  flex-shrink: 0;
}
select {
  font: inherit;
  padding: 8px;
  border: 1px solid #ded9e9;
  border-radius: 8px;
  background: white;
}
.queue :deep(.proposal) {
  margin: 12px 0 0;
}
</style>
