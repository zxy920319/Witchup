<script setup lang="ts">
import { invoke } from "@tauri-apps/api/core";
import { ref, onUnmounted, watch } from "vue";
type Snapshot = {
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
  try {
    const data = await invoke<Snapshot | null>("desktop_tree", {
      generation: props.generation,
    });
    if (token !== version) return;
    const age = data ? Date.now() - data.at_ms : Infinity;
    if (
      !data ||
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
    if (token === version) message.value = "进程查询中断。";
  } finally {
    if (token === version) loading.value = false;
  }
}
watch(() => props.generation, clear);
onUnmounted(clear);
</script>
<template>
  <section class="tree">
    <div class="tools">
      <h2>Desktop 进程树</h2>
      <button
        class="outline"
        data-tree
        @click="snapshot || loading ? clear() : inspect()"
      >
        {{ snapshot || loading ? "收起并清空" : "查看一次" }}
      </button>
    </div>
    <p class="meta">
      仅列出本应用及其后代的进程号、父进程号和线程数。快照保留 15
      秒，不读取命令行或会话。
    </p>
    <p v-if="message || loading" role="status" class="meta">
      {{ loading ? "正在核对进程关系…" : message }}
    </p>
    <template v-if="snapshot">
      <p class="meta">
        本机 · Windows Tool Help ·
        {{
          new Date(snapshot.at_ms).toLocaleTimeString("zh-CN", {
            hour12: false,
          })
        }}
        · {{ snapshot.nodes.length }} 项{{
          snapshot.partial ? " · 仅显示部分结果" : ""
        }}
      </p>
      <div class="nodes">
        <table aria-label="Desktop 进程关系">
          <thead>
            <tr>
              <th>进程号</th>
              <th>父进程号</th>
              <th>线程数</th>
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
