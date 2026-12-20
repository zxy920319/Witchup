<script setup lang="ts">
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{
  id: number;
  files: { entry: number; path: string; category: string }[];
}>();
type History = {
  first: number | null;
  last: number | null;
  starts: number;
  gaps: number;
  recent: [number, boolean | null][];
};
const entry = ref(0),
  data = ref<History>(),
  active = ref(false),
  info = ref("");
let turn = 0,
  timer = 0,
  limit = 0;
function time(at: number | null) {
  return at === null ? "尚未观测到" : new Date(at * 1000).toLocaleString();
}
function stop() {
  ++turn;
  clearTimeout(timer);
  clearTimeout(limit);
  if (active.value)
    void Promise.resolve(invoke("stop_activity")).catch(() => {});
  active.value = false;
}
async function read() {
  stop();
  data.value = undefined;
  info.value = "";
  const id = turn;
  try {
    const history = await invoke<History>("activity_history", {
      id: props.id,
      entry: entry.value,
    });
    if (id === turn) data.value = history;
  } catch {
    if (id === turn) info.value = "未能确认历史记录，请重新扫描。";
  }
}
async function start() {
  if (active.value || !entry.value) return;
  active.value = true;
  info.value = "";
  const id = ++turn;
  try {
    const generation = await invoke<number | null>("start_activity", {
      id: props.id,
      entry: entry.value,
    });
    if (turn !== id) return;
    if (generation === null) {
      stop();
      info.value = "已取消。";
      return;
    }
    limit = window.setTimeout(() => {
      stop();
      info.value = "观察已到期。";
    }, 60000);
    async function sample() {
      if (id !== turn) return;
      try {
        const result = await invoke<History>("sample_activity", { generation });
        if (id !== turn) return;
        data.value = result;
        timer = window.setTimeout(sample, 3000);
      } catch {
        if (id === turn) {
          stop();
          info.value = "采样中断，请核对文件与授权。";
        }
      }
    }
    await sample();
  } catch {
    if (id === turn) {
      stop();
      info.value = "无法开始观察，请核对原扫描位置。";
    }
  }
}
function hide() {
  if (document.hidden) stop();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  stop();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <p>
    仅核对所选文件的打开状态。短暂访问和内存映射可能漏记，不能据此判断推理次数或是否可以删除。
  </p>
  <select
    aria-label="观察文件"
    v-model="entry"
    @change="read"
    :disabled="active"
  >
    <option disabled :value="0">选择本页模型查看历史</option>
    <option
      v-for="row in files.filter((f) => f.category === 'model')"
      :value="row.entry"
      :key="row.entry"
    >
      {{ row.path }}
    </option>
  </select>
  <button
    v-if="!active"
    class="outline"
    data-observe
    :disabled="!entry"
    @click="start"
  >
    观察 60 秒
  </button>
  <button v-else class="outline" data-stop-activity @click="stop">
    停止观察
  </button>
  <p v-if="info" role="status">{{ info }}</p>
  <template v-if="data">
    <p>
      首次 {{ time(data.first) }} · 最近 {{ time(data.last) }} · 已观察到
      {{ data.starts }} 次开始占用 · 采样空档 {{ data.gaps }} 次
    </p>
    <p v-if="data.recent.length">
      最近一轮采样 · {{ active ? "观察中" : "历史记录" }}
    </p>
    <ul>
      <li v-for="([at, seen], i) in data.recent" :key="i">
        {{ time(at) }} ·
        {{ seen === null ? "未知" : seen ? "观察到占用" : "未观察到占用" }}
      </li>
    </ul>
  </template>
</template>
<style scoped>
select {
  max-width: 100%;
  margin-right: 8px;
}
ul {
  max-height: 200px;
  overflow: auto;
}
</style>
