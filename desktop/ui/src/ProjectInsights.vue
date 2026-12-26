<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

type Delta = { from: number; delta: number; types: Record<string, number> };
type Policy = {
  capacity: number;
  growth: number;
  trees: number;
  versions: number;
  snooze: number;
  hours: number;
  keep: number;
  automatic: boolean;
  types: string[];
};
type Tree = {
  path: string;
  source: string;
  state: string;
  verified: boolean;
  aliases?: string[];
  branch?: string;
  localChanges?: boolean;
  bytes?: number;
  merge?: string;
  reason?: string;
  target?: string;
  task?: string;
  disk?: { logical: number; time: number; types: Record<string, number> };
};
export type Project = {
  id: string;
  repo: string;
  time: number;
  common?: string;
  partial?: boolean;
  trees: Tree[];
  count: number;
  bytes: number;
  estimate: number;
  sharedTotal: number;
  types: Record<string, number>;
  day?: Delta;
  week?: Delta;
  versions: number;
  policy?: Policy;
};
type Process = {
  pid: number;
  birth: string;
  name: string;
  memory?: number;
  task?: string;
  cpu?: number;
  gpu?: number;
  vram?: number;
  ports: number[];
  shared: boolean;
  evidence: string;
  owners: string[];
};
type Snapshot = {
  time: number;
  project: string;
  scan: number;
  portsComplete: boolean;
  unknown: number;
  processes: Process[];
  containers?: { id: string; owners: string[]; shared: boolean }[];
};
const props = defineProps<{
  projects: Project[];
  scheduled?: boolean;
  format: (n: number) => string;
}>();
const emit = defineEmits<{
  run: [action: string, values: string[]];
  history: [];
  processes: [];
}>();
const selected = ref("");
defineExpose({ selectProject(id: string) {
  if (props.projects.some(g => g.id === id)) selected.value = id;
}});
const current = computed(
  () =>
    props.projects.find((g) => g.id === selected.value) ?? props.projects[0],
);
const sample = ref<Snapshot>();
const loading = ref(false),
  error = ref("");
let request = 0;
const clock = ref(Date.now() / 1000);
const timer = window.setInterval(() => (clock.value = Date.now() / 1000), 5000);
onUnmounted(() => {
  request++;
  window.clearInterval(timer);
});
const gib = 1024 ** 3;
const defaults = (): Policy => ({
  capacity: 0,
  growth: 0,
  trees: 0,
  versions: 0,
  hours: 72,
  keep: 1,
  types: [],
  automatic: false,
  snooze: 0,
});
const form = ref<Policy>(defaults());
watch(
  current,
  (g) => {
    request++;
    loading.value = false;
    error.value = "";
    sample.value = undefined;
    const l = g?.policy ?? defaults();
    form.value = {
      ...l,
      types: [...l.types],
      capacity: l.capacity / gib,
      growth: l.growth / gib,
      snooze: Math.max(0, l.snooze - Math.floor(Date.now() / 1000)),
    };
  },
  { immediate: true },
);
async function refresh() {
  const g = current.value;
  if (!g) return;
  const seq = ++request;
  loading.value = true;
  error.value = "";
  try {
    const v = await invoke<Snapshot>("worktree_manager", {
      action: "sample_project",
      values: [g.id],
    });
    if (seq !== request) return;
    if (v.project !== current.value?.id || v.scan !== current.value?.time)
      throw new Error("盘点已变化，请刷新。");
    sample.value = v;
    clock.value = Date.now() / 1000;
  } catch (e) {
    if (seq === request) error.value = String(e);
  } finally {
    if (seq === request) loading.value = false;
  }
}
function save() {
  const l = form.value;
  emit("run", "project_settings", [
    current.value.id,
    JSON.stringify({
      ...l,
      capacity: Math.round(l.capacity * gib),
      growth: Math.round(l.growth * gib),
    }),
  ]);
}
const when = (t: number) => new Date(t * 1000).toLocaleString();
const delta = (n?: number) =>
  n == null
    ? "未知"
    : (n > 0 ? "+" : n < 0 ? "−" : "") + props.format(Math.abs(n));
const size = (n?: number) => (n == null ? "未知" : props.format(n));
const pct = (v?: number) => (v == null ? "未知" : v.toFixed(1) + "%");
const types = computed(() => [
  ...new Set(
    [
      current.value?.types,
      current.value?.day?.types,
      current.value?.week?.types,
    ].flatMap((m) => Object.keys(m ?? {})),
  ),
]);
</script>

<template>
  <section class="insights">
    <div class="toolbar">
      <select
        v-if="current"
        aria-label="查看项目"
        :value="current.id"
        @change="selected = ($event.target as HTMLSelectElement).value"
      >
        <option v-for="g in projects" :key="g.id" :value="g.id">
          {{ g.repo }}
        </option>
      </select>
      <button type="button" class="outline" @click="emit('run', 'scan', [])">
        重新扫描
      </button>
    </div>
    <p v-if="!current">
      扫描常用目录后，可以跨盘查看同一项目的工作树、资源与增长。
    </p>
    <template v-else>
      <small
        >盘点于 {{ when(current.time) }}
        {{ clock - current.time > 3600 ? " · 已过期" : "" }}
        {{ current.partial ? " · 部分数据不可用" : "" }}</small
      >
      <template v-if="current.common">
        <div class="totals">
          <div>
            缓存独占<b>{{ size(current.bytes) }}</b>
          </div>
          <div>
            较昨日<b>{{ delta(current.day?.delta) }}</b>
          </div>
          <div>
            较上周<b>{{ delta(current.week?.delta) }}</b>
          </div>
          <div>
            预计可回收<b>{{ size(current.estimate) }}</b>
          </div>
        </div>
        <small
          >所有项目的共享缓存共
          {{
            size(current.sharedTotal)
          }}，已按文件去重，不分摊到项目。实测净变化见回收记录。</small
        >
        <details>
          <summary>增长明细 · {{ current.versions }} 个受托输出版本</summary>
          <p>
            昨日基线 {{ current.day ? when(current.day.from) : "未知" }} ·
            上周基线 {{ current.week ? when(current.week.from) : "未知" }}
          </p>
          <small v-if="!current.day || !current.week"
            >基线缺失、扫描范围变化或中间有断档时不推算。重新扫描可补充今天的记录。</small
          >
          <table>
            <thead>
              <tr>
                <th>缓存类别</th>
                <th>独占</th>
                <th>日变化</th>
                <th>周变化</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="k in types" :key="k">
                <td>{{ k }}</td>
                <td>{{ size(current.types[k] ?? 0) }}</td>
                <td>{{ delta(current.day?.types[k]) }}</td>
                <td>{{ delta(current.week?.types[k]) }}</td>
              </tr>
            </tbody>
          </table>
        </details>
        <section>
          <div class="toolbar">
            <h3>实时资源</h3>
            <button type="button" :disabled="loading" @click="refresh">
              {{ loading ? "采样中…" : "刷新资源" }}
            </button>
            <button type="button" @click="emit('processes')">
              查看本机进程
            </button>
          </div>
          <p v-if="error" role="alert">{{ error }}</p>
          <small v-else-if="!sample"
            >按程序路径、任务登记与进程创建时间匹配。查询只读取本机状态。</small
          >
          <template v-if="sample">
            <small
              >{{ when(sample.time) }}
              {{ clock - sample.time > 30 ? " · 采样已过期" : "" }} · 全机
              {{ sample.unknown }} 个进程无法归属</small
            >
            <p v-if="!sample.processes.length">暂未匹配到此项目的进程。</p>
            <table v-else>
              <thead>
                <tr>
                  <th>进程 / PID</th>
                  <th>CPU</th>
                  <th>内存</th>
                  <th>GPU</th>
                  <th>显存</th>
                  <th>监听端口</th>
                </tr>
              </thead>
              <tbody v-for="r in sample.processes" :key="r.pid + '-' + r.birth">
                <tr>
                  <td>{{ r.name }} · {{ r.pid }}</td>
                  <td>{{ pct(r.cpu) }}</td>
                  <td>{{ size(r.memory) }}</td>
                  <td>{{ pct(r.gpu) }}</td>
                  <td>{{ size(r.vram) }}</td>
                  <td>
                    {{
                      sample.portsComplete ? r.ports.join(", ") || "无" : "未知"
                    }}
                  </td>
                </tr>
                <tr>
                  <td colspan="6">
                    <small
                      >{{ r.shared ? "共享" : "独占" }} · {{ r.evidence }}
                      {{ r.task ? " · 任务 " + r.task : "" }} ·
                      {{ r.owners.join(" / ") }}</small
                    >
                  </td>
                </tr>
              </tbody>
            </table>
            <p v-if="!sample.containers">Docker 状态未知</p>
            <small v-else-if="!sample.containers.length"
              >未发现关联的 Docker 挂载。</small
            >
            <p v-for="c in sample.containers" :key="c.id">
              Docker · {{ c.id.slice(0, 12) }} ·
              {{ c.shared ? "共享" : "独占" }}挂载 · {{ c.owners.join(" / ") }}
            </p>
          </template>
        </section>
        <details>
          <summary>
            项目提醒与完工回收 ·
            {{ current.policy?.automatic ? "已授权" : "未开启自动回收" }}
          </summary>
          <form @submit.prevent="save">
            <small
              >任一指标超限时提醒一次，回落后再次超限才提醒。填 0
              关闭该项。提醒不会触发清理。「可以清理」里的磁盘预算授权独立生效。</small
            >
            <div class="limits">
              <label
                >缓存容量 GiB<input
                  type="number"
                  min="0"
                  step="0.1"
                  required
                  v-model.number="form.capacity"
              /></label>
              <label
                >日增长 GiB<input
                  type="number"
                  min="0"
                  step="0.1"
                  required
                  v-model.number="form.growth"
              /></label>
              <label
                >工作树数<input
                  type="number"
                  min="0"
                  required
                  v-model.number="form.trees"
              /></label>
              <label
                >输出版本数<input
                  type="number"
                  min="0"
                  required
                  v-model.number="form.versions"
              /></label>
            </div>
            <label
              >提醒时间
              <select v-model.number="form.snooze">
                <option :value="0">下次巡检</option>
                <option :value="86400">延迟一天</option>
                <option :value="604800">延迟一周</option>
                <option
                  v-if="form.snooze && ![86400, 604800].includes(form.snooze)"
                  :value="form.snooze"
                >
                  保持延迟
                </option>
              </select></label
            >
            <label
              ><input type="checkbox" v-model="form.automatic" />
              仅自动回收已核实完工的 Deck 受托输出</label
            >
            <template v-if="form.automatic">
              <div class="options">
                <label
                  v-for="name in [
                    'Rust 构建缓存',
                    'Go 构建缓存',
                    'Python 字节码',
                  ]"
                  :key="name"
                  ><input type="checkbox" :value="name" v-model="form.types" />
                  {{ name }}</label
                >
              </div>
              <div class="options">
                <label
                  >完工且闲置满
                  <select v-model.number="form.hours">
                    <option :value="24">24 小时</option>
                    <option :value="72">72 小时</option>
                    <option :value="168">7 天</option>
                  </select></label
                >
                <label
                  >每类保留最新
                  <input
                    type="number"
                    min="0"
                    max="10000"
                    required
                    v-model.number="form.keep"
                  />
                  个任务版本</label
                >
              </div>
              <small
                >不处理外部、在用、离线或未核实的输出。删除不可撤销。中断后可从回收记录核对状态。</small
              >
            </template>
            <small v-if="!scheduled"
              >常用目录巡检未运行，恢复巡检后生效。</small
            >
            <div class="options">
              <button
                type="submit"
                class="primary"
                :disabled="form.automatic && !form.types.length"
              >
                保存设置
              </button>
              <button
                v-if="current.policy"
                type="button"
                @click="emit('run', 'project_revoke', [current.id])"
              >
                撤销项目设置和授权
              </button>
            </div>
          </form>
        </details>
        <button type="button" @click="emit('history')">
          回收记录与中断核对 →
        </button>
      </template>
      <h3>工作树与登记 · {{ current.trees.length }}</h3>
      <small v-if="current.common">公共目录 {{ current.common }}</small>
      <article v-for="t in current.trees" :key="t.path">
        <strong>{{ t.source }}{{ t.branch ? " · " + t.branch : "" }}</strong>
        <span
          >{{ t.state !== t.source ? t.state : "" }}
          {{ t.localChanges ? " · 本地有改动" : "" }}
          {{ t.merge ? " · " + t.merge : "" }}
          {{ t.bytes != null ? " · 缓存 " + size(t.bytes) : "" }}</span
        >
        <small>{{ t.path }} {{ t.task ? " · 任务 " + t.task : "" }}</small>
        <small v-if="t.disk"
          >索引逻辑大小 {{ size(t.disk.logical) }} · {{ when(t.disk.time) }} ·
          不含嵌套项目</small
        >
        <small v-else-if="t.verified"
          >完整磁盘索引未知，当前仅统计可核实的缓存。</small
        >
        <small v-if="t.aliases && t.aliases.length > 0"
          >登记与扫描来源 {{ t.aliases.join(" / ") }}</small
        >
      </article>
    </template>
  </section>
</template>
<style scoped>
.insights {
  display: grid;
  gap: 12px;
  min-width: 0;
  font-size: 13px;
  overflow-wrap: anywhere;
  color: var(--ink);
}
.toolbar,
.options {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
.toolbar > select,
.toolbar h3 {
  flex: 1;
  min-width: 0;
}
.totals,
.limits {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 10px;
}
.totals {
  border-block: 1px solid var(--line);
  padding: 16px 0;
  color: var(--muted);
}
.totals b {
  display: block;
  color: var(--ink);
  font-size: 19px;
  margin-top: 6px;
  letter-spacing: -0.03em;
}
h3,
p {
  margin: 4px 0;
}
h3 {
  font-size: 15px;
}
small {
  display: block;
  font-size: 12px;
  color: var(--muted);
  line-height: 1.55;
}
section section,
details,
article {
  border-bottom: 1px solid var(--line);
  padding: 8px 0 14px;
}
article {
  display: grid;
  gap: 5px;
}
summary {
  cursor: pointer;
  font-weight: 600;
  margin-bottom: 8px;
}
form {
  display: grid;
  gap: 14px;
  padding-top: 8px;
}
input[type="number"],
select {
  border: 1px solid var(--line);
  background: transparent;
  color: inherit;
  padding: 7px;
  border-radius: 6px;
  font: inherit;
  max-width: 100%;
  min-width: 0;
}
input[type="number"] {
  width: 75px;
}
.limits input {
  display: block;
  margin-top: 6px;
  width: 95%;
}
input {
  accent-color: var(--purple);
}
table {
  width: 100%;
  font-variant-numeric: tabular-nums;
  margin-top: 10px;
  border-collapse: collapse;
}
th,
td {
  text-align: left;
  padding: 6px 4px;
  vertical-align: top;
}
th {
  font-size: 12px;
  color: var(--muted);
}
tbody {
  border-bottom: 1px solid var(--line);
}
@media (max-width: 750px) {
  .totals,
  .limits {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}
</style>
