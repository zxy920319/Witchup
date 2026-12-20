<script setup lang="ts">
import { computed, ref, onMounted, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const props = defineProps<{
  hash: boolean;
  reconcile: boolean;
  size: (n: number | null) => string;
}>();
type Disk = { letter: string; token: string; total: number; free: number };
const store = useInventory(),
  disks = ref<Disk[]>([]),
  chosen = ref<string[]>([]),
  loading = ref(false),
  starting = ref(false),
  error = ref("");
const key = "inventory.drives.v1";
const locked = computed(() => store.busy || store.state.busy || starting.value);
const selected = computed(() =>
  disks.value.filter((d) => chosen.value.includes(d.letter + d.token)),
);
let timer = 0,
  ended = false,
  initialized = false;
function initial() {
  try {
    const x = JSON.parse(localStorage.getItem(key) ?? "null");
    if (Array.isArray(x) && x.every((s) => typeof s === "string"))
      return x as string[];
  } catch {}
  return disks.value
    .filter((d) => d.letter === "C")
    .map((d) => d.letter + d.token);
}
async function refresh() {
  if (loading.value || starting.value || document.hidden) return;
  loading.value = true;
  try {
    const rows = await invoke<Disk[]>("list_disks");
    if (ended) return;
    disks.value = rows;
    if (rows.length && !initialized) {
      chosen.value = initial();
      initialized = true;
    }
    error.value = "";
  } catch {
    disks.value = [];
    error.value = "无法读取本机磁盘，请刷新或选择文件夹。";
  } finally {
    loading.value = false;
  }
}
function toggle() {
  chosen.value =
    selected.value.length === disks.value.length
      ? []
      : disks.value.map((d) => d.letter + d.token);
}
async function start() {
  if (locked.value || !selected.value.length) return;
  const selection = selected.value.map((d) => [d.letter, d.token]);
  starting.value = true;
  error.value = "";
  try {
    if (
      await invoke<boolean>("scan_disks", {
        selection,
        hash: props.hash,
        reconcile: props.hash && props.reconcile,
      })
    ) {
      try {
        localStorage.setItem(
          key,
          JSON.stringify(selection.map(([letter, token]) => letter + token)),
        );
      } catch {}
      await store.refresh();
    }
  } catch (e) {
    error.value = typeof e === "string" ? e : "磁盘扫描未能启动，请刷新重试。";
  } finally {
    starting.value = false;
  }
}
onMounted(() => {
  void refresh();
  timer = window.setInterval(refresh, 30000);
  document.addEventListener("visibilitychange", refresh);
});
onBeforeUnmount(() => {
  ended = true;
  clearInterval(timer);
  document.removeEventListener("visibilitychange", refresh);
});
</script>
<template>
  <section class="disk-scan" aria-label="按磁盘扫描">
    <div class="disk-actions">
      <strong>扫描范围</strong>
      <button data-all :disabled="locked || !disks.length" @click="toggle">
        {{
          selected.length === disks.length && disks.length
            ? "取消全选"
            : "全选磁盘"
        }}
      </button>
      <button :disabled="loading || starting" @click="refresh">刷新</button>
      <button
        data-start-disks
        class="primary"
        :disabled="
          locked || !selected.length || store.state.paused || !store.state.ready
        "
        @click="start"
      >
        {{ starting ? "等待确认…" : store.state.busy ? "扫描中…" : "开始扫描"
        }}{{ selected.length ? "（" + selected.length + " 个盘）" : "" }}
      </button>
    </div>
    <div class="disk-grid">
      <label
        v-for="disk in disks"
        :key="disk.token + disk.letter"
        :class="{ chosen: selected.includes(disk) }"
      >
        <b
          ><input
            type="checkbox"
            v-model="chosen"
            :disabled="locked"
            :value="disk.letter + disk.token"
          />
          {{ disk.letter }} 盘</b
        >
        <progress
          :value="disk.total - disk.free"
          :max="disk.total"
          :aria-label="disk.letter + ' 盘已用空间'"
        />
        <small>可用 {{ size(disk.free) }} / {{ size(disk.total) }}</small>
      </label>
    </div>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-else-if="!disks.length">
      {{
        loading ? "正在读取磁盘…" : "未找到可用的本地固定盘，可选择文件夹扫描。"
      }}
    </p>
    <p v-else-if="chosen.length > selected.length">
      上次选择的部分磁盘不在线或已更换，请核对后重选。
    </p>
    <p v-else-if="store.state.busy">
      扫描中，后续还有
      {{ store.state.remaining_roots || 0 }} 个位置。可随时取消。
    </p>
    <p v-else>
      勾选磁盘后点击开始扫描。自动记住上次范围，各盘结果分别保存在扫描历史中。
    </p>
  </section>
</template>
<style scoped>
.disk-scan {
  margin: 18px 0;
}
.disk-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.primary {
  margin-left: auto;
}
.disk-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(168px, 1fr));
  gap: 10px;
  margin-top: 12px;
}
.disk-grid label {
  display: grid;
  gap: 10px;
  border: 1px solid #dcd9e5;
  background: white;
  border-radius: 12px;
  padding: 14px;
  cursor: pointer;
  margin: 0;
  color: #332c42;
}
.disk-grid .chosen {
  background: #f4efff;
  border-color: #7854ca;
}
progress {
  width: 100%;
  height: 8px;
  accent-color: #6540b2;
}
input {
  accent-color: #6540b2;
}
small,
p {
  font-size: 13px;
  color: #625b70;
}
p[role="alert"] {
  color: #a12727;
}
</style>
