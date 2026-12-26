<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { invoke } from "@tauri-apps/api/core";
import { ref, onMounted, onUnmounted, watch } from "vue";
type Snapshot = {
  device: string;
  source: string;
  generation: number;
  at_ms: number;
  partial: boolean;
  nodes: { pid: number; parent: number | null; threads: number }[];
};
const props = defineProps<{ generation: number }>();
const snapshot = ref<Snapshot>();
const loading = ref(false),
  message = ref("");
let version = 0,
  expiry = 0;
function clear() {
  ++version;
  clearTimeout(expiry);
  snapshot.value = undefined;
  loading.value = false;
  message.value = "";
}
async function inspect() {
  if (loading.value || document.hidden) return;
  clear();
  const token = version;
  loading.value = true;
  expiry = window.setTimeout(() => {
    if (token !== version) return;
    clear();
    message.value = "进程查询超时，请重新查看。";
  }, 6000);
  try {
    const data = await invoke<Snapshot | null>("desktop_tree", {
      generation: props.generation,
    });
    if (token !== version) return;
    clearTimeout(expiry);
    const age = data ? Date.now() - data.at_ms : Infinity;
    if (
      !data ||
      data.device !== "local" ||
      data.source !== "Windows Tool Help" ||
      data.generation !== props.generation ||
      !Number.isSafeInteger(data.at_ms) ||
      !data.nodes.length ||
      age < 0 ||
      age >= 15000 ||
      !Number.isFinite(age)
    ) {
      message.value = "暂时无法核实进程关系。";
      return;
    }
    snapshot.value = data;
    expiry = window.setTimeout(() => {
      clear();
      message.value = "进程快照已过期，请重新查看。";
    }, 15000 - age);
  } catch {
    if (token === version) {
      clearTimeout(expiry);
      message.value = "进程查询中断。";
    }
  } finally {
    if (token === version) loading.value = false;
  }
}
watch(() => props.generation, clear);
function hide() {
  if (document.hidden) clear();
}
onMounted(() => document.addEventListener("visibilitychange", hide));
onUnmounted(() => {
  document.removeEventListener("visibilitychange", hide);
  clear();
});
</script>
<template>
  <section class="tree">
    <div class="tools">
      <h2>{{ tr('Desktop 进程树') }}</h2>
      <button
        class="outline"
        data-tree
        @click="snapshot || loading ? clear() : inspect()"
      >
        {{ snapshot || loading ? tr('收起并清空') : tr('查看一次') }}
      </button>
    </div>
    <p class="meta">{{ tr(' 仅列出本应用及其后代的进程号、父进程号和线程数。快照保留 15 秒，不读取命令行或会话。 ') }}</p>
    <p v-if="message || loading" role="status" class="meta">
      {{ loading ? tr('正在核对进程关系…') : displayMessage(message) }}
    </p>
    <template v-if="snapshot">
      <p class="meta">{{ tr(' 本机 · {0} · {1} · {2} 项{3}', snapshot.source, new Date(snapshot.at_ms).toLocaleTimeString(language(), {
            hour12: false,
          }), snapshot.nodes.length, snapshot.partial ? tr(' · 仅显示部分结果') : "") }}
      </p>
      <div class="nodes">
        <table :aria-label="tr('Desktop 进程关系')">
          <thead>
            <tr>
              <th>{{ tr('进程号') }}</th>
              <th>{{ tr('父进程号') }}</th>
              <th>{{ tr('线程数') }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="node of snapshot.nodes" :key="node.pid">
              <td>
                {{ node.pid }}{{ node.parent === null ? " · Desktop" : "" }}
              </td>
              <td>{{ node.parent ?? "—" }}</td>
              <td>{{ node.threads }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>
  </section>
</template>
<style scoped>
.tree {
  margin-bottom: 16px;
}
.nodes {
  max-height: 240px;
  overflow: auto;
  font-variant-numeric: tabular-nums;
}
</style>
