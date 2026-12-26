<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{ cursor: number[] }>();
type View = {
  key: string;
  ticket: string;
  description: string;
  automatic: boolean;
  phase: string;
  reason?: string;
};
const job = ref<View | null>(null),
  message = ref(""),
  busy = ref(false);
let timer: ReturnType<typeof setTimeout>,
  version = 0,
  active = true;
async function run(action = "read") {
  const n = ++version;
  clearTimeout(timer);
  busy.value = true;
  message.value = "";
  try {
    const next = await invoke<View | null>("checkout_removal", {
      cursor: props.cursor,
      action,
      key: job.value?.key ?? "",
    });
    if (n === version) {
      job.value = next;
      message.value = next?.reason ?? "";
    }
  } catch (e) {
    if (n === version) message.value = String(e);
  } finally {
    if (n === version && active) {
      busy.value = false;
      timer = setTimeout(() => void run(), 15000);
    }
  }
}
onMounted(() => void run());
onUnmounted(() => {
  active = false;
  version++;
  clearTimeout(timer);
});
</script>
<template>
  <section v-if="job || message">
    <h3>{{ tr('完工后的工作树') }}</h3>
    <template v-if="job">
      <strong>{{ job.ticket }}</strong>
      <p style="white-space: pre-line; overflow-wrap: anywhere">
        {{ displayMessage(job.description) }}
      </p>
      <template v-if="job.phase === 'ready'">
        <label
          ><input
            type="checkbox"
            :checked="job.automatic"
            :disabled="busy && !job.automatic"
            @click.prevent="run(job.automatic ? 'disable' : 'enable')"
          />{{ tr('完成后自动删除工作树') }}</label
        >
        <p>{{ tr(' 仅限本次委托。手动删除会联网核对 Hub 和 GitHub。勾选后，桌面主窗口可见时每分钟检查，无法确认完工或合并时保留目录。 ') }}</p>
        <button :disabled="busy" @click="run('manual')">{{ tr('核对交付并删除…') }}</button>
      </template>
      <p v-else-if="job.phase === 'removed'">{{ tr(' 已删除工作树和 Git 登记，分支已保留。 ') }}</p>
      <p v-else-if="job.phase === 'protected'">{{ tr(' 无法核实建树记录或目录受保护，已保留。 ') }}</p>
      <p v-else>{{ tr('删除中断或尚未核实。请检查目录与 Git 登记，不会自动重试。') }}</p>
    </template>
    <p role="status">{{ busy ? tr('正在核对…') : displayMessage(message) }}</p>
    <button :disabled="busy" @click="run()">{{ tr('刷新登记') }}</button>
  </section>
</template>
