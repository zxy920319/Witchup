<script setup lang="ts">
import { tr, language } from "./messages";
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
type Volume = { drive: string } & (
  { total: string; free: string } | { total: null; free: null }
);
const rows = ref<Volume[]>([]),
  busy = ref(false),
  failed = ref(false);
let generation = 0,
  timer = 0;
function reset() {
  ++generation;
  clearTimeout(timer);
  rows.value = [];
  failed.value = false;
}
function visibility() {
  if (document.hidden) reset();
}
document.addEventListener("visibilitychange", visibility);
onBeforeUnmount(() => {
  reset();
  document.removeEventListener("visibilitychange", visibility);
});
function size(bytes: bigint) {
  return (
    (Number((bytes * 100n) / 1073741824n) / 100).toLocaleString(language(), {
      minimumFractionDigits: 2,
    }) + " GiB"
  );
}
async function inspect() {
  if (busy.value) return;
  reset();
  const seq = generation;
  busy.value = true;
  try {
    const result = await invoke<Volume[] | null>("selected_capacity");
    if (seq !== generation || !result) return;
    if (
      result.length === 0 ||
      result.length > 16 ||
      new Set(result.map((v) => v.drive)).size !== result.length ||
      result.some(
        (v) =>
          !/^[A-Z]$/.test(v.drive) ||
          (v.total === null
            ? v.free !== null
            : typeof v.free !== "string" ||
              typeof v.total !== "string" ||
              !/^\d+$/.test(v.total) ||
              !/^\d+$/.test(v.free) ||
              BigInt(v.total) <= 0n ||
              BigInt(v.total) < BigInt(v.free)),
      )
    )
      throw Error();
    rows.value = result;
    timer = window.setTimeout(reset, 15000);
  } catch {
    if (seq === generation) failed.value = true;
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <button class="outline" @click="inspect" :disabled="busy">
    {{ busy ? tr('正在核对…') : tr('选择目录核对磁盘容量') }}
  </button>
  <p role="status" v-if="failed">{{ tr(' 容量不可用。请核对所选目录是否仍在线并可访问。 ') }}</p>
  <div v-if="rows.length">
    <p>{{ tr('当前用户配额快照 · 15 秒后清除 · 未扫描目录') }}</p>
    <div v-for="vol in rows" :key="vol.drive">
      <strong>{{ tr('{0} 盘', vol.drive) }}</strong> ·
      <span v-if="vol.total === null">{{ tr('容量不可用') }}</span
      ><template v-else
        >{{ tr('已用 ') }}{{ size(BigInt(vol.total) - BigInt(vol.free)) }}{{ tr(' · 可用 ') }}{{ size(BigInt(vol.free)) }}{{ tr(' · 共 ') }}{{ size(BigInt(vol.total)) }}
        <progress
          :value="Number(BigInt(vol.total) - BigInt(vol.free))"
          :max="Number(vol.total)"
          :aria-label="tr('{0} 盘已用', vol.drive)"
      /></template>
    </div>
  </div>
</template>
<style scoped>
button {
  margin: 12px 0;
}
progress {
  width: 100%;
  accent-color: #6243ab;
}
</style>
