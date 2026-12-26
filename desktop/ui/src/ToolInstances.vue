<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed, onBeforeUnmount, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { stage } from "./development";

const hookLabels = {
  confirmed: "正常上报",
  pending: "等待上报确认",
  idle: "暂未收到活动",
  disabled: "已明确禁用",
};

type QuotaWindow = {
  limitId: string;
  name: "primary" | "secondary";
  durationMins: number | null;
  remainingPercent: number | null;
  recordedAt: number;
  expiresAt: number;
  resetsAt: number | null;
  limitedAt: number | null;
  refreshFailed: boolean;
};
type Instance = {
  project: string;
  request: string;
  execution: string;
  ticket: string | null;
  key: string | null;
  phase: string;
  turn: number;
  agent: string;
  session: string | null;
  worktree: string | null;
  started: number | null;
  lastAnswer: number | null;
  version: string | null;
  profileChanged: boolean;
  pendingReceipt: boolean;
  quota?: {
    status: "limited" | "later_success" | "unknown" | "unsupported";
    source: "codex_turn" | null;
    limitedAt: number | null;
    successAt: number | null;
    windows: QuotaWindow[];
  };
  hookStatus: keyof typeof hookLabels;
  activity: { observed: number; receipt: number; pending: number } | null;
  hub: {
    received: string;
    expired: boolean;
    connection: "connected" | "disconnected" | "unknown";
  } | null;
};
type Snapshot = { project: string; items: Instance[]; refreshed: boolean };
const props = defineProps<{
  tools: Record<string, string>;
  finding?: { tool: string; status: string; version: string | null };
}>();
type AccountUsage = {
  recordedAt: number;
  version: string;
  windows: { id: string; remainingPercent: number | null; resetsAt: number | null }[];
};
const usage = ref<AccountUsage>();
const reading = ref(false);
const view = ref<Snapshot>();
const message = ref("");
const busy = ref(false);
const filter = ref("");
const project = ref("");
const projects = computed(() => [
  ...new Set(view.value?.items.map((r) => r.project)),
]);
let revision = 0;
let expiry: ReturnType<typeof setTimeout>;
const rows = computed(
  () =>
    view.value?.items.filter(
      (r) =>
        (!filter.value || r.agent === filter.value) &&
        (!project.value || r.project === project.value),
    ) ?? [],
);
function clear() {
  revision++;
  clearTimeout(expiry);
  usage.value = undefined;
  reading.value = false;
  busy.value = false;
  message.value = "";
  project.value = "";
  view.value = undefined;
}
function visibility() {
  if (document.hidden) clear();
}
document.addEventListener("visibilitychange", visibility);
onBeforeUnmount(() => {
  clear();
  document.removeEventListener("visibilitychange", visibility);
});
async function load(refresh: boolean) {
  if (busy.value) return;
  clear();
  const id = revision;
  busy.value = true;
  try {
    const result = await invoke<Snapshot | null>("tool_instances", { refresh });
    if (id !== revision) return;
    if (!result) {
      message.value = "没有有效的开发授权。请到设备连接核对当前绑定。";
      return;
    }
    if (!Array.isArray(result.items)) throw Error();
    view.value = result;
    expiry = setTimeout(() => {
      clear();
      message.value = "快照已隐藏，请重新读取。";
    }, 15000);
  } catch {
    if (id === revision)
      message.value = refresh
        ? "未能核对 Hub，请检查连接和授权，或只读本机。"
        : "读取失败，请核对本机授权和任务记录。";
  } finally {
    if (id === revision) busy.value = false;
  }
}
async function readUsage() {
  if (busy.value || filter.value !== "agy") return;
  clear();
  const id = revision;
  busy.value = reading.value = true;
  try {
    const snapshot = await invoke<AccountUsage>("agy_usage");
    if (revision !== id || filter.value !== "agy") return;
    usage.value = snapshot;
    expiry = setTimeout(clear, 15000);
  } catch {
    if (revision === id) message.value = "无法读取额度，请核对 AGY 版本、登录和网络。";
  } finally {
    if (revision === id) busy.value = reading.value = false;
  }
}
function remaining(percent: number) {
  const value = percent > 0 && percent < 0.01 ? "<0.01" : Number(percent.toFixed(2));
  return `剩余 ${value}%`;
}
function when(s: number | null) {
  return s ? new Date(s * 1000).toLocaleString(language()) : "未知";
}
function windowStatus(w: QuotaWindow) {
  const now = Date.now() / 1000;
  if (w.refreshFailed) return "刷新失败，保留上次记录";
  if (w.resetsAt != null && now >= w.resetsAt)
    return "已到预计重置时间，恢复待确认";
  if (now >= w.expiresAt) return "缓存已过期";
  if (w.remainingPercent === 0) return "该窗口已用尽";
  if (
    w.remainingPercent != null &&
    w.remainingPercent > 0 &&
    w.limitedAt != null &&
    w.recordedAt > w.limitedAt
  )
    return "新记录已确认该窗口恢复";
  return "本机缓存";
}
function install(r: Instance) {
  const f = props.finding;
  if (
    r.profileChanged ||
    (f?.tool === r.agent && f.version && r.version && f.version !== r.version)
  )
    return "版本已变，需重新核验";
  if (f?.tool === r.agent && f.status === "verified" && f.version)
    return "默认安装已核验 " + f.version;
  if (f?.tool === r.agent && f.status === "path_verified")
    return "已核验 PATH 命令与无头开关";
  return "未知，可在上方检查默认安装";
}
</script>
<template>
  <details
    class="instances"
    @toggle="($event.target as HTMLDetailsElement).open || clear()"
  >
    <summary>{{ tr('受托工具实例、额度与接入诊断') }}</summary>
    <p>{{ tr(' 只读本机显示当前开发项目的委托。核对 Hub 后，还可查看同一配对下其他已授权项目中能确认归属的当前委托。不会查找其他聊天或调用模型。 ') }}</p>
    <div class="actions">
      <select
        :aria-label="tr('按工具筛选实例')"
        v-model="filter"
        @change="(busy || usage || message) && clear()"
      >
        <option value="">{{ tr('全部工具') }}</option>
        <option v-for="(label, id) in tools" :key="id" :value="id">
          {{ displayMessage(label) }}
        </option>
      </select>
      <select
        v-if="projects.length > 1"
        v-model="project"
        :aria-label="tr('按项目筛选实例')"
      >
        <option value="">{{ tr('全部已核对项目') }}</option>
        <option v-for="p in projects" :key="p" :value="p">{{ p }}</option>
      </select>
      <button
        class="outline"
        type="button"
        :disabled="busy"
        @click="load(false)"
      >{{ tr(' 只读本机 ') }}</button>
      <button
        class="outline"
        type="button"
        :disabled="busy"
        @click="load(true)"
      >{{ tr(' 核对 Hub ') }}</button>
    </div>
    <p>{{ tr(' 委托额度按实例单独显示。「只读本机」仅重读本机证据，不查询账号。核对 Hub 仅用于确认授权和委托活动。 ') }}</p>
    <section v-if="filter === 'agy'" :aria-label="tr('Antigravity 账号额度')">
      <button type="button" class="outline" :disabled="busy" @click="readUsage">{{ tr(' 查询 AGY 账号额度 ') }}</button>
      <p>{{ tr('仅查询本机当前登录账号，不调用模型，不归入项目委托。结果显示 15 秒。') }}</p>
      <template v-if="usage">
        <p>{{ tr('来源 AGY {0} · 查询于 {1}', usage.version, displayMessage(when(usage.recordedAt))) }}</p>
        <p v-for="w in usage.windows" :key="w.id">{{ tr(' Gemini 周额度 · ') }}{{ w.remainingPercent == null ? tr('剩余未知') : remaining(w.remainingPercent) }}
          <span v-if="w.resetsAt != null">{{ tr(' · 预计重置 {0} {1}', displayMessage(when(w.resetsAt)), w.resetsAt <= Date.now() / 1000 ? tr(' · 已到预计时间，恢复待确认') : "") }}
          </span>
        </p>
      </template>
    </section>
    <p role="status" v-if="busy || message">
      {{ reading ? tr('正在核对账号额度…') : busy ? tr('正在核对…') : displayMessage(message) }}
    </p>
    <template v-if="view">
      <p>{{ tr(' 开发项目 {0} · 共显示 {1} 条 · 快照在 15 秒后隐藏 ', view.project, rows.length) }}</p>
      <p v-if="!rows.length">{{ tr('没有匹配的已绑定委托。未登记不代表工具未运行。') }}</p>
      <article v-for="r of rows" :key="r.request">
        <b
          >{{ tools[r.agent] || r.agent }} ·
          {{ r.key || r.ticket || tr('未知工单') }}</b
        >
        <p>
          {{ tr('{0} · {1} 开始 ', displayMessage(stage({
              request: r.request,
              ticket: r.ticket ?? "",
              phase: r.phase,
              turn: r.turn,
            })), displayMessage(when(r.started))) }}</p>
        <dl>
          <dt>{{ tr('所属项目') }}</dt>
          <dd>
            {{ r.project }}{{ r.project !== view.project ? tr(' · 仅查看') : "" }}
          </dd>
          <dt>{{ tr('用途') }}</dt>
          <dd>{{ tr('受托开发') }}</dd>
          <dt>{{ tr('初次预检版本') }}</dt>
          <dd>{{ r.version || tr('未知') }}</dd>
          <dt>{{ tr('当前安装') }}</dt>
          <dd>{{ displayMessage(install(r)) }}</dd>
          <dt>{{ tr('登录') }}</dt>
          <dd>{{ tr('未知，未探测账号。请在工具中核对登录。') }}</dd>
          <dt>{{ tr('剩余额度') }}</dt>
          <dd>
            <template v-if="r.quota?.windows.length">
              <div v-for="w in r.quota.windows" :key="w.limitId + '/' + w.name">
                {{ w.limitId }} ·
                {{ w.name === "primary" ? tr('主窗口') : tr('次窗口') }}
                {{ w.durationMins == null ? "" : tr('{0} 分钟', w.durationMins) }} ·
                {{ w.remainingPercent == null ? tr('剩余未知') : tr('剩余 {0}%', w.remainingPercent) }}
                · {{ displayMessage(windowStatus(w)) }} · {{ displayMessage(when(w.recordedAt)) }}
                <span v-if="w.resetsAt">{{ tr(' · 预计重置 {0}', displayMessage(when(w.resetsAt))) }}</span
                >
              </div>
            </template>
            <template v-else-if="r.quota?.source === 'codex_turn'">{{ tr(' 剩余未知。Codex 本次委托曾受限 · 本机记录时间 ') }}{{ displayMessage(when(r.quota.limitedAt)) }}。
              <span v-if="r.quota.status === 'later_success'"
                >{{ tr('后续调用成功 · {0}。', displayMessage(when(r.quota.successAt))) }}</span
              >{{ tr(' 额度恢复待确认，请在 Codex 中核对。 ') }}</template>
            <template v-else>{{ tr(' 剩余未知。{0}', r.quota?.status === "unsupported" ? tr('此工具尚未接入额度来源。') : tr('本机委托没有可核实的额度记录。')) }}
            </template>
          </dd>
          <dt>{{ tr('能力实测') }}</dt>
          <dd>
            {{ r.lastAnswer ? tr('已收到有效开发回答 · {0}', displayMessage(when(r.lastAnswer))) : tr('未确认有效回答') }}
          </dd>
          <dt>{{ tr('执行') }}</dt>
          <dd>{{ r.execution }}</dd>
          <dt>{{ tr('工作树引用') }}</dt>
          <dd>{{ r.worktree || tr('未知') }}</dd>
          <dt>{{ tr('会话引用') }}</dt>
          <dd>{{ r.session || tr('未知') }}</dd>
          <dt>{{ tr('Hook 上报') }}</dt>
          <dd>
            <strong class="hook-status" :data-state="r.hookStatus">{{ displayMessage(hookLabels[r.hookStatus] ?? hookLabels.idle) }}</strong>
            <span v-if="r.hookStatus === 'disabled'">{{ tr(' · 仅指本次启动') }}</span>
            <div v-if="r.activity?.observed">{{ tr(' 最近收到事件 · {0}', displayMessage(when(r.activity.observed))) }}
            </div>
            <div v-else-if="r.hookStatus !== 'disabled'">
              {{ r.activity ? tr('本机未收到事件') : tr('未取得活动记录') }}
            </div>
            <div v-if="r.activity?.pending">
              {{ tr('{0} 条待确认，请核对网络与授权。 ', displayMessage(r.activity.pending)) }}</div>
            <div v-if="r.activity?.receipt">{{ tr(' Hub 最近确认 · {0}', displayMessage(when(r.activity.receipt))) }}
            </div>
          </dd>
          <dt>{{ tr('委托回执') }}</dt>
          <dd>
            {{ r.pendingReceipt ? tr('待上报，请核对原委托') : tr('未见待补回执') }}
          </dd>
          <dt>{{ tr('Hub 观察') }}</dt>
          <dd>
            {{ r.hub ? (r.hub.expired ? tr('已过期 · ') : tr('已确认 · ')) + new Date(r.hub.received).toLocaleString(language()) : view.refreshed ? tr('最近记录中无唯一匹配，状态未知') : tr('未查询或缺少原始配对与会话记录') }}
          </dd>
          <dt>{{ tr('当前连接') }}</dt>
          <dd>
            {{ r.hub?.connection === "connected" ? tr('已连接') : r.hub?.connection === "disconnected" ? tr('已断开，请核对网络与工具') : tr('未知') }}
          </dd>
        </dl>
      </article>
      <p>{{ tr(' 核对 Hub 时，仅查询已授权的 Codex 会话。Hook 状态来自本次启动记录和本机活动队列，正常上报表示已有回执，不代表当前在线。 ') }}</p>
    </template>
  </details>
</template>
<style scoped>
.instances {
  margin: 12px 0;
  padding: 12px 16px;
  border: 1px solid #8794ab55;
  border-radius: 10px;
  font-size: 14px;
  overflow-wrap: anywhere;
}
summary {
  cursor: pointer;
  font-weight: 600;
}
.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
select {
  max-width: 100%;
}
.hook-status::before {
  content: "";
  display: inline-block;
  width: 0.62em;
  height: 0.62em;
  border-radius: 50%;
  margin-right: 0.45em;
  vertical-align: 0.06em;
  background: #8992a2;
}
.hook-status[data-state="confirmed"]::before {
  background: #198353;
}
.hook-status[data-state="pending"]::before {
  background: #ca890e;
}
.hook-status[data-state="disabled"]::before {
  background: #c84a49;
}
article {
  border-top: 1px solid #8794ab55;
  padding-top: 12px;
}
dl {
  display: grid;
  grid-template-columns: max-content minmax(0, 1fr);
  gap: 4px 12px;
}
dd {
  margin: 0;
  font-variant-numeric: tabular-nums;
}
dt {
  color: #625e72;
}
p {
  line-height: 1.55;
}
</style>
