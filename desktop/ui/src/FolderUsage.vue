<script setup lang="ts">
import { nextTick, ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { Folder, ArrowUp } from "@lucide/vue";
const props = defineProps<{
  startAt?: string;
  id: number;
  size: (n: number) => string;
}>();
type Row = { name: string; files: number; bytes: number; total: number };
const rows = ref<Row[]>([]),
  prefix = ref(""),
  offset = ref(0),
  loading = ref(false),
  failed = ref(false);
const section = ref<HTMLElement>();
let generation = 0;
async function load(path: string, start = 0) {
  const focused = document.activeElement;
  const navigate = !!section.value?.contains(focused);
  const turn = ++generation;
  prefix.value = path;
  offset.value = start;
  loading.value = true;
  failed.value = false;
  rows.value = [];
  try {
    const result = await invoke<Row[]>("folders", {
      id: props.id,
      prefix: path,
      offset: start,
    });
    if (turn === generation) rows.value = result;
  } catch {
    if (turn === generation) failed.value = true;
  } finally {
    if (turn === generation) {
      loading.value = false;
      await nextTick();
      if (
        navigate &&
        turn === generation &&
        (document.activeElement === document.body ||
          document.activeElement === focused)
      )
        (
          section.value?.querySelector<HTMLElement>("[data-child]") ??
          section.value?.querySelector<HTMLElement>("[data-parent]:enabled")
        )?.focus();
    }
  }
}
onMounted(() => load(props.startAt ?? ""));
</script>
<template>
  <section ref="section">
    <div class="tools">
      <button
        data-parent
        :disabled="!prefix"
        @click="
          load(
            prefix
              .slice(0, -1)
              .slice(0, prefix.slice(0, -1).lastIndexOf('\\') + 1),
          )
        "
      >
        <ArrowUp />上一级
      </button>
      <b>{{ prefix || "扫描根目录" }}</b>
      <button :disabled="!prefix" @click="load('')">回到根目录</button>
    </div>
    <p class="meta" role="status" v-if="failed || loading || !rows.length">
      {{
        failed
          ? "无法读取当前快照，请重新扫描。"
          : loading
            ? "正在统计目录…"
            : "没有已索引文件"
      }}
    </p>
    <table v-else>
      <thead>
        <tr>
          <th>目录</th>
          <th>文件数</th>
          <th>逻辑大小</th>
          <th>本层占比</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="r in rows.slice(0, 50)" :key="r.name">
          <td>
            <button v-if="r.name" data-child @click="load(prefix + r.name)">
              <Folder />{{ r.name.slice(0, -1) }}</button
            ><span v-else>本层直属文件</span>
          </td>
          <td>{{ r.files.toLocaleString() }}</td>
          <td>{{ size(r.bytes) }}</td>
          <td>
            <progress :max="r.total || 1" :value="r.bytes" />{{
              r.total ? ((100 * r.bytes) / r.total).toFixed(1) + "%" : "—"
            }}
          </td>
        </tr>
      </tbody>
    </table>
    <footer v-if="offset || rows.length > 50">
      <button :disabled="!offset || loading" @click="load(prefix, offset - 50)">
        上一页</button
      >第 {{ 1 + offset / 50 }} 页<button
        :disabled="rows.length <= 50"
        @click="load(prefix, offset + 50)"
      >
        下一页
      </button>
    </footer>
  </section>
</template>
<style scoped>
b,
td button {
  white-space: normal;
  overflow-wrap: anywhere;
  text-align: left;
}
.tools button {
  flex-shrink: 0;
}
td button {
  padding: 4px 0;
  color: #5634ab;
}
progress {
  width: 7vw;
  margin-right: 10px;
}
</style>
