<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { ref, computed, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import ModelStatus from "./ModelStatus.vue";
const props = defineProps<{ generation: number; now: number }>();
type Result = { names: string[]; at_ms: number };
const result = ref<Result>();
const busy = ref(false);
const message = ref("未连接模型服务");
const expired = ref(false);
let timer: ReturnType<typeof setTimeout> | undefined;
let disposed = false;
onUnmounted(() => {
  disposed = true;
  clearTimeout(timer);
});
async function query() {
  if (busy.value) return;
  busy.value = true;
  clearTimeout(timer);
  result.value = undefined;
  expired.value = false;
  message.value = "等待本机确认与查询";
  try {
    const r = await invoke<Result>("local_residents", {
      generation: props.generation,
    });
    if (disposed) return;
    const left = r.at_ms + 15000 - Date.now();
    if (left <= 0 || left > 15000) throw Error();
    result.value = r;
    timer = setTimeout(() => {
      expired.value = true;
    }, left);
  } catch (e) {
    message.value =
      e === "denied"
        ? "本次未授权读取"
        : e === "busy"
          ? "已有模型请求进行中"
          : "无法核实本机 Ollama 状态";
  } finally {
    busy.value = false;
  }
}
const readings = computed(() => {
  const r = result.value;
  if (!r) return [];
  const signal = { at_ms: r.at_ms, ttl_ms: 15000, value: true };
  return (r.names.length ? r.names : ["无驻留模型"]).map((model) => ({
    device: "本机",
    source: "Ollama /api/ps",
    model,
    generation: props.generation,
    health: signal,
    resident: { ...signal, value: !!r.names.length },
  }));
});
</script>
<template>
  <button class="outline" :disabled="busy" @click="query">{{ tr(' 读取一次本机 Ollama 状态 ') }}</button>
  <ModelStatus
    v-if="!result && message === '未连接模型服务'"
    connection="unconfigured"
    :now="now"
  />
  <p v-else-if="!result" role="status">{{ displayMessage(message) }}</p>
  <p v-else-if="expired || now - result.at_ms >= 15000">{{ tr(' 本次模型状态已过期，请重新读取。 ') }}</p>
  <template v-else>
    <ModelStatus
      v-for="r in readings"
      :key="r.model"
      connection="connected"
      :target="r"
      :reading="r"
      :now="Math.max(now, r.health.at_ms)"
    />
  </template>
</template>
