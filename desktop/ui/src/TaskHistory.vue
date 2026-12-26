<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from "vue";
import Feedback from "./Feedback.vue";
import DevelopmentRun from "./DevelopmentRun.vue";
import { useDevelopment } from "./development";
const dev = useDevelopment();
import AutoFinish, { type Choice } from "./AutoFinish.vue";
import CheckoutRemoval from "./CheckoutRemoval.vue";
import { taskSnapshot } from "./taskSnapshot";
import InstallCheck from "./InstallCheck.vue";
import Batch from "./Batch.vue";
import ExternalIndex from "./ExternalIndex.vue";
import ExplainScan from "./ExplainScan.vue";
import TicketReview from "./TicketReview.vue";
import LocalTask from "./LocalTask.vue";
import Schedule from "./Schedule.vue";
import { useInventory } from "./inventory";
const inventory = useInventory();
import { invoke } from "@tauri-apps/api/core";
import { RefreshCw, Search } from "@lucide/vue";
defineProps<{ connected?: boolean }>();
const emit = defineEmits<{ settings: []; open: [cursor: number[]] }>();
const checkNames = {
  diff: "差异检查",
  build: "编译",
  unit: "单元测试",
  integration: "集成测试",
};
type Task = {
  completion?: Choice;
  change?: boolean;
  checks?: Record<keyof typeof checkNames, "NotRun" | "Passed"> | null;
  cursor: number[];
  project: string;
  ticket: string;
  request: string;
  tool: string;
  phase: string;
  checkout?: "reserved" | "released" | null;
  started: number;
  pending: number;
  events: [string, number, boolean][];
  text: boolean;
};
function uncertain(t: Task) {
  return t.change && !t.checks && !["unknown", "cancelled"].includes(t.phase);
}
const checks = {
  diff: "已核对差异",
  build: "构建通过",
  unit: "单测通过",
  merged: "已合并",
};
const events: Record<string, string> = {
  ...checks,
  intent: "登记请求",
  approved: "批准执行",
  launch: "启动工具",
  result: "接收结果",
  exit_ok: "正常退出",
  apply_intent: "批准变更",
  verified_change: "验证变更",
  integration: "集成测试通过",
  acceptance: "本机验收",
  commit: "提交",
  pr: "已登记 PR",
  hub_confirmed: "Hub 已确认交付",
  stopped: "停止执行",
  uncertain: "状态待核实",
};
const phases: Record<string, string> = {
  ...checks,
  tested: "集成通过",
  accepted: "本机验收已记录",
  committed: "已提交",
  review: "待评审",
  intent: "已登记",
  approved: "已批准",
  started: "已启动",
  result: "已收到输出",
  proposed: "已生成结果",
  applying: "已登记变更",
  applied: "已应用",
  cancelled: "已取消",
  complete: "本机完成",
  unknown: "状态待核实",
};
const tasks = ref<Task[]>([]),
  query = ref(""),
  tool = ref(""),
  filter = ref(""),
  page = ref(0);
const loading = ref(false),
  failed = ref(false);
const mobile = computed(() => (view.value === 0 ? dev.pending : dev.active));
const matches = computed(() =>
  dev.rows.filter(
    (r) =>
      (!tool.value || tool.value === "codex") &&
      (!filter.value ||
        (filter.value === "changes" && !!r.changes) ||
        (filter.value === "pending" && r.phase === "pending") ||
        (filter.value === "unknown" &&
          ["unknown", "failed"].includes(r.phase))) &&
      [
        r.title,
        r.key,
        r.ticket,
        r.branch,
        r.request,
        r.project,
        r.execution,
      ].some((s) =>
        s?.toLowerCase().includes(query.value.trim().toLowerCase()),
      ),
  ),
);
const filtered = computed(() =>
  tasks.value.filter(
    (t) =>
      (!tool.value || tool.value === t.tool) &&
      (!filter.value ||
        (filter.value === "changes"
          ? t.change
          : filter.value === "unknown"
            ? t.phase === "unknown" || uncertain(t)
            : filter.value === "pending"
              ? t.pending > 0
              : filter.value === "text"
                ? t.text
                : t.phase === filter.value)) &&
      [t.ticket, t.project, t.request].some((id) =>
        id.includes(query.value.trim().toLowerCase()),
      ),
  ),
);
watch([query, tool, filter], () => (page.value = 0));
let generation = 0;
async function refresh() {
  const turn = ++generation;
  loading.value = true;
  tasks.value = [];
  failed.value = false;
  page.value = 0;
  try {
    const rows = await invoke<Task[]>("recent_tasks");
    if (generation === turn) tasks.value = rows;
  } catch {
    if (generation === turn) failed.value = true;
  } finally {
    if (generation === turn) loading.value = false;
  }
}
watch(
  () =>
    [
      inventory.state.proposal?.phase,
      ...(inventory.state.batch ?? []).map((t) => t.card?.phase),
    ].join(","),
  () => void refresh(),
);
onMounted(refresh);
onMounted(() => void dev.refresh());
const view = ref(0);
defineExpose({
  locate(request: string) {
    view.value = 2;
    tool.value = filter.value = "";
    query.value = request;
  },
});
watch(
  () => dev.active.length,
  (count, old) => {
    if (
      view.value === 1 &&
      old > 0 &&
      !count &&
      dev.pending.length &&
      !visible.value?.length
    )
      view.value = 0;
  },
);
const clock = ref(Date.now());
let timer = 0;
onMounted(() => {
  let ticks = 0;
  timer = window.setInterval(() => {
    clock.value = Date.now();
    if (++ticks % 3 === 0) void dev.refresh();
  }, 1000);
});
onUnmounted(() => clearInterval(timer));
const current = computed(() => {
  const cards = taskSnapshot(inventory, Math.max(Date.now(), clock.value));
  if (!cards) return null;
  return [...cards].filter(
    ([, p]) =>
      !["declined", "withdrawn", "stopped", "proposed", "applied"].includes(p),
  );
});
const needs = (phase: string) =>
  ["review", "change_review", "unknown", "stopped_pending"].includes(phase);
const visible = computed(() =>
  current.value?.filter(([, p]) => needs(p) === (view.value === 0)),
);
function locate(id: string) {
  const target = Array.from(
    document.querySelectorAll<HTMLElement>("[data-proposal-request]"),
  ).find((el) => el.dataset.proposalRequest === id);
  target?.scrollIntoView?.({ block: "center" });
  target?.focus();
}
</script>
<template>
  <main class="wu-page">
    <div class="wu-wrap">
      <header>
        <div>
          <h1>任务中心</h1>
          <span v-if="view === 2"
            >本机开发和受托任务各最近 100 条 · 回执送达不代表工单验收通过</span
          >
        </div>
        <button
          class="outline"
          :disabled="loading || dev.busy"
          @click="
            inventory.refresh(true);
            dev.refresh(true);
            refresh();
          "
        >
          <RefreshCw />{{ loading || dev.busy ? "核对中…" : "刷新" }}
        </button>
      </header>
      <div class="wu-tabs" role="group" aria-label="任务状态">
        <button
          v-for="(label, i) in ['需处理', '进行中', '历史记录']"
          :key="i"
          :aria-pressed="view === i"
          @click="view = i"
        >
          {{ label }}
          {{
            i === 2
              ? ""
              : (current?.filter(([, p]) => needs(p) === (i === 0)).length ??
                  0) + (i === 0 ? dev.pending.length : dev.active.length)
          }}
        </button>
      </div>
      <Feedback v-if="view !== 2 && (!connected || inventory.state.paused)"
        class="task-feedback" tone="warning"
        :title="inventory.state.paused ? '已暂停接收新任务' : '尚未确认 Hub 连接'"
        :detail="dev.error
          ? '这里只显示本机任务。开发任务暂时无法核对，显示上次记录。请检查设备连接后刷新。'
          : '这里只显示本机任务。请在设备连接页核对接收状态。'">
        <button @click="emit('settings')">检查设备连接</button>
      </Feedback>
      <Feedback v-else-if="dev.error" class="task-feedback" tone="info"
        title="开发任务暂时无法核对，显示上次记录。请检查设备连接后刷新。" />
      <div v-if="view !== 2" class="wu-panel task-list">
        <DevelopmentRun v-for="r in mobile" :key="r.request" :run="r" />
        <div v-if="view === 0 && dev.active.length" class="wu-row">
          <button class="wu-link" @click="view = 1">
            查看正在执行的 {{ dev.active.length }} 项开发任务 →
          </button>
        </div>
        <div
          v-if="
            view === 0 &&
            !mobile.length &&
            !dev.active.length &&
            dev.rows.some((r) => r.phase === 'done')
          "
          class="wu-row"
        >
          <button class="wu-link" @click="view = 2">
            已关票的开发任务在「历史记录」中查看 →
          </button>
        </div>
        <div v-if="!current && !mobile.length" class="wu-row">
          本机任务记录暂时无法核对，请点击「刷新」。
        </div>
        <div
          v-else-if="
            !visible?.length &&
            !mobile.length &&
            !dev.active.length &&
            !(view === 0 && dev.rows.some((r) => r.phase === 'done')) &&
            !dev.error
          "
          class="wu-row"
        >
          {{ view ? "当前没有正在进行的本机任务" : "暂无需要处理的本机任务" }}
        </div>
        <div v-for="[id, phase] in visible" :key="id" class="wu-row">
          <div class="wu-grow">
            <b>{{
              phase === "change_review"
                ? "检查文件变更"
                : phase === "review"
                  ? "核对本机请求"
                  : needs(phase)
                    ? "核对执行状态"
                    : "正在处理"
            }}</b>
            <p>{{ id }}</p>
          </div>
          <button class="wu-link" @click="locate(id)">查看任务</button>
        </div>
      </div>
      <Batch v-if="inventory.state.batch?.length" />
      <details class="wu-sheet">
        <summary>更多任务工具</summary>
        <InstallCheck />
        <LocalTask :answers="tasks.filter((t) => t.text && !t.pending)" />
        <Schedule v-if="!inventory.state.batch?.length" />
        <ExplainScan review />
        <TicketReview />
        <ExternalIndex />
      </details>
      <section v-show="view === 2">
        <div class="tools">
          <div class="search">
            <Search /><input
              data-filter
              type="search"
              aria-label="搜索受托任务"
              v-model="query"
              placeholder="标题、工单号或请求 ID"
            />
          </div>
          <select aria-label="工具" v-model="tool">
            <option value="">全部工具</option>
            <option v-for="v in ['codex', 'dsh', 'agy', 'grok', 'codebuddy']" :key="v" :value="v">
              {{ v.toUpperCase() }}
            </option>
          </select>
          <select aria-label="记录筛选" v-model="filter">
            <option value="">全部记录</option>
            <option value="changes">受托变更</option>
            <option value="pending">回执待同步</option>
            <option value="text">有文本结果</option>
            <option value="cancelled">已取消</option>
            <option value="unknown">状态待核实</option>
          </select>
          <span>{{ filtered.length + matches.length }} 条</span>
        </div>
        <p
          class="meta"
          role="status"
          v-if="loading || failed || (!filtered.length && !matches.length)"
        >
          {{
            loading
              ? "正在读取本机记录…"
              : failed
                ? "无法核对本机记录，请刷新重试。"
                : tasks.length
                  ? "没有匹配的记录"
                  : "暂无本机受托任务"
          }}
        </p>
        <DevelopmentRun v-for="r in matches" :key="r.request" :run="r" />
        <article
          v-for="t in filtered.slice(page * 10, page * 10 + 10)"
          :key="t.cursor.join('-')"
        >
          <div>
            <b
              >{{ t.tool.toUpperCase() }} ·
              {{
                uncertain(t)
                  ? "回执不一致，待核实"
                  : phases[t.phase] || "状态待核实"
              }}</b
            >
            <span
              >{{ new Date(t.started * 1000).toLocaleString("zh-CN") }} ·
              {{
                uncertain(t)
                  ? "送达状态待核实"
                  : t.pending
                    ? t.pending + " 条回执待同步"
                    : "回执已送达"
              }}</span
            >
            <AutoFinish
              v-if="t.completion"
              :cursor="t.cursor"
              :initial="t.completion"
              :phase="t.phase"
            />
            <div
              class="checks"
              v-if="t.change && t.checks"
              aria-label="本机验证"
            >
              <span
                v-for="(label, id) in checkNames"
                :key="id"
                :class="{ passed: t.checks[id] === 'Passed' }"
                >{{ label }} ·
                {{
                  t.checks[id] === "Passed"
                    ? "通过"
                    : t.checks[id] === "NotRun"
                      ? "未运行"
                      : "待核实"
                }}</span
              >
            </div>
            <details>
              <summary>工单 {{ t.ticket }}</summary>
              <p v-if="t.checkout">
                {{
                  t.checkout === "released"
                    ? "已释放受托占用。没有可核验的清理登记时保留工作树"
                    : "工作树已登记，待核对回执与租约，禁止回收"
                }}
              </p>
              项目 {{ t.project }}<br />请求 {{ t.request }}
              <p v-if="t.change">
                验证状态仅依据本机执行回执，送达状态单独记录。
              </p>
              <ol v-if="!uncertain(t)">
                <li v-for="[kind, at, ack] in t.events" :key="kind">
                  {{ new Date(at * 1000).toLocaleString("zh-CN") }} ·
                  {{ events[kind] }} · {{ ack ? "已送达" : "待同步" }}
                </li>
              </ol>
            </details>
            <CheckoutRemoval
              v-if="t.checkout === 'released'"
              :cursor="t.cursor"
            />
          </div>
          <button
            v-if="t.text"
            class="outline"
            data-open-answer
            @click="emit('open', t.cursor)"
          >
            查看结果
          </button>
        </article>
        <footer v-if="filtered.length > 10">
          <button :disabled="!page" @click="page--">上一页</button>第
          {{ page + 1 }} 页<button
            :disabled="(page + 1) * 10 >= filtered.length"
            @click="page++"
          >
            下一页
          </button>
        </footer>
      </section>
    </div>
  </main>
</template>
<style scoped>
.task-feedback { margin-bottom: 12px; }
.task-list:not(:has(> *)) { display: none; }
.checks {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  color: #625a73;
  font-size: 13px;
}
.checks .passed {
  color: #216442;
  font-weight: 600;
}
article {
  border-top: 1px solid #eeeaf5;
  padding: 18px 22px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
article button {
  flex-shrink: 0;
}
article span {
  display: block;
  margin: 4px 0;
}
details {
  font-size: 13px;
  color: #625a73;
  overflow-wrap: anywhere;
}
summary {
  cursor: pointer;
}
select {
  font: inherit;
  border: 1px solid #ded9e9;
  padding: 7px;
  border-radius: 8px;
  color: inherit;
  background: white;
}
</style>
