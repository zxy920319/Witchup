<script setup lang="ts">
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";

type Row = {
  token: string;
  path: string;
  kind: string;
  estimate: number;
  compact: boolean;
  files: number;
  detail: string;
};
type Issue = { path: string; reason: string };
type Preview = { rows: Row[]; skipped: Issue[] };
type Outcome = { done: { bytes: number }[]; failed: Issue[] };
defineProps<{ disabled: boolean; format: (bytes: number) => string }>();
const emit = defineEmits<{ refreshed: [] }>();
const scan = ref<Preview>();
const result = ref<Outcome>();
const pending = ref("");
const error = ref("");
const selected = ref<string[]>([]);
const rows = computed(() => scan.value?.rows ?? []);
const issues = computed(() => result.value?.failed ?? scan.value?.skipped ?? []);
const total = (list: Row[]) => list.reduce((n, r) => n + r.estimate, 0);
const amount = computed(() => total(rows.value.filter(r => selected.value.includes(r.token))));

async function run(clean: boolean) {
  if (pending.value) return;
  pending.value = clean ? "逐项复核并处理，请保持窗口打开…" : "正在核对编译输出、数据库和文件哈希…";
  error.value = "";
  try {
    if (!clean) {
      selected.value = [];
      result.value = undefined;
      scan.value = await invoke<Preview>("worktree_manager", { action: "appdata_scan", values: [] });
      return;
    }
    const response = await invoke<Outcome | null>("worktree_manager", {
      action: "appdata_clean", values: [...selected.value],
    });
    if (response) {
      result.value = response;
      scan.value = undefined;
      selected.value = [];
      emit("refreshed");
    }
  } catch (e) {
    error.value = String(e);
  } finally {
    pending.value = "";
  }
}
</script>

<template>
  <section class="app-data" aria-label="AppData 清理">
    <div class="top">
      <strong>AppData 清理</strong>
      <button type="button" class="outline" :disabled="disabled || !!pending" @click="run(false)">
        {{ result || scan ? "复扫 AppData" : "扫描 AppData" }}
      </button>
    </div>
    <p>仅手动处理临时编译产物、历史应用版本、重复浏览器模型与盘点库空闲页。全程本机核验。</p>
    <p v-if="pending" role="status">{{ pending }}</p>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="result" role="status">
      完成 {{ result.done.length }} 项 · 核实回收 {{ format(result.done.reduce((s, r) => s + r.bytes, 0)) }} ·
      未完成 {{ result.failed.length }} 项
    </p>
    <template v-if="scan && !pending">
      <p v-if="!rows.length">本次没有符合规则的项目。</p>
      <fieldset v-else :disabled="disabled">
        <div class="top">
          <label><input type="checkbox" :checked="selected.length === rows.length"
            :indeterminate="selected.length > 0 && selected.length < rows.length"
            @change="selected = ($event.target as HTMLInputElement).checked ? rows.map(r => r.token) : []" />
            全选 {{ rows.length }} 项 · 预计 {{ format(total(rows)) }}</label>
          <button type="button" class="primary" :disabled="!selected.length" @click="run(true)">
            核对所选 {{ selected.length }} 项 · {{ format(amount) }}
          </button>
        </div>
        <div class="choices">
          <label v-for="r in rows" :key="r.token" class="choice">
            <input v-model="selected" type="checkbox" :value="r.token" :aria-label="r.path" />
            <span><b>{{ r.kind }}</b> {{ r.compact ? "· 整理数据库" : "· " + r.files + " 个文件" }}
              <small>{{ r.path }}</small><small>{{ r.detail }}</small></span>
            <b>{{ format(r.estimate) }}</b>
          </label>
        </div>
      </fieldset>
    </template>
    <details v-if="issues.length">
      <summary>查看 {{ issues.length }} 项未处理原因</summary>
      <p v-for="item in issues" :key="item.path">{{ item.path }} · {{ item.reason }}</p>
    </details>
  </section>
</template>

<style scoped>
.app-data { margin: 12px 0; padding: 14px; border: 1px solid var(--border, #80808050); border-radius: 10px; }
.top, .choice { display: flex; align-items: center; gap: 12px; justify-content: space-between; }
fieldset { margin: 10px 0 0; padding: 0; border: 0; min-width: 0; }
.choices { max-height: 360px; overflow-y: auto; margin-top: 8px; }
.choice { padding: 10px 6px; border-top: 1px solid #80808035; cursor: pointer; }
.choice span { flex: 1; min-width: 0; }
small, p { display: block; color: var(--muted); overflow-wrap: anywhere; margin: 4px 0; }
summary { cursor: pointer; }
</style>
