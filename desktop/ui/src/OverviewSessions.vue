<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { ChevronRight, Coins, GitBranch, GitPullRequest } from "@lucide/vue";

type Usage = {
  meter?: string;
  start?: number;
  end?: number;
  total: number;
  input: number;
  output: number;
  cached: number | null;
  reasoning: number | null;
  partial: boolean;
  model: string | null;
  groups: { category: string; tokens: number }[];
};
type Row = {
  meterState?: "shared" | "unbound" | "missing" | "unknown";
  ref: string;
  source: string;
  title: string;
  state: string;
  action: string;
  project: string;
  agent: string;
  device: string;
  tickets: string[];
  ticketLabels?: string[];
  board?: boolean;
  contact: number;
  time: number;
  lastTool?: number;
  expiry?: number;
  child?: string;
  session?: string;
  projectId?: string;
  request?: string;
  turn?: number;
  key?: string;
  branch?: string;
  head?: string;
  prUrl?: string;
  localState?: string;
  pendingReceipt?: boolean;
  usage?: Usage;
};
const props = defineProps<{
  data: {
    items: Row[];
    notice?: string;
    sources?: number;
    hub?: boolean;
    scope?: string;
  };
  project: string;
  focusRef: string;
  related: any;
  device?: string;
}>();
const emit = defineEmits<{
  meter: [session: string, ref: string];
  jump: [source: "trees" | "pulls", ref: string];
  task: [request: string];
  board: [project: string, ticket: string];
}>();
const agent = ref(""),
  state = ref(""),
  device = ref(""),
  days = ref(0),
  limit = ref(5),
  page = ref(0),
  selected = ref("");
const now = ref(Date.now() / 1000);
const timer = setInterval(() => (now.value = Date.now() / 1000), 1000);
onBeforeUnmount(() => clearInterval(timer));
const names: Record<string, string> = {
  running: "工作中",
  idle: "本轮停止或暂停",
  waiting: "等待中",
  offline: "离线",
  expired: "已过期",
  ended: "已结束",
  error: "异常",
  unknown: "未知",
};
const code = (r: Row) =>
  r.state !== "ended" && r.expiry && now.value >= r.expiry
    ? "expired"
    : r.state;
const rows = computed(() =>
  (props.data?.items ?? []).filter(
    (r) =>
      (!props.project || r.project === props.project) &&
      (!props.device || r.device === props.device),
  ),
);
const agents = computed(() =>
  [...new Set(rows.value.map((r) => r.agent))].sort(),
);
const devices = computed(() => [...new Set(rows.value.map((r) => r.device))]);
const filtered = computed(() =>
  rows.value.filter(
    (r) =>
      (!agent.value || agent.value === r.agent) &&
      (!device.value || r.device === device.value) &&
      (!state.value || state.value === code(r)) &&
      (!days.value || r.contact >= now.value - 86400 * days.value),
  ),
);
const size = computed(() => limit.value || 20);
const start = computed(() => page.value * size.value);
const visible = computed(() =>
  filtered.value.slice(start.value, start.value + size.value),
);
const measured = computed(() => filtered.value.filter((r) => r.usage != null));
const modelNames = computed(() =>
  [...new Set(measured.value.map((r) => r.usage?.model || "模型未知"))].join("、"),
);
const interval = computed(() => {
  const times = measured.value.flatMap((r) => [r.usage?.start, r.usage?.end])
    .filter((t): t is number => typeof t === "number" && t > 0);
  return times.length ? when(Math.min(...times)) + " 至 " + when(Math.max(...times)) : "计量时间未知";
});
const total = computed(() =>
  measured.value
    .reduce((n, r) => n + BigInt(r.usage!.total), 0n)
    .toLocaleString(language()),
);
function reset() {
  agent.value = device.value = state.value = selected.value = "";
  days.value = page.value = 0;
}
watch(
  [() => props.data?.scope, () => props.project, () => props.device],
  reset,
);
watch(
  [agent, state, device, days, limit],
  () => {
    page.value = 0;
    selected.value = "";
  },
  { flush: "sync" },
);
watch(
  () => filtered.value.length,
  (n) => {
    if (n <= start.value) page.value = 0;
  },
);
watch(
  [() => props.focusRef, rows],
  ([key, list]) => {
    if (!key) return;
    const i = list.findIndex((r) => r.ref === key);
    if (i < 0) return;
    reset();
    if (i >= size.value) limit.value = 0;
    page.value = Math.floor(i / size.value);
    selected.value = key;
  },
  { immediate: true },
);
const when = (t?: number) =>
  t
    ? new Date(t * 1000).toLocaleString(language(), {
        month: "numeric",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      })
    : "未知";
function linked(r: Row, source: "pulls" | "trees") {
  if (!r.head) return;
  const candidates = (props.related?.[source]?.items ?? []).filter(
    (x: any) =>
      x.head === r.head &&
      (source === "pulls"
        ? r.prUrl && x.url === r.prUrl
        : r.branch && x.github === r.project && x.branch === r.branch),
  );
  if (candidates.length === 1) return candidates[0].ref || candidates[0].id;
}
</script>
<template>
  <div class="session-area">
    <p class="origin" v-if="data?.notice">
      {{ displayMessage(data.notice) }}<template v-if="data.sources">{{ tr(' · {0} 个项目', data.sources) }}</template>
    </p>
    <template v-if="rows.length">
      <div class="filters">
        <select v-model="agent" :aria-label="tr('会话 Agent')">
          <option value="">{{ tr('全部 Agent') }}</option>
          <option v-for="a in agents" :key="a">{{ a }}</option>
        </select>
        <select
          v-model="device"
          v-if="!props.device && devices.length > 1"
          :aria-label="tr('会话设备')"
        >
          <option value="">{{ tr('全部设备') }}</option>
          <option v-for="d in devices" :key="d" :value="d">
            {{ d.slice(0, 8) }}
          </option>
        </select>
        <select v-model="state" :aria-label="tr('会话状态')">
          <option value="">{{ tr('全部状态') }}</option>
          <option v-for="(label, id) in names" :key="id" :value="id">
            {{ displayMessage(label) }}
          </option>
        </select>
        <select v-model="days" :aria-label="tr('会话最近联系时间')">
          <option :value="0">{{ tr('不限时间') }}</option>
          <option :value="1">{{ tr('24 小时') }}</option>
          <option :value="7">{{ tr('近 7 天') }}</option>
          <option :value="30">{{ tr('近 30 天') }}</option>
        </select>
        <select v-model="limit" :aria-label="tr('会话条数')">
          <option :value="5">{{ tr('最近 5 条') }}</option>
          <option :value="10">{{ tr('最近 10 条') }}</option>
          <option :value="0">{{ tr('全部 · 分页') }}</option>
        </select>
      </div>
      <div v-if="filtered.length" class="usage">
        <Coins :size="16" aria-hidden="true" />
        <strong>{{ measured.length ? total + " Token" : tr('用量未提供') }}</strong>
        <span>{{ tr('{0} / {1} 条可计量', measured.length, filtered.length) }}</span>
        <span v-if="measured.length">{{ tr('本机已核对部分 · 按会话累计 · {0} · {1}', modelNames, interval) }}</span>
      </div>
      <div
        v-for="r in visible"
        :key="r.ref"
        class="session"
        :class="{ expanded: selected === r.ref }"
      >
        <button
          type="button"
          class="summary"
          :aria-expanded="selected === r.ref"
          @click="selected = selected === r.ref ? '' : r.ref"
        >
          <ChevronRight class="caret" :size="16" />
          <span>
            <b
              >{{ r.agent }}{{ r.child ? tr(' · 子会话') : "" }}
              <template v-if="r.key">· {{ r.key }}</template></b
            >
            <small>{{ r.project }} · {{ displayMessage(when(r.contact)) }}</small>
          </span>
          <span class="right">
            <span class="state" :data-state="code(r)">{{ code(r) === "expired" ? tr('状态过期') : r.title }}</span>
            <small>{{ r.usage ? r.usage.total.toLocaleString(language()) + " Token" : tr('用量未知') }}</small>
          </span>
        </button>
        <div v-if="selected === r.ref" class="detail">
          <p>
            {{ r.source }}{{ tr(' · 设备 ') }}{{ r.device.slice(0, 8)
            }}<template v-if="r.turn">{{ tr(' · 第 {0} 轮', r.turn) }}</template>
          </p>
          <p>
            {{ tr('{0} · 最近活动 {1} · 最后联系 {2}', displayMessage(r.action), displayMessage(when(r.time)), displayMessage(when(r.contact))) }}
          </p>
          <p v-if="r.lastTool">{{ tr('最近工具事件 {0}', displayMessage(when(r.lastTool))) }}</p>
          <p v-if="r.localState && r.source !== '本机'">{{ tr(' 本机委托 · {0}', displayMessage(r.localState)) }}
          </p>
          <p v-if="r.pendingReceipt">{{ tr('有回执待核对，请勿重复执行。') }}</p>
          <p v-if="r.session">{{ tr(' Hub 会话 ') }}{{ r.session
            }}<template v-if="r.child">{{ tr(' · 子会话 {0}', r.child) }}</template>
          </p>
          <div v-if="r.board && r.projectId" class="board-links">
            <button type="button" @click="emit('board', r.projectId, '')">{{ tr(' 项目看板 ') }}</button>
            <button
              v-for="(id, index) in r.tickets"
              :key="id"
              type="button"
              @click="emit('board', r.projectId, id)"
            >
              {{ r.ticketLabels?.[index] || id }}
            </button>
          </div>
          <p v-else>
            {{ r.tickets?.length ? tr('关联工单 {0}', (r.ticketLabels || r.tickets).join("、")) : tr('暂无已核实的工单关联') }}
          </p>
          <p v-if="r.branch">{{ tr('分支 {0}', r.branch) }}</p>
          <div v-if="r.usage" class="measure">
            <b
              >{{ tr('本机用量 · {0}{1}', r.usage.model || tr('模型未知'), r.usage.partial ? tr(' · 部分计量') : "") }}</b
            >
            <p>{{ tr(' 输入 {0}（其中缓存 {1}） · 输出 {2}（其中推理 {3}） ', r.usage.input, r.usage.cached ?? tr('未知'), r.usage.output, r.usage.reasoning ?? tr('未知')) }}</p>
            <span v-for="(g, i) in r.usage.groups" :key="i"
              >{{ displayMessage(g.category) }} {{ g.tokens.toLocaleString(language()) }}</span
            >
            <p v-if="r.usage.meter">{{ tr(' 本机 Codex · ') }}{{ displayMessage(when(r.usage.start)) }}{{ tr(' 至 ') }}{{ displayMessage(when(r.usage.end)) }}
              <button type="button" @click="emit('meter',r.usage.meter,r.ref)">{{ tr('查看问题与轮次') }}</button>
            </p>
          </div>
          <p v-else-if="r.meterState === 'shared'">{{ tr('多个执行共用同一会话，无法拆分用量。请在 Token 用量中查看整份记录。') }}</p>
          <p v-else-if="r.meterState === 'unknown'">{{ tr('已选择记录，但没有可靠用量。') }}</p>
          <p v-else-if="r.meterState === 'missing'">{{ tr('本机尚无这条会话的授权统计。可在 Token 用量中选择记录。') }}</p>
          <p v-else-if="r.meterState === 'unbound'">{{ tr('没有可靠的原生会话绑定。') }}</p>
          <p v-else>
            {{ r.child ? tr('子会话没有独立计量，未重复计入。') : r.request ? tr('没有已授权且能与本次执行核对的用量。') : tr('Hub 活动未关联本机计量，无法确定 Token。') }}
          </p>
          <div class="actions">
            <button
              type="button"
              v-if="r.request"
              @click="emit('task', r.request)"
            >{{ tr(' 查看本机委托 ') }}</button>
            <button
              type="button"
              v-if="linked(r, 'pulls')"
              @click="emit('jump', 'pulls', linked(r, 'pulls'))"
            >
              <GitPullRequest :size="14" />{{ tr('查看 PR ') }}</button>
            <button
              type="button"
              v-if="linked(r, 'trees')"
              @click="emit('jump', 'trees', linked(r, 'trees'))"
            >
              <GitBranch :size="14" />{{ tr('查看工作树 ') }}</button>
          </div>
          <details v-if="r.session && !r.request">
            <summary>{{ tr('手动交接') }}</summary>
            <p>{{ tr(' 请在 Hub 核对原会话，暂不能直接接续。可选择以下引用交给已授权的执行者。 ') }}</p>
            <textarea
              :aria-label="tr('会话交接引用')"
              rows="3"
              readonly
              :value="
                [
                  tr('项目 ') + (r.projectId || r.project),
                  tr('会话 ') + r.session,
                  r.child && tr('子会话 ') + r.child,
                  ...(r.tickets || []).map((t) => '工单 ' + t),
                ]
                  .filter(Boolean)
                  .join('\n')
              "
              @focus="($event.target as HTMLTextAreaElement).select()"
            />
          </details>
        </div>
      </div>
      <div v-if="filtered.length > size" class="pages">
        <button v-if="limit" type="button" @click="limit = 0">{{ tr(' 查看全部 {0} 条 ', filtered.length) }}</button>
        <template v-else>
          <button type="button" :disabled="page === 0" @click="page--">{{ tr(' 上一页 ') }}</button>
          <span
            >{{ start + 1 }}–{{ start + visible.length }} /
            {{ filtered.length }}</span
          >
          <button
            type="button"
            :disabled="start + size >= filtered.length"
            @click="page++"
          >{{ tr(' 下一页 ') }}</button>
        </template>
      </div>
      <p v-if="!filtered.length">{{ tr(' 没有符合筛选的会话。') }}<button type="button" @click="reset">{{ tr(' 清空筛选 ') }}</button>
      </p>
    </template>
    <p v-else>{{ tr('当前范围内暂无可显示的会话。') }}</p>
  </div>
</template>
<style scoped>
.board-links {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin: 6px 0;
}
.board-links button {
  background: #f3f0fa;
  color: var(--wu-accent);
  padding: 4px 8px;
}
.session-area {
  color: #423852;
  line-height: 1.55;
  font-size: 13px;
  overflow-wrap: anywhere;
  min-width: 0;
}
.session-area p {
  margin: 5px 0;
  font-size: 13px;
  color: #625b72;
}
.session-area summary {
  cursor: pointer;
  color: #563580;
}
.session-area textarea {
  width: 100%;
  font-size: 12px;
  box-sizing: border-box;
  resize: vertical;
}
.origin {
  padding-bottom: 6px;
}
.filters,
.usage,
.actions,
.pages {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.filters select {
  min-width: 0;
  max-width: 100%;
  flex: 1 1 auto;
  padding: 5px 6px;
  font-size: 12px;
  border: 1px solid #ded9e9;
  border-radius: 7px;
  background: white;
  color: inherit;
}
.usage {
  margin: 10px 0;
  color: #6d558d;
  background: #f6f3fc;
  border-radius: 8px;
  padding: 8px 10px;
}
.usage span {
  font-size: 12px;
}
.session {
  border-top: 1px solid #efecf4;
}
.session-area button {
  border: 0;
  background: #f5f1fc;
  border-radius: 7px;
  color: #563580;
  font-size: 13px;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 5px 9px;
  cursor: pointer;
}
.session-area button:enabled:hover {
  background: #f5f1fd;
}
.session-area button.summary {
  display: grid;
  grid-template-columns: 16px minmax(0, 1fr) auto;
  gap: 8px;
  text-align: left;
  width: 100%;
  padding: 10px 4px;
  color: #302641;
  background: transparent;
  white-space: normal;
}
.summary small {
  font-weight: 400;
  display: block;
  margin-top: 3px;
  color: #777087;
  font-size: 12px;
}
.right {
  text-align: right;
}
.state {
  font-weight: 500;
  color: #716b7e;
}
.state[data-state="waiting"] {
  color: #965409;
}
.state[data-state="running"] {
  color: #14735d;
}
.state[data-state="error"] {
  color: #b43041;
}
.expanded .caret {
  transform: rotate(90deg);
}
.detail {
  margin: 0 0 10px 24px;
  padding: 0 8px 4px;
  border-left: 2px solid #e1d7f0;
  user-select: text;
}
.measure {
  margin: 8px 0;
}
.measure span {
  display: inline-block;
  margin-right: 12px;
  color: #624483;
}
.pages {
  margin-top: 8px;
  justify-content: center;
}
</style>
