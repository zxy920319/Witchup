<script setup lang="ts">
import { ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { ShieldCheck, Square } from "@lucide/vue";
import { taskStatus as messages } from "./taskStatus";
export type Proposal = {
  phase: keyof typeof messages;
  project: string;
  ticket: string;
  revision: number;
  request: string;
};
const props = defineProps<{
  card: Proposal;
  paused: boolean;
  stale?: boolean;
}>();
const emit = defineEmits<{ refresh: [] }>();
const pending = ref(false),
  failed = ref(false);
async function decide(
  action: "approve_proposal" | "stop_proposal" | "sync_stop",
) {
  if (
    pending.value ||
    (props.stale && action !== "stop_proposal") ||
    (props.paused && action === "approve_proposal")
  )
    return;
  pending.value = true;
  failed.value = false;
  try {
    const result = await invoke(action, {
      request: props.card.request,
    });
    failed.value = result === false;
  } catch {
    failed.value = true;
  } finally {
    pending.value = false;
    emit("refresh");
  }
}
</script>
<template>
  <section class="proposal" aria-label="本次受托任务" :data-phase="card.phase">
    <div class="summary">
      <ShieldCheck /><strong>受托任务 · DSH</strong
      ><span role="status">{{
        stale ? "任务状态未知，等待重新核对。" : messages[card.phase]
      }}</span>
    </div>
    <div v-if="card.ticket" class="binding">
      <span>项目 {{ card.project }}</span
      ><span>工单 {{ card.ticket }} · 版本 {{ card.revision }}</span
      ><span>请求 {{ card.request }}</span>
    </div>
    <p v-if="card.phase === 'review'">
      仅运行一次本机验证，使用临时目录、合成身份和本机模型。不会修改项目文件。Hub
      只接收执行状态与回执。
    </p>
    <div
      v-if="['review', 'starting', 'running', 'waiting'].includes(card.phase)"
      class="actions"
    >
      <button
        v-if="card.phase === 'review'"
        data-approve
        class="primary"
        :disabled="paused || pending || stale"
        @click="decide('approve_proposal')"
      >
        允许本次验证
      </button>
      <button
        data-stop
        class="outline"
        :disabled="pending"
        @click="decide('stop_proposal')"
      >
        <Square />{{
          card.phase === "review" ? "拒绝本次请求" : "停止受托任务"
        }}
      </button>
    </div>
    <button
      v-if="card.phase === 'stopped_pending'"
      class="outline"
      data-sync
      :disabled="pending || stale"
      @click="decide('sync_stop')"
    >
      核对停止回执
    </button>
    <p v-if="failed" role="alert">
      操作未确认，请核对最新状态。也可以从托盘停止任务。
    </p>
  </section>
</template>
<style scoped>
.proposal {
  padding: 18px 22px;
  margin: 20px clamp(22px, 4vw, 62px) 0 calc(200px + clamp(22px, 4vw, 62px));
  border-left: 4px solid #6142b8;
}
.summary,
.actions,
.binding {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
.binding,
.actions {
  margin-top: 12px;
}
.binding span {
  font-size: 13px;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}
.summary svg {
  color: #6142b8;
}
.proposal[data-phase="unknown"] {
  border-left-color: #995621;
}
</style>
