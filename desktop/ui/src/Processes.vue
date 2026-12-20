<script setup lang="ts">
import Docker from "./Docker.vue";
import Resident from "./Resident.vue";
import { computed, ref, onBeforeUnmount, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { RefreshCw, Search } from "@lucide/vue";
defineProps<{ size: (n: number | null) => string }>();
const reasons = {
  host: "宿主或上级进程",
  visible: "有可见窗口",
  protected: "系统或受保护程序",
  account: "账号或权限不匹配",
  unknown: "身份不可用",
};
const outcomes = {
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
  reason: keyof typeof reasons | null;
  known: boolean;
};
type View = {
  generation: number;
  report: { rows: Row[]; ports_complete: boolean };
};
type Result = { pid: number; status: keyof typeof outcomes };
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
function key(row: Row) {
  return row.pid + "/" + row.birth;
}
function target({ pid, birth }: Row) {
  return { pid, birth };
}
const rows = computed(() => view.value?.report.rows ?? []);
const filtered = computed(() =>
  rows.value.filter(
    (r) =>
      (group.value === "all" ||
        (group.value === "known"
          ? r.known
          : group.value === "unknown"
            ? !r.known
            : group.value === "ports"
              ? r.ports.length > 0
              : !r.parent)) &&
      [r.name, String(r.pid), ...r.ports.map(String)].some((s) =>
        s.toLowerCase().includes(filter.value.trim().toLowerCase()),
      ),
  ),
);
const current = computed(() =>
  filtered.value.slice(page.value * 40, page.value * 40 + 40),
);
watch([filter, group], () => {
  selected.value = [];
  page.value = 0;
});
watch(page, () => (selected.value = []));
function reset(notify = true) {
  ++turn;
  clearTimeout(timer);
  if (notify && (busy.value || view.value))
    void Promise.resolve(invoke("close_processes")).catch(() => {});
  view.value = undefined;
  selected.value = [];
  results.value = [];
  page.value = 0;
  info.value = "";
}
async function refresh() {
  if (busy.value) return;
  const prior = selected.value;
  reset(false);
  const id = turn;
  busy.value = true;
  try {
    const next = await invoke<View | null>("read_processes");
    if (id !== turn || !next) return;
    view.value = next;
    selected.value = current.value
      .filter((r) => !r.reason && prior.includes(key(r)))
      .map(key);
    timer = window.setTimeout(() => {
      if (turn === id) {
        reset();
        info.value = "快照已过期，请重新读取。";
      }
    }, 60000);
  } catch {
    if (id === turn) info.value = "无法读取进程，请重新核对本机权限。";
  } finally {
    busy.value = false;
  }
}
async function act(row?: Row) {
  if (busy.value || !view.value) return;
  const targets = current.value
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
  try {
    const response = await invoke<{ changed: boolean; results: Result[] }>(
      "process_action",
      { generation: view.value.generation, action },
    );
    if (id !== turn || !response.changed) return;
    if (row) {
      reset();
      info.value = "分组已保存，请重新读取。";
      return;
    }
    reset(false);
    results.value = response.results;
  } catch {
    if (id === turn) {
      reset();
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
        <h1>本机进程</h1>
        <span>仅本次读取 · 60 秒后清空 · 不读取命令行或会话</span>
      </div>
      <button
        class="outline"
        data-read-processes
        :disabled="busy"
        @click="refresh"
      >
        <RefreshCw />{{ view ? "刷新" : "读取进程" }}
      </button>
    </header>
    <p>
      监听端口只表示端口被占用。父进程未知可能是因为已退出或无法读取。分组标记不会授予停止权限。
    </p>
    <p role="status" v-if="busy || info">
      {{ busy ? "等待本机确认或核对…" : info }}
    </p>
    <button v-if="view || busy" class="outline" @click="reset()">
      清空并停止读取
    </button>
    <section v-if="results.length">
      <p v-for="r in results" :key="r.pid">
        PID {{ r.pid }} · {{ outcomes[r.status] }}
      </p>
    </section>
    <section v-if="view">
      <div class="tools">
        <div class="search">
          <Search /><input
            data-filter
            type="search"
            v-model="filter"
            placeholder="名称、PID 或监听端口"
            aria-label="搜索进程"
          />
        </div>
        <select v-model="group" aria-label="进程分组">
          <option value="all">全部</option>
          <option value="ports">有监听端口</option>
          <option value="orphan">父进程未知</option>
          <option value="known">已知程序</option>
          <option value="unknown">未标记</option>
        </select>
        <button
          data-stop-selected
          class="outline"
          :disabled="busy || !selected.length || selected.length > 10"
          @click="act()"
        >
          停止选中项（{{ selected.length }}）
        </button>
      </div>
      <p class="meta">
        {{ filtered.length }} 个进程 · 最多选择 10
        项，切换页或筛选会清空选择。停止前需再次确认。
      </p>
      <p v-if="!view.report.ports_complete" role="status">
        部分 TCP 监听信息无法读取，未列出的端口状态未知。
      </p>
      <table>
        <thead>
          <tr>
            <th>程序与进程号</th>
            <th>父进程</th>
            <th>内存</th>
            <th>TCP 监听</th>
            <th>分组</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in current" :key="key(r)">
            <td>
              <label
                ><input
                  type="checkbox"
                  v-model="selected"
                  :value="key(r)"
                  :disabled="
                    busy ||
                    !!r.reason ||
                    !r.birth ||
                    (selected.length >= 10 && !selected.includes(key(r)))
                  "
                />{{ r.name }} · {{ r.pid }}</label
              >
              <div v-if="r.reason">{{ reasons[r.reason] }}</div>
            </td>
            <td>{{ r.parent ?? "未知" }}</td>
            <td>{{ size(r.memory) }}</td>
            <td>
              {{
                r.ports.join(", ") ||
                (view.report.ports_complete ? "—" : "未知")
              }}
            </td>
            <td>
              <button
                :disabled="busy || !r.birth || r.reason === 'unknown'"
                @click="act(r)"
              >
                {{ r.known ? "取消已知" : "标为已知" }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <footer v-if="filtered.length > 40">
        <button :disabled="!page" @click="page--">上一页</button>第
        {{ page + 1 }} 页<button
          :disabled="(page + 1) * 40 >= filtered.length"
          @click="page++"
        >
          下一页
        </button>
      </footer>
    </section>
    <Resident :size="size" />
    <Docker />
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
</style>
