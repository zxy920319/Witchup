<script setup lang="ts">
import { ref, watch, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const inventory = useInventory();
const props = defineProps<{ hash: boolean; reconcile: boolean }>();
type Choice = { id: number[]; label: string | null };
const rows = ref<Choice[]>([]),
  busy = ref(false),
  error = ref("");
const selected = ref<number[][]>([]);
function select(id: number[], event: Event) {
  const others = selected.value.filter((item) => item !== id);
  if ((event.target as HTMLInputElement).checked) others.push(id);
  selected.value = others;
}
type ModelRow = { path: string; bytes: number; precision: string | null };
const preview = ref<{ root: Choice; offset: number; items: ModelRow[] }>();
watch(
  () => inventory.state.model_batch,
  () => {
    preview.value = undefined;
  },
);
async function models(root: Choice, offset = 0) {
  const batch = inventory.state.model_batch;
  if (!batch || busy.value) return;
  const seq = ++version;
  busy.value = true;
  error.value = "";
  preview.value = undefined;
  try {
    const items = await invoke<ModelRow[]>("batch_models", {
      batch,
      id: root.id,
      offset,
    });
    if (seq === version && batch === inventory.state.model_batch)
      preview.value = { root, offset, items };
  } catch {
    if (seq === version && batch === inventory.state.model_batch)
      error.value = "目录不在当前批次内或结果已失效。";
  } finally {
    busy.value = false;
  }
}
let version = 0;
function reset() {
  ++version;
  preview.value = undefined;
  selected.value = [];
  rows.value = [];
  error.value = "";
}
async function run(
  kind: "list" | "add" | "remove" | "start",
  id?: number[],
  additional?: number[][],
) {
  if (busy.value) return;
  preview.value = undefined;
  const seq = ++version;
  busy.value = true;
  error.value = "";
  try {
    if (kind === "start") {
      if (
        await invoke<boolean>("scan_choice", {
          id,
          ...(additional ? { additional } : {}),
          hash: props.hash,
          ...(props.hash && inventory.scanMinimum
            ? { minimum: inventory.scanMinimum }
            : {}),
          reconcile: props.hash && props.reconcile,
        })
      )
        await inventory.refresh();
    } else {
      const result = await invoke<Choice[]>("scan_choices", {
        action: id ? { kind, id } : { kind },
      });
      if (seq === version) {
        rows.value = result;
        selected.value = [];
      }
    }
  } catch (e) {
    if (seq === version) {
      error.value =
        typeof e === "string" ? e : "操作未完成，请重新打开扫描设置。";
      rows.value = [];
      selected.value = [];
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
      <button
        v-if="rows.length > 1"
        :disabled="
          busy ||
          selected.length < 2 ||
          inventory.busy ||
          inventory.state.paused ||
          !inventory.state.ready
        "
        @click="run('start', selected[0], selected.slice(1))"
      >
        合并扫描选中目录（{{ selected.length }}）
      </button>
    </div>
    <p v-if="rows.length > 1">
      请勾选互不包含的目录。逐项确认后生成一份快照。取消将停止整个扫描。
    </p>
    <p v-if="inventory.state.remaining_roots" role="status">
      当前目录之后还有 {{ inventory.state.remaining_roots }} 个目录待扫描
    </p>
    <p role="status" v-if="busy || error">{{ error || "正在核对本机设置…" }}</p>
    <p v-else-if="!rows.length">暂无可显示的目录</p>
    <div v-for="row in rows" :key="row.id.join('-')" class="choice">
      <label
        ><input
          v-if="rows.length > 1"
          :checked="selected.includes(row.id)"
          @change="select(row.id, $event)"
          type="checkbox"
          :disabled="busy || !row.label || inventory.busy"
        />{{ row.label || "当前用户无法解密此记录" }}</label
      >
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
      <button
        v-if="inventory.state.model_batch && row.label"
        :disabled="busy"
        @click="models(row)"
      >
        本批模型
      </button>
    </div>
    <section v-if="preview">
      <h3>{{ preview.root.label }} · 本批模型（只读）</h3>
      <p v-if="!preview.items.length">此目录未发现模型候选</p>
      <ul>
        <li v-for="item in preview.items.slice(0, 50)" :key="item.path">
          {{ item.path }} · {{ item.precision ?? "未知" }} ·
          {{ item.bytes.toLocaleString() }} 字节
        </li>
      </ul>
      <button
        :disabled="preview.offset === 0"
        @click="models(preview.root, preview.offset - 50)"
      >
        上一页
      </button>
      <button
        :disabled="preview.items.length <= 50"
        @click="models(preview.root, preview.offset + 50)"
      >
        下一页
      </button>
    </section>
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
section,
label {
  overflow-wrap: anywhere;
}
</style>
