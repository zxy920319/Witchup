<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { ui, locale } from "./i18n";
import { computed, ref, watch, onMounted, onUnmounted, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import {
  Boxes,
  GitPullRequest,
  GitBranch,
  Bot,
  History,
  ChevronRight,
  RefreshCw,
  ArrowUpRight,
  ArrowLeft,
  CalendarDays,
  Inbox,
} from "@lucide/vue";
import OverviewPulls from "./OverviewPulls.vue";
import OverviewSessions from "./OverviewSessions.vue";
import TokenMeter from "./TokenMeter.vue";
import OverviewTrees from "./OverviewTrees.vue";
import DecisionPanel from "./DecisionPanel.vue";
import {
  journal,
  maskFor,
  sources,
  type Snapshots,
  type Snapshot,
  type Source,
  type Period,
} from "./workspaceJournal";
import "./workspaceOverview.css";
const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{ manage: [path?: string] }>();
const panels = {
  sessions: OverviewSessions,
  pulls: OverviewPulls,
  trees: OverviewTrees,
};
const icons = { sessions: Bot, pulls: GitPullRequest, trees: GitBranch };
const labels = ui;
const periods = computed<Record<Period, string>>(() => ({
  new: ui.value.since, day: ui.value.today, week: ui.value.week, month: ui.value.month,
}));
const data = ref<Snapshots>({});
const busy = ref<Partial<Record<Source, boolean>>>({});
const errors = ref<Partial<Record<Source, string>>>({});
const generation = { pulls: 0, sessions: 0, trees: 0 };
const last = ref<Partial<Record<Source, number>>>({});
const view = ref<Source | "journal">("journal");
const meterSession = ref<string | null>(null);
function showMeter(id = "", row = "") {
  if (row) focusRef.value = row;
  meterSession.value = id;
  nextTick(() => { if (root.value) root.value.scrollTop = 0; });
}
const focusRef = ref("");
const project = ref(""),
  device = ref(""),
  period = ref<Period>("new"),
  limit = ref(8);
const now = ref(new Date());
const root = ref<HTMLElement>();
const message = ref("");
const readWarning = ref(false);
const loadedHub = ref(false);
let clock = 0;
let scroll = 0;
const mask = computed(() => maskFor(project.value, device.value));
const projects = computed(() =>
  [
    ...new Set(
      sources.flatMap((s) =>
        [...(data.value[s]?.items || []), ...(data.value[s]?.events || [])]
          .map((row) => row.project || ("repo" in row && row.repo))
          .filter(Boolean),
      ),
    ),
  ].sort(),
);
const devices = computed(() => [
  ...new Set(
    sources.flatMap(
      (s) =>
        data.value[s]?.events.map(
          (e) =>
            e.device ||
            (s === "trees" ? "本机" : s === "pulls" ? "GitHub" : "未知设备"),
        ) || [],
    ),
  ),
]);
const events = computed(() =>
  journal(data.value, project.value, device.value, period.value, now.value),
);
const visible = computed(() => events.value.slice(0, limit.value));
const count = (s: Source) => rows(s).length;
const rows = (s: Source) =>
  data.value[s]?.items.filter(
    (r) => !project.value || project.value === (r.project || r.repo),
  ) || [];
const fmt = (n: number) =>
  new Date(n * 1000).toLocaleTimeString(locale.value, {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
const day = (n: number) =>
  new Date(n * 1000).toLocaleDateString(locale.value, {
    month: "short",
    day: "numeric",
  });
const preview = (s: Source, r: Record<string, any>) =>
  s === "pulls"
    ? "#" + r.number + " " + r.title
    : s === "trees"
      ? r.branch || r.path
      : [r.agent, r.key || r.title].filter(Boolean).join(" · ");
const highlights = (s: Source) =>
  rows(s)
    .slice()
    .sort((a, b) =>
      s === "pulls"
        ? Number(a.bot) - Number(b.bot) ||
          Number(b.requested) - Number(a.requested)
        : (b.contact || b.time || 0) - (a.contact || a.time || 0),
    )
    .slice(0, 2);
const coverage = computed(
  () => rows("sessions").filter((r) => r.usage != null).length,
);
const status = (s: Source) =>
  busy.value[s]
    ? "正在核对…"
    : data.value[s]
      ? [
          data.value[s]?.partial ? tr("部分结果") : "",
          s === "pulls"
            ? data.value[s]?.login
            : s === "sessions"
              ? loadedHub.value
                ? tr("含 Hub")
                : tr("本机")
              : tr("本机"),
          fmt(data.value[s]!.fetchedAt),
        ]
          .filter(Boolean)
          .join(" · ")
      : last.value[s]
        ? "上次成功 " + fmt(last.value[s]!)
        : "";
const hubNotice = computed(() => data.value.sessions?.notice);
function reset(s: Source) {
  generation[s]++;
  busy.value[s] = false;
  delete data.value[s];
  delete errors.value[s];
  if (s === "sessions") loadedHub.value = false;
}
async function load(
  s: Source,
  hub = false,
  shared = s === "pulls" && !!data.value.pulls?.shared,
) {
  if (!props.active || busy.value[s] || document.hidden) return;
  reset(s);
  const id = generation[s];
  busy.value[s] = true;
  try {
    const result = await invoke<Snapshot>("workspace_read", {
      source: hub ? "hub" : shared ? "pulls_shared" : s,
    });
    if (id !== generation[s]) return;
    if (
      !result?.scope ||
      !Array.isArray(result.items) ||
      !Array.isArray(result.events)
    )
      throw new Error();
    data.value[s] = result;
    if (s === "sessions") loadedHub.value = hub;
    last.value[s] = result.fetchedAt;
    now.value = new Date();
  } catch (e) {
    if (generation[s] === id)
      errors.value[s] =
        typeof e === "string" && e.length < 150
          ? e
          : "没有取得数据，请重新核对权限或连接。";
  } finally {
    if (id === generation[s]) {
      busy.value[s] = false;
      if (
        project.value &&
        !sources.some((k) => busy.value[k]) &&
        !projects.value.includes(project.value)
      )
        project.value = "";
      if (
        device.value &&
        !sources.some((k) => busy.value[k]) &&
        !devices.value.includes(device.value)
      )
        device.value = "";
    }
  }
}
function refresh() {
  void load("trees");
  void load("sessions", loadedHub.value);
  if (data.value.pulls) void load("pulls");
}
function refreshDecisions(source: Source | "hub" | "pulls_shared") {
  if (source === "hub") void load("sessions", true);
  else if (source === "pulls_shared") void load("pulls", false, true);
  else void load(source);
}
function jump(target: Source | "journal", id = "") {
  meterSession.value = null;
  if (target !== "journal" && !sources.includes(target)) return;
  if (view.value === "journal" && target !== "journal")
    scroll = root.value?.scrollTop || 0;
  if (
    target !== "journal" &&
    id &&
    project.value &&
    !rows(target).some((r) => (r.ref || r.id) === id)
  )
    project.value = "";
  focusRef.value = id;
  view.value = target;
  message.value = "";
  nextTick(() => {
    if (root.value) root.value.scrollTop = target === "journal" ? scroll : 0;
  });
}
const locating = ref(false);
async function openBoard(project: string, ticket: string) {
  if (locating.value || !data.value.sessions?.scope) return;
  locating.value = true;
  message.value = "正在核对 Hub 当前授权…";
  try {
    await go("workspace_board", {
      project,
      ticket,
      scope: data.value.sessions.scope,
    });
  } finally {
    locating.value = false;
  }
}
async function go(command: string, args: Record<string, string>) {
  try {
    await invoke(command, args);
    message.value = "";
  } catch {
    message.value = "无法定位目标，请重新核对来源。";
  }
}
function sync() {
  if (!props.active || document.hidden) {
    meterSession.value = null;
    for (const s of sources) reset(s);
    project.value = device.value = focusRef.value = message.value = "";
    last.value = {};
  } else {
    void load("sessions");
    void load("trees");
  }
}
watch(() => props.active, sync);
watch([project, device, period], () => {
  limit.value = 8;
});
// Only acknowledge rows actually visible in the foreground. Preserve the
// current page until the next successful read instead of moving it under the user.
let observer: IntersectionObserver | undefined;
let timer = 0;
const confirmed = new Set<string>();
function watchRows() {
  observer?.disconnect();
  window.clearTimeout(timer);
  if (
    typeof IntersectionObserver === "undefined" ||
    !props.active ||
    meterSession.value !== null || view.value !== "journal" ||
    document.hidden ||
    !document.hasFocus()
  )
    return;
  const onScreen = new Set<number>();
  const current = visible.value;
  const bit = mask.value;
  observer = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        const i = Number((e.target as HTMLElement).dataset.entry);
        if (e.intersectionRatio >= 0.65) onScreen.add(i);
        else onScreen.delete(i);
      }
      window.clearTimeout(timer);
      timer = window.setTimeout(async () => {
        if (
          !props.active ||
            meterSession.value !== null ||
          view.value !== "journal" ||
          document.hidden ||
          !document.hasFocus() ||
          mask.value !== bit ||
          visible.value !== current
        )
          return;
        const tokens = [
          ...new Set(
            [...onScreen].flatMap((i) =>
              current[i]?.unread ? current[i].tokens : [],
            ),
          ),
        ]
          .filter((t) => !confirmed.has(bit + t))
          .slice(0, 64);
        if (!tokens.length) return;
        try {
          await invoke("workspace_viewed", { tokens, mask: bit });
          tokens.forEach((t) => confirmed.add(bit + t));
          readWarning.value = false;
        } catch {
          readWarning.value = true;
        }
      }, 450);
    },
    { root: root.value, threshold: [0.65] },
  );
  root.value
    ?.querySelectorAll("[data-entry]")
    .forEach((n) => observer!.observe(n));
}
watch([visible, view, meterSession, () => props.active], watchRows, { flush: "post" });
onMounted(() => {
  sync();
  clock = window.setInterval(() => {
    now.value = new Date();
  }, 60000);
  document.addEventListener("visibilitychange", sync);
  window.addEventListener("focus", watchRows);
});
onUnmounted(() => {
  observer?.disconnect();
  window.clearTimeout(timer);
  window.clearInterval(clock);
  document.removeEventListener("visibilitychange", sync);
  window.removeEventListener("focus", watchRows);
  for (const s of sources) generation[s]++;
});
</script>
<template>
  <main ref="root" class="ws-home">
    <div class="ws-width">
      <div class="ws-header">
        <div>
          <h1>{{ ui.workspace }}</h1>
          <p>
            {{
              now.toLocaleDateString(locale, {
                month: "long",
                day: "numeric",
                weekday: "short",
              })
            }}
          </p>
        </div>
        <div class="ws-actions">
          <select :aria-label="ui.scope" v-model="project">
            <option value="">{{ ui.allProjects }}</option>
            <option v-for="p in projects" :key="p">{{ p }}</option>
          </select>
          <button
            class="ws-icon"
            :aria-label="ui.reload"
            :title="ui.reload"
            @click="refresh"
          >
            <RefreshCw :size="16" />
          </button>
          <button class="ws-manage" @click="emit('manage')">
            <Boxes :size="16" />{{ ui.manage }}
          </button>
        </div>
      </div>
      <nav class="ws-tabs" :aria-label="ui.workspaceNav">
        <button :aria-pressed="meterSession === null && view === 'journal'" @click="jump('journal')">
          <History :size="16" />{{ ui.recent }}
        </button>
        <button
          v-for="s of sources"
          :key="s"
          :aria-pressed="meterSession === null && view === s"
          @click="jump(s)"
        >
          <component :is="icons[s]" :size="16" />{{ displayMessage(labels[s]) }}
          <b v-if="data[s]">{{ count(s) }}{{ data[s]?.partial ? "+" : "" }}</b>
        </button>
        <button :aria-pressed="meterSession !== null" @click="showMeter()">{{ ui.tokenUsage }}</button>
      </nav>
      <p v-if="message" role="alert" class="ws-error">{{ displayMessage(message) }}</p>
      <div v-if="meterSession !== null" class="ws-box ws-detail">
        <button class="ws-link" @click="jump(view,focusRef)"><ArrowLeft :size="15" />{{ ui.back.replace('{page}', view === 'journal' ? ui.journal : displayMessage(labels[view])) }}</button>
        <TokenMeter :session="meterSession || undefined" @changed="load('sessions')" />
      </div>
      <div v-show="meterSession === null && view === 'journal'" class="ws-grid">
        <div class="ws-feed ws-box">
          <div class="ws-row">
            <h2><CalendarDays :size="18" />{{ ui.journal }}</h2>
            <select v-model="device" :aria-label="ui.sourceDevice">
              <option value="">{{ ui.allDevices }}</option>
              <option v-for="d in devices" :key="d" :value="d">{{ d }}</option>
            </select>
          </div>
          <div class="ws-dates">
            <button
              v-for="(label, id) of periods"
              :key="id"
              :aria-pressed="period === id"
              @click="period = id"
            >
              {{ displayMessage(label) }}
            </button>
          </div>
          <p
            role="status"
            v-if="
              readWarning || sources.some((s) => data[s]?.markersUnavailable)
            "
            class="ws-error"
          >{{ tr(' 已看进度暂时不可用，记录仍可浏览。 ') }}</p>
          <div v-if="!visible.length" class="ws-blank">
            <Inbox :size="30" /><strong>{{ sources.some((s) => busy[s]) ? tr('正在核对最近工作…') : period === "new" ? tr('当前范围没有新记录') : tr('这段时间未查到记录') }}</strong>
            <p>{{ tr('仅汇总已读取的项目和来源。') }}</p>
            <button v-if="period !== 'month'" @click="period = 'month'">{{ tr(' 查看近 30 天 ') }}<ChevronRight :size="14" />
            </button>
          </div>
          <template v-for="(row, i) in visible" :key="row.token || row.id">
            <div
              class="ws-day"
              v-if="!i || day(visible[i - 1].time) !== day(row.time)"
            >
              {{ day(row.time) }}
            </div>
            <button
              class="ws-event"
              :data-entry="i"
              :title="row.title"
              @click="
                row.prUrl
                  ? go('workspace_open_pr', { url: row.prUrl })
                  : jump(row.source, row.ref)
              "
            >
              <span class="ws-mark" :class="row.source"
                ><component
                  :is="row.prUrl ? GitPullRequest : icons[row.source]"
                  :size="17"
              /></span>
              <span class="ws-event-copy"
                ><strong>{{ row.title }}</strong>
                <span>{{
                  [
                    row.project,
                    row.actor === "未知" ? tr("操作人未知") : row.actor,
                    row.detail,
                    row.origins.length > 1
                      ? row.origins.map((s) => displayMessage(labels[s])).join(" / ")
                      : "",
                  ]
                    .filter(Boolean)
                    .join(" · ")
                }}</span> </span
              ><time>{{ fmt(row.time) }}</time
              ><ChevronRight :size="14" />
            </button>
          </template>
          <button
            v-if="events.length > limit"
            class="ws-more"
            @click="limit += 12"
          >{{ tr(' 再看 {0} 条 ', Math.min(events.length - limit, 12)) }}</button>
        </div>
        <div class="ws-side">
          <DecisionPanel class="ws-box ws-preview" :data="data" :failures="errors" :loading="busy"
            :project="project" @refresh="refreshDecisions" @manage="emit('manage')" />
          <div v-for="s of sources" :key="s" class="ws-box ws-preview">
            <div class="ws-row">
              <button class="ws-title" @click="jump(s)">
                <component :is="icons[s]" :size="17" />{{ displayMessage(labels[s]) }}<ChevronRight :size="14" />
              </button>
              <button
                v-if="s !== 'pulls' || data.pulls"
                :disabled="busy[s]"
                class="ws-icon"
                :aria-label="ui.refresh.replace('{page}', labels[s])"
                @click="load(s, s === 'sessions' && loadedHub)"
              >
                <RefreshCw :size="14" />
              </button>
            </div>
            <div class="ws-note" v-if="status(s)">{{ displayMessage(status(s)) }}</div>
            <div v-if="errors[s]" class="ws-error" role="status">
              {{ displayMessage(errors[s]) }}
            </div>
            <button
              class="ws-short"
              v-for="r of highlights(s)"
              :key="r.ref || r.id"
              @click="jump(s, r.ref || r.id)"
            >
              <span>{{ preview(s, r) }}</span><ArrowUpRight :size="14" />
            </button>
            <p v-if="data[s] && !count(s)" class="ws-note">
              {{ s === "trees" ? tr('还没有可见的工作树，可到空间管理核对盘点范围。') : tr('当前范围没有记录') }}
            </p>
            <p v-if="s === 'sessions' && count(s)" class="ws-note">{{ tr(' Token 计量覆盖 {0} / {1} 个会话 ', displayMessage(coverage), count(s)) }}</p>
            <p v-if="s === 'sessions' && hubNotice" class="ws-note">
              {{ displayMessage(hubNotice) }}
            </p>
            <button
              v-if="s === 'sessions' && !loadedHub"
              class="ws-link"
              :disabled="busy[s]"
              @click="load('sessions', true)"
            >{{ tr(' 核对 Hub 会话 ') }}<ChevronRight :size="14" />
            </button>
            <template v-if="s === 'pulls' && !data.pulls">
              <p v-if="!errors.pulls" class="ws-note">{{ tr(' 通过本机 GitHub CLI 只读查询当前账号的仓库、发起和待评审的 PR。 ') }}</p>
              <button
                class="ws-link"
                :disabled="busy.pulls"
                @click="load('pulls')"
              >
                {{ errors.pulls ? tr('重新读取') : tr('读取 GitHub') }}
                <ChevronRight :size="14" />
              </button>
            </template>
            <button
              v-if="s === 'trees' && !count(s) && !busy.trees"
              class="ws-link"
              @click="emit('manage')"
            >{{ tr(' 查看盘点 ') }}<ChevronRight :size="14" />
            </button>
          </div>
        </div>
      </div>
      <div v-if="meterSession === null && view !== 'journal'" class="ws-box ws-detail">
        <div class="ws-row">
          <button class="ws-link" @click="jump('journal')">
            <ArrowLeft :size="15" />{{ ui.backJournal }}
          </button>
          <div class="ws-actions">
            <span class="ws-note">{{ displayMessage(status(view)) }}</span>
            <button
              v-if="view === 'pulls'"
              :disabled="busy.pulls"
              @click="load('pulls', false, !data.pulls?.shared)"
            >
              {{ data.pulls?.shared ? ui.defaultOnly : ui.sharedRepos }}
            </button>
            <button
              v-if="view === 'sessions'"
              :disabled="busy.sessions"
              @click="load('sessions', !loadedHub)"
            >
              {{ loadedHub ? ui.localOnly : ui.hubSessions }}
            </button>
            <button
              class="ws-link"
              :disabled="busy[view]"
              @click="load(view, view === 'sessions' && loadedHub)"
            >
              <RefreshCw :size="14" />{{
                view === "pulls" && !data.pulls ? ui.loadGitHub : ui.refreshAction
              }}
            </button>
          </div>
        </div>
        <p v-if="errors[view]" role="alert" class="ws-error">
          {{ displayMessage(errors[view]) }}
        </p>
        <component
          v-if="data[view]"
          :is="panels[view]"
          :data="data[view] as any"
          :project="project"
          :focus-ref="focusRef"
          :related="data"
          @jump="jump"
          @meter="showMeter"
          @board="openBoard"
          @manage="emit('manage', $event)"
          @open="go('workspace_open_pr', { url: $event })"
          @task="go('workspace_task', { request: $event })"
        />
        <div v-else-if="!errors[view] && !busy[view]" class="ws-blank">
          <GitPullRequest :size="26" /><strong>{{ tr('跨仓库查看开放 PR') }}</strong>
          <p>{{ tr(' 点击「读取 GitHub」，通过本机 GitHub CLI 查询当前账号，只读访问。 ') }}</p>
        </div>
      </div>
    </div>
  </main>
</template>
