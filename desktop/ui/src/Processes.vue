<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import Feedback from "./Feedback.vue";
import Docker from "./Docker.vue";
import Resident from "./Resident.vue";
import { computed, ref, onBeforeUnmount, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import {
  RefreshCw,
  Search,
  AppWindow,
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
} from "@lucide/vue";
defineProps<{ size: (n: number | null) => string }>();
const reasons = {
  host: "宿主或上级进程",
  visible: "有可见窗口",
  protected: "系统或受保护程序",
  account: "账号或权限不匹配",
  unknown: "身份不可用",
};
const outcomes = {
  timeout: "确认已超时，未执行。请重新核对",
  pending: "待核实",
  exited: "已确认退出",
  changed: "身份或权限变化，已跳过",
  unavailable: "不可访问或已退出",
  cancelled: "已取消",
  unconfirmed: "未确认，请核对",
};
type Row = {
  pid: number;
  birth: string;
  name: string;
  parent: number | null;
  ports: number[];
  memory: number | null;
  cpu: number | null;
  gpu: number | null;
  vram: number | null;
  task: string | null;
  icon: string | null;
  reason: keyof typeof reasons | null;
  known: boolean;
};
type View = {
  generation: number;
  report: {
    history?: {
      id: number;
      stamp: number;
      status: keyof typeof outcomes;
      matching_pid: number | null;
    }[];
    rows: Row[];
    ports_complete: boolean;
  };
};
type Result = { pid: number; status: keyof typeof outcomes };
const readFailed = ref(false);
const view = ref<View>(),
  selected = ref<string[]>([]),
  busy = ref(false),
  info = ref(""),
  results = ref<Result[]>([]);
const filter = ref(""),
  group = ref("all"),
  page = ref(0);
let turn = 0,
  timer = 0;
const stale = ref(false);
const chosen = computed(() =>
  rows.value.filter((r) => selected.value.includes(key(r))),
);
const hiddenCount = computed(
  () =>
    selected.value.length -
    current.value.filter((r) => selected.value.includes(key(r))).length,
);
const tab = ref("process"),
  detail = ref(""),
  stamp = ref("");
const tabs = {
  process: "进程列表",
  resident: "Ollama 驻留模型",
  docker: "Docker 资源",
};
const metrics = { cpu: "CPU", memory: "内存", gpu: "GPU", vram: "显存" };
type Sort = keyof typeof metrics;
const sort = ref<Sort>("memory"),
  desc = ref(true);
const grid = ref<HTMLElement>();
watch([page, filter, group, sort, desc], () => {
  if (grid.value) grid.value.scrollTop = 0;
});
function order(k: Sort) {
  desc.value = k === sort.value ? !desc.value : true;
  sort.value = k;
  page.value = 0;
}
function percent(x: number | null) {
  return x == null ? "—" : x.toFixed(1) + "%";
}
function chain(r: Row) {
  const names = [r.name],
    seen = new Set([r.pid]);
  let parent = r.parent;
  while (parent && !seen.has(parent)) {
    seen.add(parent);
    const p = rows.value.find((x) => x.pid === parent);
    if (!p) break;
    names.unshift(p.name);
    parent = p.parent;
  }
  return names.join(" → ");
}
function origin(r: Row) {
  if (r.task) return "AI 任务";
  if (r.parent && rows.value.some((p) => p.pid === r.parent && p.task))
    return "疑似 AI";
  return "未知";
}
function key(row: Row) {
  return row.pid + "/" + row.birth;
}
function target({ pid, birth }: Row) {
  return { pid, birth };
}
const rows = computed(() => view.value?.report.rows ?? []);
const filtered = computed(() =>
  rows.value
    .filter(
      (r) =>
        (group.value === "all" ||
          (group.value === "ai" && !!r.task) ||
          (group.value === "gpu" && (r.gpu ?? 0) > 0) ||
          (group.value === "known"
            ? r.known
            : group.value === "unknown"
              ? !r.known
              : group.value === "ports"
                ? r.ports.length > 0
                : group.value === "orphan" && !r.parent)) &&
        [r.name, r.task ?? "", String(r.pid), ...r.ports.map(String)].some(
          (s) => s.toLowerCase().includes(filter.value.trim().toLowerCase()),
        ),
    )
    .sort((a, b) => {
      const x = a[sort.value],
        y = b[sort.value];
      return x == null || y == null
        ? Number(x == null) - Number(y == null)
        : desc.value
          ? y - x
          : x - y;
    }),
);
const current = computed(() =>
  filtered.value.slice(page.value * 40, page.value * 40 + 40),
);
watch([filter, group], () => (page.value = 0));
watch(
  filtered,
  (list) =>
    (page.value = Math.min(
      page.value,
      Math.max(0, Math.ceil(list.length / 40) - 1),
    )),
);
function reset(notify = true) {
  ++turn;
  clearTimeout(timer);
  stale.value = false;
  detail.value = "";
  if (notify && (busy.value || view.value))
    void Promise.resolve(invoke("close_processes")).catch(() => {});
  view.value = undefined;
  selected.value = [];
  results.value = [];
  page.value = 0;
  info.value = "";
  readFailed.value = false;
}
async function refresh() {
  if (busy.value) return;
  const prior = selected.value;
  const id = ++turn;
  info.value = "";
  readFailed.value = false;
  busy.value = true;
  try {
    const next = await invoke<View | null>("read_processes");
    if (id !== turn || !next) return;
    view.value = next;
    clearTimeout(timer);
    stale.value = false;
    timer = window.setTimeout(() => {
      stale.value = true;
    }, 60000);
    stamp.value = new Date().toLocaleTimeString(language());
    selected.value = rows.value
      .filter((r) => !r.reason && !!r.birth && prior.includes(key(r)))
      .map(key);
    if (!rows.value.some((r) => key(r) === detail.value)) detail.value = "";
    const skipped = prior.filter((k) => !selected.value.includes(k));
    if (skipped.length)
      info.value =
        "已退出、身份或权限变化，已取消勾选 PID " +
        skipped.map((k) => k.split("/")[0]).join("、");
  } catch {
    if (id === turn) {
      readFailed.value = true;
      info.value = view.value
        ? "刷新失败，仍显示上次读取的结果。"
        : "无法读取进程，请重新核对本机权限。";
    }
  } finally {
    busy.value = false;
  }
}
async function act(row?: Row) {
  if (busy.value || !view.value) return;
  const targets = rows.value
    .filter((r) => !r.reason && selected.value.includes(key(r)))
    .map(target);
  if (
    !row &&
    (!targets.length ||
      targets.length > 10 ||
      targets.length !== selected.value.length)
  )
    return;
  const id = turn;
  const action = row
    ? { kind: "known", target: target(row), value: !row.known }
    : { kind: "stop", targets };
  busy.value = true;
  info.value = "";
  readFailed.value = false;
  try {
    const response = await invoke<{
      changed: boolean;
      affected?: number[];
      results: Result[];
    }>("process_action", { generation: view.value.generation, action });
    if (id !== turn) return;
    if (!response.changed) {
      info.value = "未执行，已保留当前选择。";
      return;
    }
    if (row) {
      const value = !row.known;
      for (const item of rows.value)
        if ((response.affected ?? [row.pid]).includes(item.pid))
          item.known = value;
      info.value = row.known ? "已加入已知程序。" : "已移至未标记。";
      return;
    }
    results.value = response.results;
    const exited = new Set(
      response.results.filter((r) => r.status === "exited").map((r) => r.pid),
    );
    view.value.report.rows = rows.value.filter((r) => !exited.has(r.pid));
    selected.value = selected.value.filter((k) =>
      response.results.some(
        (r) =>
          (r.status === "timeout" || r.status === "cancelled") &&
          k.startsWith(r.pid + "/"),
      ),
    );
  } catch {
    if (id === turn) {
      if (!row) {
        results.value = targets.map((t) => ({
          pid: t.pid,
          status: "unconfirmed",
        }));
        selected.value = [];
      }
      readFailed.value = true;
      info.value = "无法确认操作结果，请刷新核对，不会自动重试。";
    }
  } finally {
    busy.value = false;
  }
}
function hide() {
  if (document.hidden) {
    reset();
    filter.value = "";
  }
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  reset();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <main>
    <header>
      <div>
        <h1>{{ tr('本机进程') }}</h1>
        <span
          >{{ tr('{0} · 不读取命令行或会话 {1}', view ? tr('采样于 {0}', displayMessage(stamp)) : tr('仅读取本机数据'), stale ? tr('· 数据可能已变化，操作前会重新核对') : "") }}</span
        >
      </div>
      <div v-if="tab === 'process'" class="actions">
        <button v-if="view" :disabled="busy" @click="reset()">{{ tr('清空列表') }}</button
        ><button
          :class="view ? 'outline' : 'primary'"
          data-read-processes
          :disabled="busy"
          @click="refresh"
        >
          <RefreshCw />{{ view ? tr('刷新') : tr('读取进程') }}
        </button>
      </div>
    </header>
    <div class="tabs" role="group" :aria-label="tr('本机资源')">
      <button
        v-for="(label, k) in tabs"
        :key="k"
        :aria-pressed="tab === k"
        @click="tab = k"
      >
        {{ displayMessage(label) }}
      </button>
    </div>
    <div v-show="tab === 'process'">
      <Feedback v-if="busy || info" class="process-feedback"
        :tone="readFailed ? 'error' : 'info'" :urgent="readFailed"
        :reveal="readFailed" :title="busy ? tr('等待本机确认或核对…') : displayMessage(info)" />
      <section v-if="!view && !busy && !readFailed" class="empty page-empty">
        <AppWindow aria-hidden="true" />
        <h2>{{ tr('尚未读取本机进程') }}</h2>
        <span>{{ tr('读取进程后，可按资源占用排序，查看监听端口与启动来源。停止前将重新核对身份。') }}</span>
      </section>

      <section v-if="results.length">
        <button class="outline" :disabled="busy" @click="refresh">{{ tr(' 只读核对 ') }}</button>
        <p v-for="r in results" :key="r.pid">
          PID {{ r.pid }} · {{ displayMessage(outcomes[r.status]) }}
        </p>
      </section>
      <details v-if="view?.report.history?.length">
        <summary>{{ tr('本机停止记录 · 截至 {0}', displayMessage(stamp)) }}</summary>
        <p v-for="entry in view.report.history" :key="entry.id">
          #{{ entry.id }} ·
          {{ new Date(entry.stamp * 1000).toLocaleString(language()) }} ·
          {{ displayMessage(outcomes[entry.status]) ?? tr('未知') }}
          <span v-if="entry.status !== 'exited'">{{ entry.matching_pid ? tr('原实例仍在列表中，PID {0}', entry.matching_pid) : tr('未匹配原实例，不能据此确认已退出') }}</span>
        </p>
      </details>
      <section v-if="view">
        <div class="tools">
          <div class="search">
            <Search /><input
              data-filter
              type="search"
              v-model="filter"
              :placeholder="tr('名称、PID 或监听端口')"
              :aria-label="tr('搜索进程')"
            />
          </div>
          <select v-model="group" :aria-label="tr('进程分组')">
            <option value="all">{{ tr('全部') }}</option>
            <option value="ai">{{ tr('AI 任务') }}</option>
            <option value="gpu">{{ tr('使用 GPU') }}</option>
            <option value="ports">{{ tr('有监听端口') }}</option>
            <option value="orphan">{{ tr('父进程未知') }}</option>
            <option value="known">{{ tr('已知程序') }}</option>
            <option value="unknown">{{ tr('未标记') }}</option>
          </select>
          <button
            data-stop-selected
            class="outline"
            :disabled="busy || !selected.length || selected.length > 10"
            @click="act()"
          >{{ tr(' 停止选中项（{0}） ', selected.length) }}</button>
        </div>
        <details v-if="selected.length">
          <summary>{{ tr(' 已选 {0} 项 · 当前页外 {1} 项 ', selected.length, hiddenCount) }}</summary>
          <button
            v-for="r in chosen"
            :key="key(r)"
            class="outline"
            :disabled="busy"
            @click="selected = selected.filter((k) => k !== key(r))"
          >
            {{ r.name }} · PID {{ r.pid }} ×
          </button>
        </details>
        <p class="meta">
          {{ filtered.length }}{{ tr(' 个进程 · 最多选 10 项 · 停止前逐项核对') }}<button
            v-if="selected.length"
            :disabled="busy"
            @click="selected = []"
          >{{ tr(' 取消全部选择 ') }}</button>
        </p>
        <p v-if="!view.report.ports_complete" role="status">{{ tr(' 部分 TCP 监听信息无法读取，未列出的端口状态未知。 ') }}</p>

        <div ref="grid" class="grid">
          <table>
            <thead>
              <tr>
                <th>{{ tr('程序与进程号') }}</th>
                <th>{{ tr('启动来源') }}</th>
                <th
                  v-for="(name, k) in metrics"
                  :key="k"
                  :aria-sort="
                    sort !== k ? 'none' : desc ? 'descending' : 'ascending'
                  "
                >
                  <button @click="order(k)">
                    {{ name
                    }}<component
                      :is="
                        sort !== k ? ArrowUpDown : desc ? ArrowDown : ArrowUp
                      "
                    />
                  </button>
                </th>
                <th>{{ tr('TCP 监听') }}</th>
                <th>{{ tr('分组') }}</th>
              </tr>
            </thead>
            <tbody>
              <template v-for="r in current" :key="key(r)"
                ><tr :class="{ picked: selected.includes(key(r)) }">
                  <td>
                    <div class="identity">
                      <input
                        :aria-label="tr('选择 {0} {1}', r.name, r.pid)"
                        type="checkbox"
                        v-model="selected"
                        :value="key(r)"
                        :disabled="
                          busy ||
                          !!r.reason ||
                          !r.birth ||
                          (selected.length >= 10 && !selected.includes(key(r)))
                        "
                      /><img
                        v-if="r.icon"
                        :src="r.icon"
                        alt=""
                        width="22"
                        height="22"
                      /><AppWindow v-else /><button
                        class="name"
                        :aria-expanded="detail === key(r)"
                        @click="detail = detail === key(r) ? '' : key(r)"
                      >
                        {{ r.name
                        }}<small
                          >{{ tr('PID {0} · 父进程 {1}', r.pid, r.parent ?? tr('未知')) }}</small
                        >
                      </button>
                    </div>
                    <div v-if="r.reason">{{ displayMessage(reasons[r.reason]) }}</div>
                  </td>
                  <td>
                    <span :class="{ ai: r.task }">{{ displayMessage(origin(r)) }}</span>
                  </td>
                  <td>{{ percent(r.cpu) }}</td>
                  <td>{{ size(r.memory) }}</td>
                  <td>
                    {{ percent(r.gpu)
                    }}<meter v-if="r.gpu != null" max="100" :value="r.gpu" />
                  </td>
                  <td>{{ r.vram == null ? "—" : size(r.vram) }}</td>
                  <td>
                    {{ r.ports.join(", ") || (view.report.ports_complete ? "—" : tr('未知')) }}
                  </td>
                  <td>
                    <button
                      :disabled="busy || !r.birth || r.reason === 'unknown'"
                      @click="act(r)"
                    >
                      {{ r.known ? tr('取消已知') : tr('标为已知') }}
                    </button>
                  </td>
                </tr>
                <tr v-if="detail === key(r)">
                  <td colspan="8" class="extra">
                    {{ chain(r) }} ·
                    {{ r.task ? tr('Desktop 受托任务 {0}，PID 和创建时间匹配', r.task) : origin(r) === "疑似 AI" ? tr('仅父进程匹配受托任务，无法确认发起者') : tr('没有匹配的启动记录，无法确认发起者') }}
                  </td>
                </tr></template
              >
            </tbody>
          </table>
        </div>
        <details>
          <summary>{{ tr('资源与启动来源说明') }}</summary>{{ tr(' GPU 显示采样期间最忙引擎的利用率，显存为专用显存。— 表示没有采样。AI 任务表示关联了本机受托启动记录，无法据此判断是否由 AI 自主决定。点击进程名可查看依据。 ') }}</details>
        <p v-if="!filtered.length">{{ tr('没有匹配的进程') }}</p>
        <footer v-if="filtered.length > 40">
          <button :disabled="!page" @click="page--">{{ tr('上一页') }}</button>{{ tr('第 ') }}{{ page + 1 }}{{ tr(' 页') }}<button
            :disabled="(page + 1) * 40 >= filtered.length"
            @click="page++"
          >{{ tr(' 下一页 ') }}</button>
        </footer>
      </section>
    </div>
    <Resident v-show="tab === 'resident'" :size="size" /><Docker
      v-show="tab === 'docker'"
    />
  </main>
</template>
<style scoped>
.tools {
  flex-wrap: wrap;
}
td,
th {
  text-align: left;
  overflow-wrap: anywhere;
  white-space: normal;
}
td label {
  margin: 0;
  padding: 0;
  overflow-wrap: anywhere;
}
td div {
  font-size: 13px;
  color: #625b70;
  padding-left: 22px;
}
td button {
  white-space: nowrap;
  color: #573999;
}

.tabs,
.identity {
  display: flex;
  align-items: center;
  gap: 10px;
}
.process-feedback { margin-block: 12px; }
.actions { flex-shrink: 0; }
.tabs {
  gap: 20px;
  border-bottom: 1px solid #e6e1ef;
  margin-bottom: 16px;
}
.tabs button,
td button,
th button,
.meta button {
  background: transparent;
  color: #625b70;
  padding: 8px 4px;
}
.tabs [aria-pressed="true"],
th:not([aria-sort="none"]) button,
.meta button {
  color: #6842bb;
}
.tabs [aria-pressed="true"] {
  box-shadow: inset 0 -3px #7852ce;
}
.grid {
  overflow: auto;
  max-height: 62vh;
}
table {
  width: 100%;
  min-width: 840px;
  table-layout: auto;
  font-variant-numeric: tabular-nums;
}
th {
  position: sticky;
  top: 0;
  background: #f8f7fb;
  z-index: 1;
}
td,
th {
  padding: 7px;
  white-space: nowrap;
  font-size: 13px;
}
th svg {
  width: 14px;
}
td .identity {
  padding: 0;
  gap: 6px;
}
.identity input {
  width: 16px;
  margin: 0;
  accent-color: #6842bb;
}
.identity img,
.identity svg {
  flex: none;
}
td .name {
  display: block;
  color: #231c38;
  text-align: left;
  white-space: normal;
  max-width: 210px;
  padding: 2px;
}
small {
  display: block;
  color: #756b88;
  font-weight: 400;
}
.ai {
  background: #eee8ff;
  color: #6038ae;
  border-radius: 5px;
  padding: 3px 6px;
}
.picked,
.extra {
  background: #f6f3ff;
}
td.extra {
  white-space: normal;
}
meter {
  display: block;
  width: 60px;
  height: 7px;
}
details {
  padding: 10px 18px;
  font-size: 13px;
  color: #625b70;
}
summary {
  cursor: pointer;
}

header {
  margin-bottom: 12px;
}
header span {
  font-size: 13px;
  color: #625b70;
}
.actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}
.tabs button {
  border-radius: 0;
  padding: 10px 12px;
}
.tools select {
  border: 1px solid #ded9e9;
  border-radius: 8px;
  padding: 8px 12px;
  background: white;
  color: #392956;
  font: inherit;
}
.tools {
  justify-content: flex-start;
  padding: 14px 18px;
  gap: 12px;
}
.tools button {
  margin-left: auto;
}
[data-stop-selected]:enabled {
  color: #a72944;
  border-color: #efc5cf;
  background: #fff5f6;
}
section .meta {
  display: flex;
  align-items: center;
  margin: 0;
  padding: 0 18px 12px;
}
.meta button {
  margin-left: 10px;
  padding: 0;
}
small {
  padding: 0;
  font-size: 12px;
}
.grid {
  max-height: clamp(245px, calc(100vh - 368px), 720px);
}
td:first-child,
th:first-child {
  padding-left: 16px;
}
td:last-child,
th:last-child {
  padding-right: 14px;
}
tbody tr:hover {
  background: #faf8ff;
}
</style>
