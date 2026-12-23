<script setup lang="ts">
import { computed, ref, watch, onMounted } from "vue";
import { HardDrive } from "@lucide/vue";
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
type TreeState = {
  enabled: boolean;
  projects: { repo: string; target: string }[];
  rows: string[];
  history: string[];
};
const trees = ref<TreeState>();
const target = ref("main");
const checking = ref(false);
const treeError = ref("");
const expanded = ref(false);
const lineText = (line: string) =>
  /^@\d+$/.test(line)
    ? new Date(Number(line.slice(1)) * 1000).toLocaleString()
    : line;
async function manageTrees(action: string, index?: number) {
  if (checking.value || !running.value) return;
  checking.value = true;
  treeError.value = "";
  try {
    const next = await invoke<TreeState>("worktree_patrol", {
      action,
      target: target.value,
      index,
    });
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
      trees.value = undefined;
      treeError.value = "";
      expanded.value = false;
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
        <h1 data-patrol-title>自动巡检与空间异常提醒</h1>
        <span>空间巡检只读。工作树自动删除需单独授权。</span>
      </div>
      <button :disabled="busy" @click="load()">刷新</button>
    </header>
    <div v-if="compact" class="patrol-row">
      <div class="disk-icon"><HardDrive :size="21" aria-hidden="true" /></div>
      <div class="patrol-copy">
        <h2>自动巡检</h2>
        <p id="patrol-hint">
          {{
            !hasFolders && !running
              ? "自动巡检只检查常用目录。请先添加一个可用的文件夹。"
              : "每天巡检常用目录，每小时检查磁盘空间。空间不足或占用突增时提醒你。"
          }}
        </p>
      </div>
      <button
        type="button"
        class="patrol-switch"
        role="switch"
        aria-label="自动巡检"
        :aria-checked="!!running"
        :aria-busy="busy"
        aria-describedby="patrol-hint"
        :disabled="blocked"
        @click="load(running ? 'stop' : 'enable')"
      >
        {{
          stale
            ? "待确认"
            : busy
              ? "处理中…"
              : running
                ? paused
                  ? "已暂停"
                  : "已开启"
                : "已关闭"
        }}
        <i aria-hidden="true"></i>
      </button>
    </div>
    <button
      data-stop
      v-else-if="running && !hasFolders && !busy"
      :disabled="busy || stale"
      @click="load('stop')"
    >
      关闭旧版巡检与提醒
    </button>
    <button v-else-if="data && !error" @click="emit('manage')">
      在常用目录中管理自动巡检
    </button>
    <p v-if="!compact && data && !hasFolders && !running && !error">
      在「文件盘点」保存常用目录后，就能开启自动巡检。
    </p>
    <section v-if="compact" class="trees">
      <div class="patrol-row">
        <div class="patrol-copy">
          <h2>自动删除 Worktree</h2>
          <p id="tree-hint">
            {{
              !running
                ? "先开启自动巡检，再选择 Git 仓库。"
                : "每小时回收已合入指定本地分支的空闲工作树，保留分支。Hub 项目按工单流程处理。"
            }}
          </p>
        </div>
        <button
          type="button"
          class="patrol-switch"
          role="switch"
          aria-label="自动删除 Worktree"
          :aria-checked="!!trees?.enabled"
          aria-describedby="tree-hint"
          :disabled="!running || blocked || checking || paused || !trees"
          @click="
            trees?.enabled
              ? manageTrees('disable')
              : trees?.projects.length
                ? manageTrees('enable')
                : (expanded = true)
          "
        >
          {{
            checking
              ? "检查中…"
              : trees?.enabled
                ? paused
                  ? "已暂停"
                  : "已开启"
                : "已关闭"
          }}
          <i aria-hidden="true"></i>
        </button>
      </div>
      <template v-if="running">
        <button
          type="button"
          class="tree-link"
          :aria-expanded="expanded"
          @click="expanded = !expanded"
        >
          {{ expanded ? "收起" : "管理仓库与回收记录" }} ·
          {{ trees?.projects.length ?? 0 }}
        </button>
        <button v-if="treeError" @click="manageTrees('read')">重试</button>
        <p v-if="treeError" role="alert">{{ treeError }}</p>
        <div v-if="expanded && trees" class="tree-details">
          <fieldset :disabled="checking || blocked || paused">
            <label
              >本地集成分支
              <input
                v-model.trim="target"
                placeholder="main / master / develop"
                maxlength="220"
            /></label>
            <button
              type="button"
              :disabled="!target"
              @click="manageTrees('add')"
            >
              选择仓库
            </button>
            <p>
              从常用目录选择可信主仓库。新添加或更改分支后需重新开启。只检查授权目录内的工作树。
            </p>
            <div
              v-for="(project, i) in trees.projects"
              :key="project.repo"
              class="tree-project"
            >
              <span
                >{{ project.repo }} →
                <strong>{{ project.target }}</strong></span
              >
              <button type="button" @click="manageTrees('forget', i)">
                取消托管
              </button>
            </div>
            <button
              v-if="trees.projects.length"
              type="button"
              @click="manageTrees('preview')"
            >
              只读预览
            </button>
            <button
              v-if="trees.enabled"
              type="button"
              @click="manageTrees('now')"
            >
              立即巡检回收
            </button>
          </fieldset>
          <div class="tree-list" v-if="trees.rows.length" aria-live="polite">
            <p v-for="(line, i) in trees.rows" :key="i">{{ lineText(line) }}</p>
          </div>
          <details v-if="trees.history.length">
            <summary>最近巡检记录</summary>
            <div class="tree-list">
              <p v-for="(line, i) in trees.history" :key="i">
                {{ lineText(line) }}
              </p>
            </div>
          </details>
        </div>
      </template>
    </section>
    <template v-if="!snoozed">
      <slot />
      <p v-for="line in trends" :key="line">{{ line }}</p>
    </template>
    <div v-if="hasAlert && !snoozed" class="ops">
      <button :disabled="busy" @click="load('later')">一小时后提醒</button>
      <button :disabled="busy" @click="load('ignore')">忽略本次全部提醒</button>
    </div>
    <p v-if="snoozed">提醒已暂缓一小时</p>
    <p v-if="message">{{ message }}</p>
    <p v-if="notice && !snoozed" role="alert">{{ notice }}</p>
    <p
      v-if="
        error ||
        (!compact && (data?.result || (!message && data?.plan.message)))
      "
      role="status"
    >
      {{ error || data?.result || data?.plan.message }}
    </p>
    <template v-if="data && !compact">
      <nav>
        <select v-model="period" :disabled="busy" data-period @change="load()">
          <option value="day">日报</option>
          <option value="week">周报</option>
          <option value="month">月报</option>
        </select>
        <button
          data-export
          :disabled="busy || !data.rows.length"
          @click="load('export')"
        >
          导出 Markdown 并定位
        </button>
      </nav>
      <p v-if="!data.rows.length">暂无完整扫描记录。</p>
      <template v-else>
        <p>最新完整范围 · 每期最后一次样本 · 差量相对上次有效基线</p>
        <div class="periods">
          <table>
            <thead>
              <tr>
                <th>周期起点</th>
                <th>记录天数</th>
                <th>文件数</th>
                <th>逻辑大小</th>
                <th>差量</th>
                <th>排除 / 链接 / 错误 / 离线</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="r in data.rows" :key="r.period">
                <td>
                  {{ r.period }}<br /><small>扫描 #{{ r.scan }}</small>
                </td>
                <td>{{ r.days }}</td>
                <td>{{ r.files }}</td>
                <td>
                  <meter :min="0" :max="max" :value="r.bytes" />
                  {{ size(r.bytes) }}
                </td>
                <td>
                  {{
                    r.delta === null
                      ? "未知"
                      : (r.delta < 0 ? "−" : "+") + size(Math.abs(r.delta))
                  }}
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
.ops {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  margin: 8px 0;
}
.patrol-panel {
  margin: 16px 0;
  padding: 16px 20px;
  background: #fff;
  border: 1px solid #e3deed;
  border-radius: 14px;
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
.trees {
  border-top: 1px solid #e3deed;
  margin-top: 14px;
  padding: 14px 0 0 56px;
}
.tree-link {
  color: #6442b7;
  background: none;
  border: none;
  padding: 6px 0;
}
.tree-details {
  margin-top: 10px;
  font-size: 13px;
  overflow-wrap: anywhere;
}
.tree-details fieldset {
  border: 0;
  margin: 0;
  padding: 0;
  min-width: 0;
}
.tree-details input {
  width: 145px;
  border: 1px solid #c9c4d2;
  border-radius: 6px;
  padding: 7px;
}
.tree-details button {
  margin: 4px 6px;
}
.tree-details summary {
  cursor: pointer;
  padding: 10px 0;
}
.tree-project {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.tree-project button {
  flex-shrink: 0;
}
.tree-list {
  background: #f7f6fb;
  border-radius: 8px;
  max-height: 220px;
  overflow: auto;
  padding: 6px 12px;
}
.tree-list p {
  margin: 6px 0;
}
@media (max-width: 900px) {
  .trees {
    padding-left: 0;
  }
}
</style>
