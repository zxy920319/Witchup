<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { ref, watch, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
export type Choice = {
  enabled: boolean;
  generation: number;
  attempts: number;
  state: string;
};
const props = defineProps<{
  cursor: number[];
  initial: Choice;
  phase: string;
}>();
const choice = ref(props.initial),
  busy = ref(false),
  error = ref("");
const messages: Record<string, string> = {
  waiting: "等待原执行会话提交逐项验收证据",
  recovering: "正在补报回执，不会重跑任务",
  offline: "暂时无法对账，稍后重试",
  stopped: "已停止，请核对任务状态",
  paused: "已暂停，需重新勾选",
  review: "请核对验收证据、合并记录和授权",
  verify: "完工结果待核实，请用原请求对账",
  limit: "连续三次未确认，已停止。请检查授权与回执",
  done: "Hub 已确认完成",
};
let sequence = 0;
watch(
  () => props.initial,
  (v) => {
    sequence++;
    choice.value = v;
    busy.value = false;
    error.value = "";
  },
);
onUnmounted(() => sequence++);
async function toggle() {
  const n = ++sequence;
  busy.value = true;
  error.value = "";
  try {
    const next = await invoke<Choice>("auto_finish", {
      cursor: props.cursor,
      generation: choice.value.generation,
      enabled: !choice.value.enabled,
    });
    if (n === sequence) choice.value = next;
  } catch (e) {
    if (n === sequence) error.value = String(e);
  } finally {
    if (n === sequence) busy.value = false;
  }
}
</script>
<template>
  <div class="auto-finish">
    <label
      ><input
        type="checkbox"
        :checked="choice.enabled"
        :disabled="
          busy ||
          choice.state === 'done' ||
          (!choice.enabled &&
            ['cancelled', 'unknown', 'complete'].includes(phase))
        "
        @click.prevent="toggle"
      />{{ tr('自动完成') }}</label
    >
    <small v-if="choice.state !== 'off'" role="status"
      >{{ displayMessage(messages[choice.state]) ?? tr('待核实') }}<template v-if="choice.attempts">{{ tr(' · 已尝试 {0} 次', choice.attempts) }}</template
      ></small
    >
    <small v-if="error" role="alert">{{ displayMessage(error) }}</small>
  </div>
</template>
<style scoped>
.auto-finish {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.6rem;
  margin: 0.5rem 0;
}
label {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
}
input {
  width: auto;
}
</style>
