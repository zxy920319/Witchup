<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { invoke } from "@tauri-apps/api/core";
import { ref, onBeforeUnmount } from "vue";
defineProps<{ size: (n: number | null) => string }>();
type View = [
  number,
  { name: string; digest: string; size: number; size_vram: number }[],
];
const outcomes = {
  busy: "本机正在推理或释放模型，暂时无法卸载。请稍后重试。",
  cancelled: "已取消",
  released: "已确认从驻留列表移除",
  changed: "模型已变化，未操作",
  unconfirmed: "结果未确认，请重新读取核对",
};
const view = ref<View>(),
  busy = ref(false),
  info = ref("");
const stale = ref(false);
let turn = 0,
  timer = 0;
function clear() {
  turn++;
  clearTimeout(timer);
  if (view.value || busy.value)
    void Promise.resolve(invoke("close_models")).catch(() => {});
  view.value = undefined;
  info.value = "";
}
async function run(index?: number) {
  if (busy.value) return;
  const id = ++turn;
  busy.value = true;
  info.value = "";
  clearTimeout(timer);
  const before = view.value;
  view.value = undefined;
  try {
    if (index === undefined) {
      const next = await invoke<View | null>("read_models");
      if (!next || id !== turn) return;
      stale.value = false;
      view.value = next;
      timer = window.setTimeout(() => {
        if (turn === id) {
          stale.value = true;
          info.value = "当前为历史数据，请重新读取后再操作。";
        }
      }, 60000);
    } else if (before) {
      const result = await invoke<keyof typeof outcomes>("unload_model", {
        generation: before[0],
        index,
      });
      if (turn === id) info.value = outcomes[result];
    }
  } catch {
    if (turn === id)
      info.value =
        index === undefined
          ? "本机服务未响应或返回无效数据，其他功能仍可用。"
          : outcomes.unconfirmed;
  } finally {
    busy.value = false;
  }
}
function hide() {
  if (document.hidden) clear();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  clear();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <section>
    <h2>{{ tr('本机 Ollama') }}</h2>
    <p>{{ tr('驻留仅代表占用内存，不代表正在推理。60 秒后转为只读。') }}</p>
    <button data-resident class="outline" :disabled="busy" @click="run()">{{ tr(' 查询驻留模型 ') }}</button>
    <button v-if="view" class="outline" @click="clear">{{ tr('清空模型列表') }}</button>
    <p v-if="busy || info" :role="info === outcomes.busy ? 'alert' : 'status'">
      {{ busy ? tr('等待本机确认或核对…') : displayMessage(info) }}
    </p>
    <p v-if="view && !view[1].length">{{ tr('当前没有驻留模型') }}</p>
    <table v-if="view?.[1].length">
      <thead>
        <tr>
          <th>{{ tr('本机模型') }}</th>
          <th>{{ tr('总占用') }}</th>
          <th>{{ tr('其中显存') }}</th>
          <th>{{ tr('仅释放运行实例') }}</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(row, i) in view[1]" :key="row.name">
          <td>{{ row.name }} · {{ row.digest.slice(-12) }}</td>
          <td>{{ size(row.size) }}</td>
          <td>{{ size(row.size_vram) }}</td>
          <td>
            <button
              data-unload
              :disabled="stale"
              class="outline"
              @click="run(i)"
            >{{ tr(' 从内存卸载 ') }}</button>
          </td>
        </tr>
      </tbody>
    </table>
  </section>
</template>
<style scoped>
section {
  margin-block: 1rem;
}
td,
th {
  text-align: left;
  overflow-wrap: anywhere;
  white-space: normal;
}
</style>
