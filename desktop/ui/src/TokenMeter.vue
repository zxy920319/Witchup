<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed, ref, onBeforeUnmount, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, FilePlus2, MonitorCog, ShieldCheck } from "@lucide/vue";
type Metrics = Record<
  "input" | "cached" | "uncached" | "output" | "reasoning" | "total" | "net",
  number | null
>;
type Row = Metrics & {
  id: string;
  turn: number;
  at: string;
  model: string;
  tools: string[];
  failures: number;
  issue: string;
  category: string;
  manual: boolean;
  advice?: string;
  basis?: string;
  confidence?: number;
};
type Tracking = {
  active: boolean;
  disconnected?: boolean;
  session: string;
  version: number;
  grant: number;
  started: number;
  checked: number;
  updated: number;
  event?: string;
  from: number;
  pending: boolean;
  responses: number;
  added: number | null;
  tests: number;
  testTokens: number | null;
  failedTurns: number[];
};
type Report = {
  tracking?: Tracking;
  session: string;
  version: number;
  rows: Row[];
  totals: Metrics;
  warnings: string[];
  complete: boolean;
  preview: string[];
};
type Item = {
  session: string;
  at: string;
  model: string;
  total: number | null;
};
const props = defineProps<{ session?: string }>();
const emit = defineEmits<{ changed: [session: string] }>();
const data = ref<Report | null>(null),
  sessions = ref<Item[]>([]),
  busy = ref(""),
  message = ref(""),
  error = ref("");
const filter = ref<{ kind: "issue" | "category"; name: string }>(),
  expanded = ref(""),
  limit = ref(20),
  turn = ref("");
const issue = ref(""),
  category = ref(""),
  confirmForget = ref(false),
  consent = ref(false),
  previewIndex = ref(0);
const route = ref("ollama:11434"),
  model = ref("");
const categories = ["开发", "修复", "测试", "环境", "协作", "重试", "未归类"];
const metrics: [keyof Metrics, string][] = [
  ["input", "输入"],
  ["cached", "其中缓存"],
  ["uncached", "非缓存输入"],
  ["output", "输出"],
  ["reasoning", "其中推理"],
  ["net", "非缓存输入 + 输出"],
];
const tools: Record<string, string> = {
  shell: "命令",
  edit: "编辑",
  search: "搜索",
  read: "读取",
  agent: "委托",
  mcp: "MCP",
  other: "其他",
};
const fmt = (n: number | bigint | null | undefined) =>
  n == null ? "未知" : n.toLocaleString(language());
const stamp = (time?: string) =>
  !time
    ? "时间未知"
    : Number.isNaN(Date.parse(time))
      ? time
      : new Date(time).toLocaleString(language());
const rows = computed(() => data.value?.rows ?? []);
const tracking = ref<Tracking>();
const live = computed(() =>
  tracking.value?.active && tracking.value.session === data.value?.session
    ? tracking.value
    : undefined,
);
const recent = ref<"new" | "failed" | "">("");
const detail = ref<HTMLElement>();
const clock = (ms: number) => new Date(ms).toLocaleTimeString(language());
function drill(which: "new" | "failed") {
  clear();
  recent.value = which;
  detail.value?.scrollIntoView?.({ block: "start" });
}
function groups(key: "issue" | "category") {
  const map = new Map<
    string,
    { name: string; known: bigint; count: number; missing: number }
  >();
  for (const r of rows.value) {
    const name = r[key] || "未归类";
    const item = map.get(name) ?? { name, known: 0n, count: 0, missing: 0 };
    item.count++;
    if (r.total == null) item.missing++;
    else item.known += BigInt(r.total);
    map.set(name, item);
  }
  return [...map.values()].sort((a, b) => Number(b.known - a.known));
}
const issues = computed(() => groups("issue")),
  activities = computed(() => groups("category"));
const unclassified = computed(() =>
  issues.value.find((i) => i.name === "未归类"),
);
const charts = computed(() => [
  {
    title: "问题 Top 10",
    key: "issue" as const,
    items: issues.value.slice(0, 10),
  },
  { title: "活动分布", key: "category" as const, items: activities.value },
]);
const balanced = computed(
  () =>
    data.value?.totals.total != null &&
    [issues.value, activities.value].every(
      (list) =>
        list.every((g) => !g.missing) &&
        list.reduce((sum, g) => sum + g.known, 0n) ===
          BigInt(data.value!.totals.total!),
    ),
);
const visible = computed(() =>
  rows.value.filter(
    (r, index) =>
      (!recent.value ||
        !live.value ||
        (index >= live.value.from &&
          (recent.value === "new" || r.failures > 0))) &&
      (!filter.value ||
        (r[filter.value.kind] || "未归类") === filter.value.name) &&
      (!turn.value || String(r.turn) === turn.value),
  ),
);
const turns = computed(() => [...new Set(rows.value.map((r) => r.turn))]);
const endpoint = computed(() => {
  const [protocol, port] = route.value.split(":");
  return { protocol, port: Number(port) };
});
watch([route, model], () => (consent.value = false));
function clear() {
  recent.value = "";
  expanded.value = turn.value = "";
  filter.value = undefined;
  limit.value = 20;
  previewIndex.value = 0;
  consent.value = confirmForget.value = false;
}
function pick(kind: "issue" | "category", name: string) {
  clear();
  filter.value = { kind, name };
}
function select(r: Row) {
  expanded.value = expanded.value === r.id ? "" : r.id;
  issue.value = r.issue || "未归类";
  category.value = r.category || "未归类";
}
const validIssue = computed(
  () => issue.value.trim().length > 0 && [...issue.value.trim()].length <= 48,
);
const request = <T,>(action: string, fields: object = {}) =>
  invoke<T>("token_meter", { request: { action, ...fields } });
let generation = 0,
  disposed = false;
let polling = false;
const timer = setInterval(async () => {
  if (
    disposed ||
    polling ||
    busy.value ||
    !tracking.value?.active ||
    document.hidden
  )
    return;
  polling = true;
  const seq = generation;
  try {
    const state = await request<Tracking>("track_status");
    if (disposed || generation !== seq) return;
    if (
      state.active &&
      state.session === data.value?.session &&
      state.version !== data.value.version
    ) {
      const report = await request<Report | null>("read", {
        session: state.session,
      });
      if (disposed || generation !== seq) return;
      data.value = report;
      tracking.value = report?.tracking;
      consent.value = confirmForget.value = false;
      previewIndex.value = 0;
    } else {
      tracking.value = state;
      if (!state.active) recent.value = "";
    }
  } catch {
    if (generation === seq && !disposed)
      error.value = "未能确认跟踪状态，请重读本机统计。";
  } finally {
    polling = false;
  }
}, 2000);
async function stopTracking() {
  if (!tracking.value?.active || busy.value) return;
  const seq = ++generation;
  busy.value = "track_stop";
  try {
    const current = live.value?.session;
    const result = await request<Tracking>("track_stop", {
      grant: tracking.value.grant,
    });
    if (disposed || seq !== generation) return;
    tracking.value = result;
    recent.value = "";
    message.value = "已停止跟踪，已保存的用量仍可查看。";
    error.value = "";
    // The worker may have committed between the last UI poll and stop.
    if (current) {
      try {
        const saved = await request<Report | null>("read", {
          session: current,
        });
        if (!disposed && generation === seq) {
          data.value = saved;
          clear();
        }
      } catch {
        if (!disposed && generation === seq)
          error.value = "已停止跟踪，未能刷新最后一份统计。";
      }
    }
  } catch {
    if (!disposed && seq === generation)
      error.value = "未能确认停止，请重读本机统计。";
  } finally {
    if (seq === generation) busy.value = "";
  }
}
async function cancel() {
  if (busy.value !== "analyze" || !data.value) return;
  const snapshot = data.value.session;
  busy.value = "cancel";
  try {
    await request("cancel", { session: snapshot });
  } catch {
    if (!disposed && snapshot === data.value?.session)
      error.value = "未能确认取消，请重新读取记录核对。";
  }
}
async function load(action: string, params: object = {}) {
  if (busy.value && action !== "read") return;
  const seq = ++generation;
  const previous = data.value;
  const fields =
    previous && ["correct", "forget", "analyze"].includes(action)
      ? { session: previous.session, version: previous.version }
      : {};
  busy.value = action;
  message.value = error.value = "";
  consent.value = false;
  if (action === "read") {
    data.value = null;
    clear();
  }
  try {
    const result = await request<Report | null>(action, {
      ...fields,
      ...params,
    });
    if (disposed || generation !== seq) return;
    if (action === "forget") {
      if (live.value) tracking.value = undefined;
      data.value = null;
      message.value = "已移除这份本机统计。";
      clear();
    } else if (result) {
      data.value = result;
      tracking.value = result.tracking;
      clear();
      if (action === "correct") message.value = "已保存修正。";
      if (action === "analyze")
        message.value = "已更新问题归类，保留所有人工修正。";
    } else if (action !== "read") message.value = "未更改原统计。";
    if (action !== "read" && (result || action === "forget"))
      emit("changed", result?.session ?? previous?.session ?? "");
  } catch (e) {
    if (generation !== seq || disposed) return;
    error.value =
      typeof e === "string" && e.length < 180
        ? e
        : "操作未完成，请核对来源和本机授权。";
  } finally {
    if (generation === seq && !disposed) {
      busy.value = "";
      try {
        const items = await request<Item[]>("list");
        if (generation === seq && !disposed)
          sessions.value = Array.isArray(items) ? items : [];
      } catch {
        if (generation === seq && !disposed) sessions.value = [];
      }
    }
  }
}
watch(
  () => props.session,
  (s) => {
    if (busy.value === "analyze") void cancel();
    void load("read", s ? { session: s } : {});
  },
  { immediate: true },
);
onBeforeUnmount(() => {
  clearInterval(timer);
  disposed = true;
  generation++;
  if (busy.value === "analyze") void cancel();
});
const analyze = () => {
  if (consent.value && model.value.trim() && data.value?.preview.length)
    void load("analyze", {
      previewConfirmed: true,
      endpoint: endpoint.value,
      model: model.value.trim(),
    });
};
</script>
<template>
  <div class="token-meter">
    <div class="tm-line tm-title">
      <div>
        <h2>{{ tr('Token 用量') }}</h2>
        <p>{{ tr('仅统计你主动选择的本机 Codex JSONL。其他工具暂不可计量。') }}</p>
      </div>
      <div class="tm-actions">
        <select
          v-if="sessions.length"
          :aria-label="tr('本机用量记录')"
          :value="data?.session ?? ''"
          :disabled="!!busy"
          @change="
            load('read', {
              session: ($event.target as HTMLSelectElement).value,
            })
          "
        >
          <option value="" disabled>{{ tr('选择已导入记录') }}</option>
          <option v-for="s in sessions" :key="s.session" :value="s.session">
            {{ displayMessage(stamp(s.at)) }} · {{ s.model || tr('模型未知') }} ·
            {{ fmt(s.total) }} · {{ s.session.slice(0, 8) }}
          </option>
        </select>
        <button
          v-if="!tracking?.active"
          :disabled="!!busy"
          @click="load('import')"
        >
          <FilePlus2 />{{ tr('选择或更新文件 ') }}</button>
        <button
          v-if="!tracking?.active"
          class="primary"
          :disabled="!!busy"
          @click="load('track_start')"
        >{{ tr(' 开始跟踪 ') }}</button>
        <button v-else :disabled="!!busy" @click="stopTracking">{{ tr(' 停止跟踪 ') }}</button>
      </div>
    </div>
    <p v-if="error" class="tm-error" role="alert">{{ displayMessage(error) }}</p>
    <p v-if="tracking?.disconnected" class="tm-warning">{{ tr(' 跟踪已中断，仅显示上次保存的记录。请核对来源并重新选择文件。 ') }}</p>
    <div v-if="tracking?.active && !live" class="tm-line tm-warning">{{ tr(' 正在跟踪另一会话 · ') }}{{ tracking.session.slice(0, 8) }}
      <button
        :disabled="!!busy"
        @click="load('read', { session: tracking.session })"
      >{{ tr(' 查看跟踪 ') }}</button>
    </div>
    <p v-if="busy || message" role="status">
      {{ busy === "analyze" ? tr('正在本机分析，统计仍可查看…') : busy === "cancel" ? tr('正在取消分析…') : busy ? tr('正在读取…') : displayMessage(message) }}
    </p>
    <p v-if="!data && !busy" class="tm-empty">{{ tr(' 选择一份会话文件，查看分项统计、问题分布和每轮明细。无需启动模型。 ') }}</p>
    <template v-if="data">
      <section v-if="live" class="tm-live" :aria-label="tr('本次跟踪')">
        <div class="tm-line">
          <strong>{{ tr('跟踪中 · 自 {0} 起', clock(live.started)) }}</strong>
          <small
            >{{ tr('上次检查 {0} · 数据更新 {1}', clock(live.checked), clock(live.updated)) }}</small
          >
        </div>
        <div class="tm-actions">
          <button
            :disabled="!live.responses"
            :aria-pressed="recent === 'new'"
            @click="drill('new')"
          >{{ tr(' 新增 {0} · {1} 个响应 ', live.responses ? fmt(live.added) + " Token" : tr('待计量'), live.responses) }}</button>
          <button
            :disabled="!live.failedTurns.length"
            :aria-pressed="recent === 'failed'"
            @click="drill('failed')"
          >{{ tr(' 明确失败 · {0} 轮 ', live.failedTurns.length) }}</button>
          <span
            >{{ tr('已标测试相关 · {0}', live.tests ? fmt(live.testTokens) + " Token" : tr('尚未识别')) }}</span
          >
        </div>
        <p>{{ tr(' 最后事件 {0} · {1}关窗后继续，退出应用后结束。 ', displayMessage(stamp(live.event)), live.pending ? tr('有新活动或未完整记录，等待计量。') : "") }}</p>
      </section>
      <div class="tm-report">
        <div class="tm-amount">
          <p>{{ tr('总量 · 含缓存') }}</p>
          <strong>{{ fmt(data.totals.total) }}</strong>
          <p>{{ tr('{0} 个响应 · {1} 轮', rows.length, turns.length) }}</p>
        </div>
        <dl>
          <div v-for="[key, name] in metrics" :key="key">
            <dt>{{ name }}</dt>
            <dd>{{ fmt(data.totals[key]) }}</dd>
          </div>
        </dl>
      </div>
      <p class="tm-meta">
        {{ tr('{0} — {1} · 本机记录 {2} · {3} · {4}', displayMessage(stamp(rows[0]?.at)), displayMessage(stamp(rows.at(-1)?.at)), data.session.slice(0, 12), data.complete ? tr('计量完整') : tr('部分计量'), balanced ? tr('两维度与总量一致') : tr('部分数据未知或尚未对账')) }}
      </p>
      <details v-if="data.warnings.length" class="tm-warning" open>
        <summary>{{ tr('{0} 条数据提示', data.warnings.length) }}</summary>
        <p v-for="(w, i) in data.warnings.slice(0, 10)" :key="i">{{ displayMessage(w) }}</p>
        <details v-if="data.warnings.length > 10">
          <summary>{{ tr('其余提示') }}</summary>
          <p v-for="(w, i) in data.warnings.slice(10)" :key="i">{{ displayMessage(w) }}</p>
        </details>
      </details>
      <div class="tm-charts">
        <div v-for="chart in charts" :key="chart.key" class="tm-chart">
          <h3>{{ displayMessage(chart.title) }}</h3>
          <button
            v-for="g in chart.items"
            :key="g.name"
            class="tm-bar"
            :aria-pressed="
              filter?.kind === chart.key && filter?.name === g.name
            "
            @click="pick(chart.key, g.name)"
          >
            <span
              >{{ chart.key === 'category' || g.name === '未归类' ? displayMessage(g.name) : g.name }} <small>{{ tr('{0} 个响应', g.count) }}</small></span
            ><b>{{ g.missing === g.count ? tr('未知') : fmt(g.known) + (g.missing ? tr(' · 部分') : "") }}</b>
            <i
              :style="{
                width:
                  (100 * Number(g.known)) /
                    Math.max(1, Number(chart.items[0].known)) +
                  '%',
              }"
            ></i>
          </button>
          <p v-if="!chart.items.length">{{ tr('暂时没有可归类的响应。') }}</p>
        </div>
      </div>
      <details v-if="!tracking?.active" class="tm-model">
        <summary>
          <MonitorCog />{{ tr('本地模型分析 ') }}<small>{{ tr('可选 · 只发送脱敏摘要') }}</small>
        </summary>
        <p>{{ tr(' 按匿名序号、轮次、工具计数和 Token 分段推断。模型看不到对话或问题名称，跨段归类请人工复核。仅连接下面的本机地址，请确认服务不会转发请求。 ') }}</p>
        <div class="tm-actions">
          <select :aria-label="tr('本机模型服务')" v-model="route" :disabled="!!busy">
            <option value="ollama:11434">Ollama · 127.0.0.1:11434</option>
            <option
              v-for="p in [1234, 8080, 11434]"
              :key="p"
              :value="'compatible:' + p"
            >{{ tr(' 兼容接口 · 127.0.0.1:{0}', p) }}
            </option>
          </select>
          <input
            v-model="model"
            :disabled="!!busy"
            :aria-label="tr('本机模型名称')"
            :placeholder="tr('已安装的本机模型名称')"
            maxlength="200"
            autocomplete="off"
          />
        </div>
        <template v-if="data.preview.length">
          <div class="tm-line">
            <b>{{ tr('发送预览 · {0} / {1}', previewIndex + 1, data.preview.length) }}</b>
            <div class="tm-actions">
              <button :disabled="previewIndex === 0" @click="previewIndex--">{{ tr(' 上一段') }}</button
              ><button
                :disabled="previewIndex + 1 >= data.preview.length"
                @click="previewIndex++"
              >{{ tr(' 下一段 ') }}</button>
            </div>
          </div>
          <pre>{{ data.preview[previewIndex] }}</pre>
          <div class="tm-line">
            <label
              ><input
                type="checkbox"
                v-model="consent"
                :disabled="!!busy"
              />{{ tr('仅本次允许发送以上 ') }}{{ data.preview.length }}{{ tr(' 段摘要给所选本机模型') }}</label
            >
            <button
              v-if="busy === 'analyze' || busy === 'cancel'"
              class="outline"
              :disabled="busy === 'cancel'"
              @click="cancel"
            >{{ tr(' 取消分析 ') }}</button>
            <button
              v-else
              class="primary"
              :disabled="
                !!busy || !!tracking?.active || !consent || !model.trim()
              "
              @click="analyze"
            >
              <ShieldCheck />{{ tr('开始本机分析 ') }}</button>
          </div>
        </template>
        <p v-else>{{ tr('没有可供分析的响应。') }}</p>
      </details>
      <div class="tm-line">
        <h3 ref="detail">{{ tr('响应明细 · {0}', visible.length) }}</h3>
        <div class="tm-actions">
          <button v-if="unclassified" @click="pick('issue', '未归类')">{{ tr(' 未归类 {0}', unclassified.count) }}
          </button>
          <select
            v-model="turn"
            :aria-label="tr('查看轮次')"
            @change="
              limit = 20;
              expanded = '';
            "
          >
            <option value="">{{ tr('全部轮次') }}</option>
            <option v-for="t in turns" :key="t" :value="String(t)">{{ tr(' 第 {0} 轮 ', t) }}</option>
          </select>
          <button v-if="filter || turn || recent" @click="clear">{{ tr(' 清除筛选{0} {1}', filter ? " · " + (filter.kind === "category" || filter.name === "未归类" ? displayMessage(filter.name) : filter.name) : "", recent === "failed" ? tr(' · 新增失败响应') : recent ? tr(' · 本次新增') : "") }}
          </button>
        </div>
      </div>
      <div v-for="r in visible.slice(0, limit)" :key="r.id" class="tm-row">
        <button
          class="tm-toggle"
          :aria-expanded="expanded === r.id"
          @click="select(r)"
        >
          <ChevronRight /><span
            >{{ tr('第 {0} 轮 · {1}', r.turn, r.issue && r.issue !== '未归类' ? r.issue : tr('未归类')) }}<small
              >{{ displayMessage(stamp(r.at)) }} · {{ r.model || tr('模型未知') }} ·
              {{ displayMessage(r.category) || tr('未归类') }}{{ r.manual ? tr(' · 已修正') : "" }}</small
            ><small v-if="r.failures" class="tm-error"
              >{{ tr('失败 {0} 次', fmt(r.failures)) }}</small
            ></span
          ><b>{{ fmt(r.total) }} Token</b>
        </button>
        <div v-if="expanded === r.id" class="tm-detail">
          <p>{{ tr(' 响应 {0} · 失败 {1} 次 · {2}', r.id, fmt(r.failures), r.tools.map((t) => displayMessage(tools[t] ?? "其他")).join("、") || tr('无工具记录')) }}
          </p>
          <p>
            {{
              metrics.map(([k, label]) => displayMessage(label) + " " + fmt(r[k])).join(" · ")
            }}
          </p>
          <p v-if="r.basis">
            {{ displayMessage(r.basis) }}<template v-if="r.confidence != null">{{ tr(' · 置信度 {0}%', Math.round(r.confidence * 100)) }}</template
            >
          </p>
          <p v-if="r.advice">{{ displayMessage(r.advice) }}</p>
          <div class="tm-actions">
            <input
              v-model="issue"
              maxlength="48"
              :aria-label="tr('修正问题')"
              :placeholder="tr('输入问题名称')"
              :disabled="!!busy"
            />
            <select :aria-label="tr('修正活动')" v-model="category" :disabled="!!busy">
              <option :value="c" v-for="c in categories" :key="c">{{ displayMessage(c) }}</option>
            </select>
            <button
              class="outline"
              :disabled="!!busy || !validIssue"
              @click="
                load('correct', { id: r.id, issue: issue.trim(), category })
              "
            >{{ tr(' 保存修正 ') }}</button>
          </div>
          <details v-if="r.advice" class="tm-handoff">
            <summary>{{ tr('预览复盘建议') }}</summary>
            <p>{{ tr('核对后可手动带到 Idea 或 Memory。不会自动发送或保存。') }}</p>
            <textarea
              :aria-label="tr('脱敏复盘建议')"
              readonly
              rows="3"
              :value="[r.basis, r.advice].filter(Boolean).join('\n')"
              @focus="($event.target as HTMLTextAreaElement).select()"
            />
          </details>
        </div>
      </div>
      <button v-if="limit < visible.length" @click="limit += 20">{{ tr(' 再显示 20 个响应 ') }}</button>
      <p v-if="!visible.length">{{ tr('当前筛选没有响应。') }}</p>
      <div class="tm-actions tm-footer">
        <button
          :disabled="!!busy"
          @click="load('read', { session: data.session })"
        >{{ tr(' 重读本机统计 ') }}</button>
        <button
          :disabled="!!busy || !!tracking?.active"
          @click="load('rebuild')"
        >{{ tr(' 重新选文件并重建 ') }}</button>
        <button
          v-if="!confirmForget"
          :disabled="!!busy"
          @click="confirmForget = true"
        >{{ tr(' 移除本机记录 ') }}</button>
        <template v-else>
          <p>{{ tr('将移除本机统计和修正，源文件保留。') }}</p>
          <button class="tm-error" :disabled="!!busy" @click="load('forget')">{{ tr(' 确认移除 ') }}</button>
          <button :disabled="!!busy" @click="confirmForget = false">{{ tr(' 取消 ') }}</button>
        </template>
      </div>
    </template>
  </div>
</template>
<style scoped>
.token-meter {
  min-width: 0;
  line-height: 1.55;
  font-size: 14px;
  overflow-wrap: anywhere;
  --border: 1px solid var(--wu-divider, #e4dfed);
}
.tm-title {
  margin-bottom: 16px;
}
.token-meter h3 {
  margin: 0 0 9px;
  font-size: 15px;
}
.token-meter p {
  margin: 5px 0;
  color: var(--wu-muted);
  font-size: 13px;
}
.token-meter small {
  display: block;
  color: var(--wu-muted);
  padding: 0;
  font-weight: 400;
  font-size: 12px;
}
.token-meter button {
  font-size: 13px;
  padding: 7px 10px;
}
.token-meter select,
.token-meter input:not([type="checkbox"]),
.token-meter textarea {
  padding: 7px 9px;
  min-width: 0;
  max-width: 100%;
  border: var(--border);
  border-radius: 8px;
  color: inherit;
  background: white;
  font-size: 13px;
}
.token-meter select {
  max-width: min(100%, 360px);
}
.token-meter summary {
  cursor: pointer;
  color: #543a87;
  font-weight: 600;
}
.tm-line,
.tm-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.tm-line {
  justify-content: space-between;
}
.tm-live {
  margin: 0 0 12px;
  padding: 14px 18px;
  border: 1px solid #b5d7cf;
  border-radius: 12px;
  background: #f4faf8;
  font-variant-numeric: tabular-nums;
}
.tm-live strong {
  color: #18584e;
}
.tm-live .tm-actions {
  margin: 8px 0;
}
.tm-live button[aria-pressed="true"] {
  background: #d6eee7;
}
.tm-report {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 16px;
  background: #f4f1fb;
  padding: 16px 20px;
  border-radius: 12px;
  font-variant-numeric: tabular-nums;
}
.tm-amount {
  flex: 1 1 175px;
}
.tm-amount strong {
  font-size: 28px;
  letter-spacing: -0.03em;
  color: #49307f;
  line-height: 1.2;
}
.tm-report dl {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(120px, 1fr));
  flex: 3 1 420px;
  gap: 10px;
  margin: 0;
}
.tm-report dt {
  font-size: 12px;
  color: #665780;
}
.tm-report dd {
  font-weight: 600;
  margin: 0;
  font-size: 16px;
}
.token-meter p.tm-meta {
  margin: 10px 0 16px;
}
.tm-empty,
.tm-warning,
.tm-model,
.tm-chart {
  border: var(--border);
  border-radius: 10px;
  padding: 14px;
}
.tm-model,
.tm-warning {
  margin: 14px 0;
}
.tm-warning {
  background: #fffaef;
}
.token-meter .tm-error {
  color: #a03936;
}
.tm-charts {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 320px), 1fr));
  gap: 12px;
}
.tm-bar {
  position: relative;
  display: flex;
  width: 100%;
  justify-content: space-between;
  text-align: left;
  overflow: hidden;
  margin-top: 3px;
}
.tm-bar[aria-pressed="true"] {
  background: #efe8ff;
}
.tm-bar span {
  min-width: 0;
  color: #332949;
}
.tm-bar i {
  position: absolute;
  height: 3px;
  background: #8d72c7;
  left: 0;
  bottom: 0;
}
.tm-bar b,
.tm-toggle b {
  flex-shrink: 0;
  font-variant-numeric: tabular-nums;
}
.tm-model > summary {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.tm-model[open] > summary {
  margin-bottom: 8px;
}
.tm-model label {
  margin: 0;
  flex: 1 1 240px;
  font-size: 13px;
}
.tm-model .tm-actions {
  margin: 8px 0;
}
.tm-model pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  max-height: 160px;
  overflow: auto;
  line-height: 1.6;
  font-size: 12px;
  background: #f6f5f9;
  padding: 10px;
  border-radius: 8px;
  margin: 0 0 10px;
}
.tm-row {
  border-top: var(--border);
}
.token-meter .tm-toggle {
  display: grid;
  grid-template-columns: 18px minmax(0, 1fr) auto;
  gap: 10px;
  width: 100%;
  text-align: left;
  padding: 11px 6px;
}
.tm-toggle[aria-expanded="true"] svg {
  transform: rotate(90deg);
}
.tm-toggle span {
  color: #292437;
}
.tm-detail {
  margin: 0 0 15px 32px;
  border-left: 3px solid #e6def5;
  padding: 0 12px;
}
.tm-detail .tm-actions,
.tm-handoff {
  margin-top: 10px;
}
.tm-handoff textarea {
  width: 100%;
  resize: vertical;
}
.tm-footer {
  margin: 16px 0;
  padding-top: 10px;
  border-top: var(--border);
}
</style>
