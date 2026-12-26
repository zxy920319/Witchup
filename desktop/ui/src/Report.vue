<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { computed, ref, watch, onMounted } from "vue";
import VolumeSnapshot from "./VolumeSnapshot.vue";
import WorkspaceQueue from "./WorkspaceQueue.vue";
import Feedback from "./Feedback.vue";
import { HardDrive, GitBranch, RefreshCw, ChartColumn } from "@lucide/vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{
  size: (n: number) => string;
  notice?: string | null;
  compact?: boolean;
  folders?: { label: string | null }[];
  pending?: boolean;
  enabled?: boolean;
  snoozed?: boolean;
  hasAlert?: boolean;
  trends?: string[];
  message?: string | null;
  stale?: boolean;
  paused?: boolean;
}>();
const emit = defineEmits<{ refresh: []; manage: [] }>();
type Row = {
  period: string;
  days: number;
  scan: number;
  bytes: number;
  files: number;
  delta: number | null;
  started: number;
  errors: number;
  excluded: number;
  links: number;
  offline: number;
};
type View = {
  choices: { label: string | null }[];
  rows: Row[];
  plan: { roots: unknown[]; alerts: boolean; message: string | null };
  result: string | null;
};
const data = ref<View>();
const busy = ref(false);
const error = ref("");
const period = ref("day");
const hasFolders = computed(() =>
  (props.compact ? props.folders : data.value?.choices)?.some((c) => !!c.label),
);
const running = computed(() => (props.compact ? props.enabled : active.value));
const blocked = computed(
  () =>
    busy.value ||
    props.pending ||
    props.stale ||
    (!running.value && !hasFolders.value),
);
const max = computed(() =>
  Math.max(1, ...(data.value?.rows ?? []).map((r) => r.bytes)),
);
const active = computed(
  () => !!(data.value?.plan?.roots?.length || data.value?.plan?.alerts),
);
async function load(
  kind: "read" | "enable" | "stop" | "later" | "ignore" | "export" = "read",
) {
  if (busy.value) return;
  if (kind === "enable" && (blocked.value || running.value)) return;
  if (kind === "stop" && (blocked.value || !running.value)) return;
  busy.value = true;
  error.value = "";
  const action =
    kind === "export"
      ? { kind, scan: data.value?.rows.at(-1)?.scan }
      : { kind };
  try {
    data.value = await invoke<View>("patrol", { action, period: period.value });
  } catch (e) {
    error.value = String(e);
  } finally {
    if (!["read", "export"].includes(kind)) emit("refresh");
    busy.value = false;
  }
}
onMounted(() => {
  if (!props.compact) void load();
});
type TreeState = { enabled: boolean; tokens?: string[]; bytes?: number };
const enablePreview = ref<TreeState>();
const cleanNow = ref(false);
const cleanMessage = ref("");
async function requestEnable() {
  cleanNow.value = false;
  await manageTrees("read");
  if (!treeError.value && trees.value && !trees.value.enabled) {
    if (trees.value.tokens?.length) enablePreview.value = trees.value;
    else await manageTrees("enable");
  }
}
async function acceptEnable() {
  const tokens = enablePreview.value?.tokens || [];
  enablePreview.value = undefined;
  await manageTrees("enable");
  if (!trees.value?.enabled || !cleanNow.value || !tokens.length) return;
  checking.value = true;
  cleanMessage.value = "自动删除已开启，正在复核清理清单…";
  try {
    const result = await invoke<{ removed: number; skips: unknown[] } | null>(
      "worktree_manager",
      { action: "clean", values: tokens },
    );
    cleanMessage.value = result
      ? "已清理 " +
        result.removed +
        " 个目录，跳过 " +
        result.skips.length +
        " 个。"
      : "已取消本次清理，自动删除仍处于开启状态。";
  } catch (e) {
    cleanMessage.value = "自动删除已开启。此次清理未完成，" + String(e);
  } finally {
    checking.value = false;
  }
}
const trees = ref<TreeState>();
const checking = ref(false);
const treeError = ref("");
async function openTrees() {
  treeError.value = "";
  try {
    await invoke("worktree_manager", { action: "window", values: [] });
  } catch (e) {
    treeError.value = String(e);
  }
}
async function manageTrees(action: "read" | "enable" | "disable") {
  if (checking.value || !running.value) return;
  checking.value = true;
  treeError.value = "";
  try {
    cleanMessage.value = "";
    const next = await invoke<TreeState>("worktree_patrol", { action });
    if (running.value) trees.value = next;
  } catch (e) {
    treeError.value = String(e);
  } finally {
    checking.value = false;
  }
}
watch(
  running,
  (on) => {
    if (!props.compact) return;
    if (on) void manageTrees("read");
    else {
      enablePreview.value = undefined;
      trees.value = undefined;
      treeError.value = "";
    }
  },
  { immediate: true },
);
</script>
<template>
  <component
    :is="compact ? 'div' : 'main'"
    :class="{ 'patrol-panel': compact }"
  >
    <header v-if="!compact">
      <div>
        <h1 data-patrol-title>{{ tr('自动巡检与空间异常提醒') }}</h1>
        <span>{{ tr('空间巡检只读。Workspace 自动删除需单独授权。') }}</span>
      </div>
      <button class="outline" :disabled="busy" @click="load()">
        <RefreshCw aria-hidden="true" />{{ busy ? tr('核对中…') : tr('刷新') }}
      </button>
    </header>
    <div v-if="compact" class="patrol-row">
      <div class="disk-icon"><HardDrive :size="21" aria-hidden="true" /></div>
      <div class="patrol-copy">
        <h2>{{ tr('自动巡检') }}</h2>
        <p id="patrol-hint">
          {{ !hasFolders && !running ? tr('自动巡检只检查常用目录。请先添加一个可用的文件夹。') : tr('每天巡检常用目录，每小时检查磁盘空间。空间不足或占用突增时提醒你。') }}
        </p>
      </div>
      <button
        type="button"
        class="patrol-switch"
        role="switch"
        :aria-label="tr('自动巡检')"
        :aria-checked="!!running"
        :aria-busy="busy"
        aria-describedby="patrol-hint"
        :disabled="blocked"
        @click="load(running ? 'stop' : 'enable')"
      >
        {{ stale ? tr('待确认') : busy ? tr('处理中…') : running ? paused ? tr('已暂停') : tr('已开启') : tr('已关闭') }}
        <i aria-hidden="true"></i>
      </button>
    </div>
    <button
      data-stop
      v-else-if="running && !hasFolders && !busy"
      :disabled="busy || stale"
      @click="load('stop')"
    >{{ tr(' 关闭旧版巡检与提醒 ') }}</button>
    <button v-else-if="data && !error" class="patrol-manage" @click="emit('manage')">{{ tr(' 在常用目录中管理自动巡检 ') }}</button>
    <p v-if="!compact && data && !hasFolders && !running && !error">{{ tr(' 在「文件盘点」保存常用目录后，就能开启自动巡检。 ') }}</p>
    <p v-if="message">{{ displayMessage(message) }}</p>
    <WorkspaceQueue v-if="(!compact && (data || error)) || message" />
    <template v-if="compact">
      <div class="patrol-row worktree-row">
        <div class="disk-icon"><GitBranch :size="21" aria-hidden="true" /></div>
        <div class="patrol-copy">
          <h2>{{ tr('Workspace 自动删除') }}</h2>
          <p id="tree-hint">{{ tr(' 每小时巡检所有常用目录，回收已合并满 24 小时且没有后续工作的工作树和符合条件的本地分支。也会清理已核实的临时副本与开发缓存。受保护的目录和远端分支始终保留。{0}', !running ? tr('请先开启自动巡检。') : "") }}
          </p>
          <button
            type="button"
            class="tree-link"
            :disabled="checking"
            @click="openTrees"
          >{{ tr(' 工作区管理与回收记录 ↗ ') }}</button>
        </div>
        <button
          type="button"
          class="patrol-switch"
          role="switch"
          :aria-label="tr('Workspace 自动删除')"
          :aria-checked="!!running && !!trees?.enabled"
          aria-describedby="tree-hint"
          :disabled="
            !running ||
            blocked ||
            checking ||
            (!trees && !treeError) ||
            (paused && !trees?.enabled)
          "
          @click="
            !trees
              ? manageTrees('read')
              : trees.enabled
                ? manageTrees('disable')
                : requestEnable()
          "
        >
          {{ !running ? tr('已关闭') : !trees && treeError ? tr('重试') : trees?.enabled ? paused ? tr('已暂停') : tr('已开启') : tr('已关闭') }}
          <i aria-hidden="true"></i>
        </button>
      </div>
      <div v-if="enablePreview && running" class="enable-preview">
        <b>{{ tr('开启 Workspace 自动删除？') }}</b>
        <p>{{ tr(' 上次扫描有 {0} 个可清理目录，约 {1}。默认从下次巡检开始处理。 ', enablePreview.tokens?.length || 0, size(enablePreview.bytes || 0)) }}</p>
        <label
          ><input type="checkbox" v-model="cleanNow" />{{ tr(' 现在同时清理这些目录') }}</label
        >
        <div>
          <button @click="enablePreview = undefined">{{ tr('取消') }}</button>
          <button :disabled="checking" @click="acceptEnable">{{ tr('继续开启') }}</button>
        </div>
      </div>
      <p v-if="cleanMessage" role="status">{{ displayMessage(cleanMessage) }}</p>
      <p v-if="treeError" role="alert">{{ displayMessage(treeError) }}</p>
    </template>
    <template v-if="!snoozed">
      <slot />
      <p v-for="line in trends" :key="line">{{ displayMessage(line) }}</p>
    </template>
    <div v-if="hasAlert && !snoozed" class="ops">
      <button :disabled="busy" @click="load('later')">{{ tr('一小时后提醒') }}</button>
      <button :disabled="busy" @click="load('ignore')">{{ tr('忽略本次全部提醒') }}</button>
    </div>
    <p v-if="snoozed">{{ tr('提醒已暂缓一小时') }}</p>
    <p v-if="notice && !snoozed" role="alert">{{ displayMessage(notice) }}</p>
    <Feedback v-if="error" tone="error" urgent :title="displayMessage(error)"
      :detail="data ? tr('仍显示上次读取的巡检记录。') : undefined" />
    <Feedback v-else-if="busy && !compact && !data" tone="info" :title="tr('正在读取巡检记录…')" />
    <p v-else-if="!compact && (data?.result || (!message && data?.plan.message))" role="status">
      {{ data?.result || displayMessage(data?.plan.message) }}
    </p>
    <VolumeSnapshot v-if="!compact" />
    <template v-if="data && !compact">
      <nav>
        <select :aria-label="tr('报告周期')" v-model="period" :disabled="busy" data-period @change="load()">
          <option value="day">{{ tr('日报') }}</option>
          <option value="week">{{ tr('周报') }}</option>
          <option value="month">{{ tr('月报') }}</option>
        </select>
        <button
          data-export
          :disabled="busy || !data.rows.length"
          @click="load('export')"
        >{{ tr(' 导出 Markdown 并定位 ') }}</button>
      </nav>
      <section v-if="!data.rows.length" class="empty page-empty">
        <ChartColumn aria-hidden="true" />
        <h2>{{ tr('暂无完整扫描记录。') }}</h2>
      </section>
      <template v-else>
        <p>{{ tr('最新完整范围 · 每期最后一次样本 · 差量相对上次有效基线') }}</p>
        <div class="periods">
          <table>
            <thead>
              <tr>
                <th>{{ tr('周期起点') }}</th>
                <th>{{ tr('记录天数') }}</th>
                <th>{{ tr('文件数') }}</th>
                <th>{{ tr('逻辑大小') }}</th>
                <th>{{ tr('差量') }}</th>
                <th>{{ tr('排除 / 链接 / 错误 / 离线') }}</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="r in data.rows" :key="r.period">
                <td>
                  {{ r.period }}<br /><small>{{ tr('扫描 #{0}', r.scan) }}</small>
                </td>
                <td>{{ r.days }}</td>
                <td>{{ r.files }}</td>
                <td>
                  <meter :min="0" :max="max" :value="r.bytes" />
                  {{ size(r.bytes) }}
                </td>
                <td>
                  {{ r.delta === null ? tr('未知') : (r.delta < 0 ? "−" : "+") + size(Math.abs(r.delta)) }}
                </td>
                <td>
                  {{ r.excluded }} / {{ r.links }} / {{ r.errors }} /
                  {{ r.offline }}
                </td>
              </tr>
            </tbody>
          </table>
        </div></template
      >
    </template>
  </component>
</template>
<style scoped>
.patrol-manage { color: var(--wu-accent); padding-inline: 0; }
.page-empty { margin-top: 16px; }
.enable-preview {
  padding: 16px;
  background: #f6f3fc;
  border-radius: 10px;
  font-size: 14px;
}
.enable-preview div {
  margin-top: 12px;
  display: flex;
  gap: 12px;
}
.ops {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  margin: 8px 0;
}
.patrol-panel {
  margin: 16px 0;
  padding: 4px 0;
}
.patrol-row,
.patrol-switch {
  display: flex;
  align-items: center;
  gap: 14px;
}
.patrol-row {
  flex-wrap: wrap;
}
.disk-icon {
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  border-radius: 12px;
  color: #6442b7;
  background: #f1edfc;
}
.patrol-copy {
  flex: 1 1 270px;
}
.patrol-copy h2 {
  margin: 0;
  font-size: 17px;
  font-weight: 650;
  line-height: 1.45;
}
.patrol-copy p {
  font-size: 13px;
  line-height: 1.6;
  color: #625b72;
  margin: 3px 0 0;
}
.patrol-row .patrol-switch {
  gap: 10px;
  padding: 8px 6px;
  min-height: 46px;
  color: #625b72;
  font-size: 14px;
  font-weight: 500;
  white-space: nowrap;
  margin-left: auto;
}
.patrol-switch i {
  display: block;
  position: relative;
  width: 48px;
  height: 28px;
  border-radius: 20px;
  background: #787485;
}
.patrol-switch i::after {
  content: "";
  position: absolute;
  inset: 4px auto auto 4px;
  width: 20px;
  height: 20px;
  border-radius: 50%;
  background: white;
  box-shadow: 0 1px 3px #241f4266;
}
.patrol-switch[aria-checked="true"] i {
  background: #6744bf;
}
.patrol-switch[aria-checked="true"] i::after {
  transform: translateX(20px);
}
.patrol-row .patrol-switch:disabled {
  cursor: not-allowed;
  opacity: 1;
  color: #70697c;
  background: transparent;
}
.patrol-switch[aria-checked="false"]:disabled i {
  background: #c9c5d2;
}
.patrol-switch[aria-busy="true"] {
  cursor: wait;
}
@media (prefers-reduced-motion: no-preference) {
  .patrol-switch i {
    transition: background 0.16s;
  }
  .patrol-switch i::after {
    transition: transform 0.16s ease-out;
  }
}
nav {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
select {
  max-width: 320px;
}
.periods {
  overflow: auto;
  min-height: 120px;
}
meter {
  accent-color: teal;
}
.worktree-row {
  margin-top: 22px;
  align-items: flex-start;
}
.patrol-row .patrol-switch,
.patrol-panel .tree-link {
  background: transparent;
  border: 0;
  box-shadow: none;
  border-radius: 0;
}
.patrol-panel .tree-link {
  display: inline-flex;
  color: #6442b7;
  font-size: 13px;
  font-weight: 500;
  min-height: 0;
  padding: 4px 0;
  margin-top: 3px;
}
.tree-link:hover {
  text-decoration: underline;
}
.tree-list {
  font-size: 13px;
  color: #625b72;
  overflow-wrap: anywhere;
  max-height: 260px;
  overflow: auto;
  margin: 4px 0 0 56px;
}
.removal {
  display: grid;
  gap: 3px;
  padding: 8px 0;
}
.removal strong {
  color: #322a40;
}
@media (max-width: 640px) {
  .patrol-row {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: start;
  }
  .disk-icon {
    display: none;
  }
  .tree-list {
    margin-left: 0;
  }
}
</style>
