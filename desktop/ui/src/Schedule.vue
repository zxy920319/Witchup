<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import BindingStatus from "./BindingStatus.vue";
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const store = useInventory();
const task = computed(() => store.state.schedule);
const pending = ref(false),
  message = ref("");
const lastRequest = ref("");
async function disconnect() {
  const plan = task.value;
  if (!plan?.origin || !plan.paired_locally || pending.value) return;
  lastRequest.value = plan.request;
  pending.value = true;
  message.value = "";
  try {
    const ok = await invoke<boolean>("disconnect_local", {
      request: plan.request,
    });
    message.value = ok
      ? "Hub 已撤销本次授权，本机加密记录已保留。"
      : "未执行断开。";
  } catch {
    message.value = "未确认断开，请到 Hub 核对授权状态。";
  } finally {
    await store.refresh();
    pending.value = false;
  }
}
async function act(pair: boolean, restore = false) {
  if (!task.value || pending.value) return;
  pending.value = true;
  message.value = "";
  try {
    lastRequest.value = task.value.request;
    const ok = await invoke<boolean>(pair ? "pair_local" : "dispatch", {
      request: task.value.request,
      ...(restore ? { restore: true } : {}),
    });
    if (!ok) message.value = "操作未开始，请核对任务是否仍有效。";
    await store.refresh();
  } catch (e) {
    message.value =
      typeof e === "string"
        ? e
        : "无法完成操作，请检查独立 Client 和配对状态。";
  } finally {
    pending.value = false;
  }
}
</script>
<template>
  <section>
    <h2>{{ tr('配对与调度') }}</h2>
    <BindingStatus v-if="!store.state.failure" />
    <p v-if="store.state.handoff_check" role="status">{{ tr(' 交接核验 · {0}', {
          checking: tr('正在查询接收方归属…'),
          matched: tr('启动时已确认分配给当前会话，尚未启动执行。'),
          mismatch: tr('接收会话、快照或版本不一致，未接管。'),
          unavailable: tr('无法核对，请检查授权或依赖。'),
        }[store.state.handoff_check]) }}
    </p>
    <template v-if="task">
      <b>{{ tr('{0} · 工单 {1}', task.tool, task.ticket) }}</b>
      <p>{{ tr(' 项目 ') }}{{ task.project }}<br />{{ tr('设备 ') }}{{ task.device || tr('待核验') }}<br />{{ tr('执行 ') }}{{ task.execution }}
      </p>
      <p v-if="task.origin">
        {{ task.origin }} ·
        {{ task.paired_locally ? tr('本机配对已就绪，仍需在 Hub 核对指纹和设备') : tr('等待本机确认') }}
      </p>
      <p v-else>{{ tr('使用本次执行已有的独立配对，连接时由 Hub 核验。') }}</p>
      <button
        v-if="task.origin && !task.paired_locally"
        class="outline"
        :disabled="pending || store.state.pairing || store.state.paused"
        @click="act(true)"
      >{{ tr(' 创建本机配对 ') }}</button>
      <button
        v-if="task.origin && !task.paired_locally"
        data-restore-binding
        :disabled="pending || store.state.pairing || store.state.paused"
        @click="act(true, true)"
      >{{ tr(' 核对已有配对 ') }}</button>
      <button
        v-else
        data-dispatch
        class="primary"
        :disabled="pending || store.state.pairing || store.state.paused"
        @click="act(false)"
      >{{ tr(' 请求一次调度 ') }}</button>
      <button
        v-if="task.origin && task.paired_locally"
        data-disconnect
        :disabled="pending || store.state.pairing || store.state.paused"
        @click="disconnect"
      >{{ tr(' 断开本次配对 ') }}</button>
      <p>{{ tr('Hub 决定是否派发。收到任务后，仍需单独批准执行。') }}</p>
    </template>
    <p v-else-if="store.state.schedule_error" role="alert">{{ tr(' 无法核验原生计划，请从可信启动器重新发起。 ') }}</p>
    <p v-else>
      {{ store.state.proposal ? tr('本次调度状态见执行卡片。') : tr('暂无单独调度计划。Hub 开发任务请在任务中心上方查看。') }}
    </p>
    <p v-if="message && (!task || task.request === lastRequest)" role="status">
      {{ displayMessage(message) }}
    </p>
  </section>
</template>
<style scoped>
section {
  padding: 18px 22px;
  margin-bottom: 16px;
  overflow-wrap: anywhere;
}
h2 {
  margin-bottom: 10px;
}
p {
  font-size: 14px;
  color: #625a73;
  margin-bottom: 6px;
}
</style>
