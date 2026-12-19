<script setup lang="ts">
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const inventory = useInventory();
const props = defineProps<{ hash: boolean; reconcile: boolean }>();
type Choice = { id: number[]; label: string | null };
const rows = ref<Choice[]>([]),
  busy = ref(false),
  error = ref("");
let version = 0;
function reset() {
  ++version;
  rows.value = [];
  error.value = "";
}
async function run(kind: "list" | "add" | "remove" | "start", id?: number[]) {
  if (busy.value) return;
  const seq = ++version;
  busy.value = true;
  error.value = "";
  try {
    if (kind === "start") {
      if (
        await invoke<boolean>("scan_choice", {
          id,
          hash: props.hash,
          reconcile: props.hash && props.reconcile,
        })
      )
        await inventory.refresh();
    } else {
      const result = await invoke<Choice[]>("scan_choices", {
        action: id ? { kind, id } : { kind },
      });
      if (seq === version) rows.value = result;
    }
  } catch (e) {
    if (seq === version) {
      error.value =
        typeof e === "string" ? e : "操作未完成，请重新打开扫描设置。";
      rows.value = [];
    }
  } finally {
    busy.value = false;
  }
}
function toggle(e: Event) {
  reset();
  if ((e.target as HTMLDetailsElement).open) void run("list");
}
function hide() {
  if (document.hidden) reset();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  reset();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <details data-scan-choices @toggle="toggle">
    <summary>常用扫描目录</summary>
    <p>仅保存选择。每次扫描前重新确认范围和查重选项，移除选择不会删除文件。</p>
    <div class="tools">
      <button class="outline" :disabled="busy" @click="run('add')">
        添加目录
      </button>
      <button :disabled="busy" @click="run('list')">刷新目录</button>
    </div>
    <p role="status" v-if="busy || error">{{ error || "正在核对本机设置…" }}</p>
    <p v-else-if="!rows.length">暂无可显示的目录</p>
    <div v-for="row in rows" :key="row.id.join('-')" class="choice">
      <span>{{ row.label || "当前用户无法解密此记录" }}</span>
      <button
        :disabled="
          busy ||
          !row.label ||
          inventory.busy ||
          inventory.state.paused ||
          !inventory.state.ready
        "
        @click="run('start', row.id)"
      >
        扫描此目录
      </button>
      <button :disabled="busy" @click="run('remove', row.id)">移除</button>
    </div>
  </details>
</template>
<style scoped>
details {
  font-size: 14px;
  padding: 12px 0;
}
summary {
  font-weight: 600;
  cursor: pointer;
  color: #543794;
}
.choice {
  display: grid;
  grid-template-columns: 1fr auto auto;
  gap: 8px;
  align-items: center;
  border-bottom: 1px solid #eeeaf5;
}
span {
  overflow-wrap: anywhere;
}
</style>
