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
type Budget = {
  tool: string;
  cap: number;
  hours: number;
  used: number;
  estimate: number;
  alert: boolean;
};
type Preview = { rows: Row[]; skipped: Issue[]; budgets?: Budget[] };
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
const alerts = computed(() => scan.value?.budgets?.filter(b => b.alert).length ?? 0);
const edit = ref<Budget>();
async function saveBudget() {
  const b = edit.value;
  if (!b || pending.value) return;
  error.value = "";
  pending.value = "正在保存预算…";
  try {
    await invoke("worktree_manager", {
      action: "appdata_budget", values: [b.tool, JSON.stringify({ cap: b.cap, hours: b.hours })],
    });
    scan.value = undefined;
    selected.value = [];
    edit.value = undefined;
  } catch (e) {
    error.value = String(e);
    return;
  } finally {
    pending.value = "";
  }
  await run(false);
}
const total = (list: Row[]) => list.reduce((n, r) => n + r.estimate, 0);
const amount = computed(() => total(rows.value.filter(r => selected.value.includes(r.token))));

async function run(clean: boolean) {
  if (pending.value) return;
  pending.value = clean ? "逐项复核并处理，请保持窗口打开…" : "正在核对编译输出、数据库和文件哈希…";
  error.value = "";
  try {
    if (!clean) {
      selected.value = [];
      edit.value = undefined;
      result.value = undefined;
      scan.value = undefined;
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
    <p>手动清理开发缓存、已完成的升级包、临时编译产物、历史版本和重复模型，整理盘点库。全程本机核验。</p>
    <p v-if="pending" role="status">{{ pending }}</p>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="result" role="status">
      完成 {{ result.done.length }} 项 · 核实回收 {{ format(result.done.reduce((s, r) => s + r.bytes, 0)) }} ·
      未完成 {{ result.failed.length }} 项
    </p>
    <template v-if="scan && !pending">
      <details v-if="scan.budgets?.length" class="budgets" :open="alerts > 0">
        <summary>全局工具缓存预算 · {{ alerts ? alerts + " 项超出预算" : "均在预算内" }}</summary>
        <p>按上次写入时间判断闲置。保存预算后，定时巡检只提醒。手动勾选会清理该工具全部符合条件的闲置缓存。保留安装环境、共享依赖和占用中的文件。</p>
        <div v-for="b in scan.budgets" :key="b.tool" class="budget-row">
          <div class="top">
            <span><b>{{ b.tool }}</b> · 独占 {{ format(b.used) }} / {{ b.cap }} MiB
              <strong v-if="b.alert"> · 超出预算</strong>
              <small>闲置 {{ b.hours }} 小时 · 可回收 {{ format(b.estimate) }}</small>
            </span>
            <button type="button" class="outline" :disabled="disabled" @click="edit = { ...b }">调整 {{ b.tool }}</button>
          </div>
          <form v-if="edit && edit.tool === b.tool" @submit.prevent="saveBudget">
            <label>预算 MiB <input v-model.number="edit.cap" type="number" min="1" max="1048576" required /></label>
            <label>闲置时间 <select v-model.number="edit.hours">
              <option v-for="h in [24, 72, 168]" :key="h" :value="h">{{ h }} 小时</option>
            </select></label>
            <button type="submit" class="outline" :disabled="disabled">保存并复扫</button>
            <button type="button" class="outline" @click="edit = undefined">取消</button>
          </form>
        </div>
      </details>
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
.budgets { margin: 12px 0; }
.budget-row { padding: 8px 0; border-top: 1px solid #80808035; }
.budget-row strong { color: var(--warning, currentColor); }
form { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding-top: 6px; }
form input { width: 7em; }
.top, .choice { display: flex; align-items: center; gap: 12px; justify-content: space-between; }
fieldset { margin: 10px 0 0; padding: 0; border: 0; min-width: 0; }
.choices { max-height: 360px; overflow-y: auto; margin-top: 8px; }
.choice { padding: 10px 6px; border-top: 1px solid #80808035; cursor: pointer; }
.choice span { flex: 1; min-width: 0; }
small, p { display: block; color: var(--muted); overflow-wrap: anywhere; margin: 4px 0; }
summary { cursor: pointer; }
</style>
