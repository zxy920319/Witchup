<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { ui } from "./i18n";
import Feedback from "./Feedback.vue";
import { nextTick, ref, onMounted, onUnmounted, computed, watch } from "vue";
import type { Scan } from "./inventory";
import type { Proposal } from "./Proposal.vue";
import { taskMessage } from "./taskStatus";
import Trend from "./Trend.vue";
import ProcessTree from "./ProcessTree.vue";
import LocalModels from "./LocalModels.vue";
import CpuExplanation from "./CpuExplanation.vue";
import ServiceList, { type ServiceSnapshot } from "./ServiceList.vue";
import SystemOverview from "./SystemOverview.vue";
const props = defineProps<{
  hub?: string;
  visible?: boolean;
  busy?: boolean;
  files?: number;
  phase?: Proposal["phase"];
  native?: boolean;
  last?: Scan;
}>();
const emit = defineEmits<{
  connect: [];
  active: [boolean];
  stopping: [string, boolean];
  inventory: [boolean, boolean?];
}>();
defineExpose({ stop });
import { Channel, invoke } from "@tauri-apps/api/core";
import { Activity, Square } from "@lucide/vue";
type Reading = {
  generation: number;
  device: string;
  source: string;
  at_ms: number;
  ttl_ms: number;
  cpu_percent: number | null;
  total_bytes: number | null;
  available_bytes: number | null;
  process_count: number | null;
  volume?: { at_ms: number; total: number; free: number } | null;
  receive_bps?: number | null;
  send_bps?: number | null;
  service_status?: string;
  service_sequence?: number;
  services?: ServiceSnapshot | null;
  performance?: {
    at_ms: number;
    read_bps: number | null;
    write_bps: number | null;
    dedicated_bytes: number | null;
    dedicated_total?: number | null;
    busiest_gpu_percent?: number | null;
  } | null;
};
const rows = ref<Reading[]>([]);
const latest = computed(() => rows.value[0]);
const enabled = ref(false),
  message = ref(""),
  stale = ref(false);
const starting = ref(false);
const releasing = ref<number>();
const stopFailed = ref(false);
const stopStatus = computed(() => {
  if (enabled.value) return "";
  if (stopFailed.value) return ui.value.stopFailed;
  return starting.value || releasing.value !== undefined ? ui.value.stopping : "";
});
watch(stopStatus, (value) => emit("stopping", value, stopFailed.value));
watch(
  () => enabled.value || !!stopStatus.value,
  (value) => emit("active", value),
);
import { activeRequests, sampleValue } from "./monitor";
import { useInventory } from "./inventory";
const inventory = useInventory();
const range = defineModel<number>("limit", { default: 30 });
const showTasks = ref(false);
const progress = computed(() => {
  if (
    !showTasks.value ||
    !latest.value ||
    stale.value ||
    inventory.lastSnapshotAt === 0 ||
    latest.value.at_ms - inventory.lastSnapshotAt > 4000
  )
    return null;
  const state = inventory.state;
  const cards = (state.batch ?? []).flatMap((t) =>
    t.status === "running" && t.card ? [t.card] : [],
  );
  if (state.proposal) cards.push(state.proposal);
  return activeRequests(cards);
});

const hasMonitor = computed(() =>
  ["enabled", "probing", "denied", "offline"].includes(props.hub ?? ""),
);
const hubText = computed(() => {
  switch (props.hub) {
    case "enabled":
      return "已连接 Hub，开始监控后会自动显示服务器资源。";
    case "probing":
      return "已连接 Hub，正在核对服务器监控权限…";
    case "denied":
      return "已连接 Hub，当前设备没有服务器监控权限。";
    case "offline":
      return "已连接 Hub，服务器监控暂时无法连接。";
    case "unsupported":
      return "已连接 Hub，服务器暂未提供资源监控。";
    case "paused":
      return "设备连接已暂停，本机监控可继续使用。";
    case "checking":
    case "recovering":
      return "正在核对 Hub 连接…";
    case "unconfirmed":
      return "等待 Hub 确认设备连接。";
    case "unavailable":
      return "暂时无法连接 Hub，本机监控可继续使用。";
    default:
      return "连接 Hub 后可查看服务器资源。";
  }
});
const expanded = ref(false);
const reviewing = ref(false);
const confirming = ref(false);
const clearing = ref(false);
const historyResult = ref<"success" | "error">();
const historyButton = ref<HTMLButtonElement>();
async function clearHistory() {
  if (enabled.value || stopStatus.value || clearing.value) return;
  historyResult.value = undefined;
  clearing.value = true;
  try {
    await invoke("clear_monitor_history");
    reviewing.value = false;
    historyResult.value = "success";
  } catch {
    reviewing.value = false;
    historyResult.value = "error";
  } finally {
    clearing.value = false;
    confirming.value = false;
    await nextTick();
    const button = historyButton.value;
    if (button && !document.hidden && document.activeElement === document.body &&
        !document.querySelector("dialog[open]") && button.getClientRects().length) {
      button.focus({ preventScroll: true });
      button.closest(".archive")?.scrollIntoView?.({ block: "nearest" });
    }
  }
}
const services = ref(false),
  performanceCounters = ref(true);
const threshold = ref(10);
const observedAt = ref(0);
const volumeExpired = computed(() => {
  const v = latest.value?.volume;
  return !!v && observedAt.value - v.at_ms >= 60000;
});
const volume = computed(() => {
  const row = latest.value,
    v = row?.volume;
  if (
    !v ||
    stale.value ||
    v.at_ms > row.at_ms ||
    volumeExpired.value ||
    !(v.total > 0 && v.free >= 0 && v.free <= v.total)
  )
    return;
  return v;
});
const remaining = computed(() => {
  const row = latest.value;
  const memory = row?.available_bytes,
    total = row?.total_bytes,
    disk = volume.value;
  return [
    {
      name: "内存",
      value:
        !stale.value &&
        memory != null &&
        total != null &&
        total > 0 &&
        memory >= 0 &&
        memory <= total
          ? (100 * memory) / total
          : null,
    },
    {
      name: "系统盘",
      value: disk ? (100 * disk.free) / disk.total : null,
      expired: volumeExpired.value,
    },
  ];
});
const metric = defineModel<
  "cpu" | "memory" | "receive" | "send" | "read" | "write" | "gpu" | "processes"
>("metric", { default: "cpu" });
const perf = computed(() => latest.value?.performance);
const expired = computed(
  () =>
    stale.value ||
    (perf.value &&
      (observedAt.value - perf.value.at_ms >= 15000 ||
        latest.value.at_ms < perf.value.at_ms)),
);
const visibleRows = computed(() => rows.value.slice(0, range.value));
const points = computed(() => {
  const series: { at: number; value: number | null }[] = [];
  for (const row of [...visibleRows.value].reverse()) {
    let value: number | null;
    switch (metric.value) {
      case "processes":
        value = sampleValue(row, "processes");
        break;
      case "gpu":
      case "read":
      case "write": {
        const p = row.performance;
        if (
          !p ||
          p.at_ms <= (series.at(-1)?.at ?? 0) ||
          p.at_ms > row.at_ms ||
          row.at_ms - p.at_ms >= 15000
        )
          continue;
        series.push({
          at: p.at_ms,
          value:
            metric.value === "gpu"
              ? (p.busiest_gpu_percent ?? null)
              : metric.value === "read"
                ? p.read_bps
                : p.write_bps,
        });
        continue;
      }
      case "cpu":
        value = row.cpu_percent;
        break;
      case "memory":
        value =
          row.total_bytes && row.available_bytes !== null
            ? (1 - row.available_bytes / row.total_bytes) * 100
            : null;
        break;
      case "receive":
        value = row.receive_bps ?? null;
        break;
      case "send":
        value = row.send_bps ?? null;
        break;
    }
    series.push({ at: row.at_ms, value });
  }
  return series;
});
const rate = (value?: number | null) =>
  value == null
    ? "未知"
    : value >= 1048576
      ? (value / 1048576).toFixed(2) + " MiB/s"
      : (value / 1024).toFixed(1) + " KiB/s";
let version = 0,
  generation: number | undefined,
  timer = 0,
  expiry = 0;
// Cached probes can expire before their enclosing Win32 sample. Wake only
// at the next expiry, without requesting extra readings from the host.
function scheduleExpiry(token: number, sample: Reading) {
  if (token !== version) return;
  const now = Date.now();
  observedAt.value = Math.max(now, sample.at_ms);
  let next = sample.at_ms + sample.ttl_ms;
  stale.value = now >= next || now < sample.at_ms - 1000;
  if (stale.value) return;
  const { volume, performance, services } = sample;
  for (const deadline of [
    volume && volume.at_ms + 60000,
    performance && performance.at_ms + 15000,
    services && services.at_ms + services.ttl_ms,
  ]) {
    if (deadline && deadline > observedAt.value && deadline < next)
      next = deadline;
  }
  expiry = window.setTimeout(() => scheduleExpiry(token, sample), next - now);
}
async function release(g: number) {
  releasing.value = g;
  stopFailed.value = false;
  let deadline = 0;
  try {
    await Promise.race([
      invoke("stop_local", { generation: g }),
      new Promise<never>((_, reject) => {
        deadline = window.setTimeout(reject, 6000);
      }),
    ]);
    if (releasing.value === g) releasing.value = undefined;
  } catch {
    if (releasing.value === g) stopFailed.value = true;
  } finally {
    clearTimeout(deadline);
  }
}
function stop() {
  expanded.value = false;
  showTasks.value = false;
  if (releasing.value !== undefined) {
    if (stopFailed.value) void release(releasing.value);
    return;
  }
  ++version;
  threshold.value = 10;
  enabled.value = false;
  rows.value = [];
  stale.value = false;
  clearTimeout(timer);
  clearTimeout(expiry);
  if (generation !== undefined) void release(generation);
  generation = undefined;
}
async function read(token: number, g: number) {
  let deadline = 0;
  try {
    const history = await Promise.race([
      invoke<Reading[] | null>("read_local", { generation: g }),
      new Promise<never>((_, reject) => {
        deadline = window.setTimeout(reject, 12000);
      }),
    ]);
    if (token !== version) return;
    if (
      !history ||
      history.some(
        (r) =>
          r.generation !== g || r.device !== "local" || r.source !== "Win32",
      )
    ) {
      stop();
      return;
    }
    const sample = history[0];
    if (!sample) {
      if (!document.hidden)
        timer = window.setTimeout(() => read(token, g), 2000);
      return;
    }
    const left = sample.at_ms + sample.ttl_ms - Date.now();
    if (
      left > 0 &&
      left <= sample.ttl_ms + 1000 &&
      (!latest.value || sample.at_ms >= latest.value.at_ms)
    ) {
      clearTimeout(expiry);
      rows.value = history.slice(0, 30);
      scheduleExpiry(token, sample);
    }
    timer = window.setTimeout(() => read(token, g), 2000);
  } catch {
    if (token === version) {
      stop();
      message.value = "采样中断，请重新开启。";
    }
  } finally {
    clearTimeout(deadline);
  }
}
async function start() {
  if (enabled.value || stopStatus.value) return;
  if (clearing.value) return;
  reviewing.value = confirming.value = false;
  historyResult.value = undefined;
  starting.value = true;
  message.value = "";
  enabled.value = true;
  const token = ++version;
  let deadline = 0;
  try {
    const revoked = new Channel<number>();
    let early: number | undefined;
    revoked.onmessage = (id) => {
      if (releasing.value === id) {
        releasing.value = undefined;
        stopFailed.value = false;
      } else if (generation === id) {
        generation = undefined;
        stop();
        message.value = "本机监控已停止，已断开订阅。";
      } else early = id;
    };
    if (
      !performanceCounters.value &&
      ["gpu", "read", "write"].includes(metric.value)
    )
      metric.value = "cpu";
    const g = await Promise.race([
      invoke<number | null>("start_local", {
        revoked,
        scope: {
          services: services.value,
          performance: performanceCounters.value,
        },
      }),
      new Promise<never>((_, reject) => {
        deadline = window.setTimeout(reject, 6000);
      }),
    ]);
    if (token !== version) {
      if (g != null) void release(g);
      return;
    }
    if (g == null) {
      stop();
      message.value = "暂时无法开始监控，请在窗口中重试。";
      return;
    }
    generation = g;
    starting.value = false;
    if (early === g) {
      revoked.onmessage(g);
      return;
    }
    if (!document.hidden) void read(token, g);
  } catch {
    if (token === version) {
      stop();
      message.value = "本机计数器暂不可用。";
    }
  } finally {
    clearTimeout(deadline);
    starting.value = false;
  }
}
function visibility() {
  if (!enabled.value || generation === undefined) return;
  clearTimeout(timer);
  clearTimeout(expiry);
  ++version;
  stale.value = true;
  if (!document.hidden) void read(version, generation);
}
onMounted(() => {
  document.addEventListener("visibilitychange", visibility);
  window.addEventListener("pagehide", stop);
});
onUnmounted(() => {
  document.removeEventListener("visibilitychange", visibility);
  window.removeEventListener("pagehide", stop);
  if (enabled.value) stop();
});
const percent = (n: number | null) =>
  n === null ? "未知" : n.toFixed(1) + "%";
const memory = (r: Reading) =>
  r.total_bytes === null || r.available_bytes === null
    ? "未知"
    : ((r.total_bytes - r.available_bytes) / 1073741824).toFixed(1) + " GiB";
const time = (n: number) =>
  new Date(n).toLocaleTimeString(language(), { hour12: false });
</script>
<template>
  <main :class="{ live: !!latest }">
    <header>
      <div>
        <h1>{{ tr('系统监控') }}</h1>
        <span>{{ enabled ? tr('本机每 2 秒更新，隐藏到托盘后每 10 秒更新') : tr('运行模型时，查看整台电脑的显存和内存用量') }}</span>
      </div>
      <button data-monitor-stop class="outline" v-if="enabled" @click="stop">
        <Square />{{ tr('停止监控 ') }}</button>
      <button
        v-else-if="stopStatus"
        data-retry-stop
        class="outline"
        :disabled="!stopFailed"
        @click="stop"
      >
        {{ stopFailed ? ui.monitorRetry : stopStatus }}
      </button>
      <button
        data-monitor-start
        :disabled="clearing"
        class="primary"
        v-else
        @click="start"
      >
        <Activity />{{ tr('开始监控 ') }}</button>
    </header>
    <Feedback v-if="stopStatus || message" style="margin-bottom: 16px"
      :tone="stopStatus && !stopFailed ? 'info' : 'warning'"
      :urgent="stopFailed" :title="stopStatus || displayMessage(message)" />
    <template v-if="latest">
      <SystemOverview
        :latest="latest"
        :stale="stale"
        :visible="visible"
        :host="hasMonitor"
        :gpu="performanceCounters"
      />
      <p v-if="!hasMonitor" class="meta">
        {{ displayMessage(hubText) }}
        <button
          v-if="!hub || hub === 'unbound' || hub === 'unconfirmed'"
          class="wu-link"
          data-connect-hub
          @click="emit('connect')"
        >{{ tr(' 连接 Hub ') }}</button>
      </p>
      <ServiceList
        v-if="services"
        :history="rows.map((row) => row.services)"
        :snapshot="latest.services"
        :key="generation"
        :status="latest.service_status"
        :sequence="latest.service_sequence"
        :target="{
          device: 'local',
          source: 'Windows SCM',
          generation: generation!,
        }"
        :now="observedAt"
        :stale="stale"
      />
      <p v-else class="meta">{{ tr(' 本机服务与端口未开启。请先停止监控，勾选「查看本机服务与端口」，再开始监控。 ') }}</p>
      <details @toggle="expanded = ($event.target as HTMLDetailsElement).open">
        <summary>{{ tr('本机采样详情') }}</summary>
        <div class="stats">
          <div>
            <span>{{ tr('CPU 使用率') }}</span
            ><strong>{{ stale ? tr('已过期') : percent(latest.cpu_percent) }}</strong>
          </div>
          <div>
            <span>{{ tr('已用物理内存') }}</span
            ><strong>{{ stale ? tr('已过期') : memory(latest) }}</strong>
          </div>
          <div>
            <span>{{ tr('系统进程数') }}</span
            ><strong>{{ stale ? tr('已过期') : (latest.process_count ?? tr('未知')) }}</strong>
          </div>
        </div>
        <p class="meta">{{ tr(' 来源 {0} · 最近采样 {1}', latest.source, time(latest.at_ms)) }}
        </p>
        <p class="meta">
          <template v-if="phase"
            >Desktop ·
            {{ phase === "running" ? tr('1 项受托任务 · 进程运行中，进度未知') : displayMessage(taskMessage(phase, native)) }}
            <a href="#current-task">{{ tr('查看本次受托任务与活动') }}</a>
            ·
          </template>{{ tr(' 外部工具任务活动未知 ') }}</p>
        <div class="reserve">
          <span
            v-for="r in remaining"
            :key="r.name"
            :class="{ low: r.value != null && r.value < threshold }"
          >
            {{ r.name }}{{ tr('可用 ') }}{{ stale || r.expired ? tr('已过期') : percent(r.value) }}
            <strong v-if="r.value != null && r.value < threshold">{{ tr(' · 低于 {0}%', threshold) }}</strong
            >
          </span>
          <label
            >{{ tr('本次提醒阈值 ') }}<input
              type="range"
              min="0"
              max="30"
              step="5"
              v-model.number="threshold"
              :aria-label="tr('余量提醒阈值')"
            />
            {{ threshold ? threshold + "%" : tr('关闭') }}
          </label>
        </div>
        <section class="trend">
          <button
            data-metric="processes"
            :aria-pressed="metric === 'processes'"
            @click="metric = 'processes'"
          >{{ tr(' 系统进程数 ') }}</button>
          <label
            ><input
              data-active-requests
              type="checkbox"
              v-model="showTasks"
            />{{ tr('查看本桌面已报告的任务进度') }}</label
          >
          <p v-if="progress">{{ tr(' 本机受托请求 · 执行中 {0} · 等待 {1} · 待核对 {2}。按请求去重，与系统进程数分开统计。 ', progress.running, progress.waiting, progress.uncertain) }}</p>
          <button
            data-monitor-vault
            @click="
              stop();
              emit('inventory', false);
            "
          >{{ tr(' 停止监控并查看文件 ') }}</button>
          <div class="tools">
            <h2>{{ tr('资源趋势') }}</h2>
            <div class="filters">
              <select :aria-label="tr('监控指标')" v-model="metric">
                <option value="cpu">{{ tr('CPU 使用率') }}</option>
                <option value="processes">{{ tr('系统进程数') }}</option>
                <option value="memory">{{ tr('内存使用率') }}</option>
                <option v-if="performanceCounters" value="gpu">{{ tr(' GPU 最忙引擎 ') }}</option>
                <option value="receive">{{ tr('网络接收') }}</option>
                <option value="send">{{ tr('网络发送') }}</option>
                <option v-if="performanceCounters" value="read">{{ tr(' 磁盘读取 ') }}</option>
                <option v-if="performanceCounters" value="write">{{ tr(' 磁盘写入 ') }}</option>
              </select>
              <select data-sample-limit :aria-label="tr('采样范围')" v-model="range">
                <option :value="10">{{ tr('最近 10 条') }}</option>
                <option :value="30">{{ tr('最近 30 条') }}</option>
              </select>
            </div>
          </div>
          <Trend
            v-if="points.length"
            :points="points"
            :percent="
              metric === 'cpu' || metric === 'memory' || metric === 'gpu'
            "
          />
          <p v-else class="meta">{{ tr('暂无可用读数') }}</p>
          <CpuExplanation
            v-if="
              metric === 'cpu' &&
              visible !== false &&
              generation != null &&
              !stale
            "
            :key="generation"
            :generation="generation"
          />
          <div class="tools net">
            <span>{{ tr('物理网卡合计') }}</span
            ><span>{{ tr('接收 {0}', stale ? tr('已过期') : rate(latest.receive_bps)) }}</span
            ><span>{{ tr('发送 {0}', stale ? tr('已过期') : rate(latest.send_bps)) }}</span>
          </div>
          <div v-if="performanceCounters" class="tools net">
            <span>{{ tr('物理磁盘合计') }}</span>
            <span>{{ tr('读取 {0}', expired ? tr('已过期') : rate(perf?.read_bps)) }}</span>
            <span>{{ tr('写入 {0}', expired ? tr('已过期') : rate(perf?.write_bps)) }}</span>
          </div>
          <div v-if="performanceCounters" class="tools net">
            <span
              >{{ tr('GPU 最忙引擎 {0}', expired ? tr('已过期') : percent(perf?.busiest_gpu_percent ?? null)) }}</span
            >
            <span>{{ tr('专用显存合计') }}</span>
            <span>{{ expired ? tr('已过期') : perf?.dedicated_bytes == null ? tr('未知') : (perf.dedicated_bytes / 1073741824).toFixed(2) + " GiB" }}</span>
            <span
              >Windows PDH · {{ perf ? time(perf.at_ms) : tr('暂无数据') }}</span
            >
          </div>
        </section>
        <ProcessTree
          v-if="expanded && visible !== false && !stale && generation != null"
          :key="generation"
          :generation="generation"
        />
        <section class="tools storage">
          <div>
            <h2>{{ tr('本机模型') }}</h2>
            <LocalModels
              v-if="
                expanded && visible !== false && !stale && generation != null
              "
              :key="generation"
              :generation="generation"
              :now="observedAt"
            />
            <p v-else>{{ tr('模型状态未知') }}</p>
            <p v-if="!last">{{ tr('尚无可查的目录盘点。') }}</p>
            <p v-else-if="last.status === 'partial'">{{ tr(' 部分文件离线，仅可查本次已读取的模型文件。 ') }}</p>
          </div>
          <button
            data-model-files
            v-if="last"
            @click="emit('inventory', false, true)"
          >{{ tr(' 查看已盘点的模型文件 ') }}</button>
        </section>
        <section class="tools storage">
          <div>
            <h2>{{ tr('Windows 系统盘') }}</h2>
            <span v-if="volume">{{ tr(' 可用 {0} / {1} GiB · {2}', (volume.free / 1073741824).toFixed(1), (volume.total / 1073741824).toFixed(1), time(volume.at_ms)) }} </span
            ><span v-else>{{ stale ? tr('已过期') : tr('容量未知') }}</span>
            <div v-if="busy">{{ tr('盘点中 · {0} 个文件', files ?? 0) }}</div>
            <div v-else-if="last">
              {{ tr('{0} {1} 个文件 ', last.status === "partial" ? tr('部分离线 · 已读取') : tr('最近一次目录盘点 ·'), last.files) }}</div>
          </div>
          <div class="filters">
            <button
              data-inventory
              class="outline"
              @click="emit('inventory', false)"
            >{{ tr(' 文件盘点 ') }}</button>
          </div>
        </section>
        <section>
          <div class="tools">
            <h2>{{ tr('本次采样') }}</h2>
            <span>{{ tr('显示 {0} 条 · 停止后清空', visibleRows.length) }}</span>
          </div>
          <table>
            <thead>
              <tr>
                <th>{{ tr('本机时间') }}</th>
                <th>CPU</th>
                <th>{{ tr('已用内存') }}</th>
                <th>{{ tr('进程数') }}</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="r of visibleRows" :key="r.at_ms">
                <td>{{ time(r.at_ms) }}</td>
                <td>{{ percent(r.cpu_percent) }}</td>
                <td>{{ memory(r) }}</td>
                <td>{{ r.process_count ?? tr('未知') }}</td>
              </tr>
            </tbody>
          </table>
        </section>
      </details>
    </template>
    <template v-else>
      <section class="intro" :aria-busy="!!(enabled || stopStatus)">
        <h2 v-if="enabled || stopStatus">
          {{ enabled ? tr('正在读取本机数据…') : tr('正在停止监控…') }}
        </h2>
        <template v-else>
          <h2>{{ tr('运行本地 AI，先看这三项') }}</h2>
          <div class="guide">
            <div>
              <b>{{ tr('GPU · 正在计算吗？') }}</b>
              <p>{{ tr('生成文字或图片时，显卡使用率通常会上升。') }}</p>
            </div>
            <div>
              <b>{{ tr('显存 · 模型装得下吗？') }}</b>
              <p>{{ tr('模型和上下文会占用显存。可用空间越少，越容易加载失败。') }}</p>
            </div>
            <div>
              <b>{{ tr('内存 · 电脑会卡吗？') }}</b>
              <p>{{ tr('模型、编辑器和浏览器共用内存。快用满时，切换应用可能变慢。') }}</p>
            </div>
          </div>
          <p>{{ tr(' 点击「开始监控」即可查看本机。使用云端模型时，这里只显示你电脑上的开销。 ') }}</p>
        </template>
        <p v-if="!enabled" class="meta">
          {{ displayMessage(hubText) }}
          <button
            v-if="!hub || hub === 'unbound' || hub === 'unconfirmed'"
            class="wu-link"
            data-connect-hub
            @click="emit('connect')"
          >{{ tr(' 连接 Hub ') }}</button>
        </p>
        <fieldset :disabled="enabled" class="broker">
          <label
            ><input
              type="checkbox"
              v-model="services"
              data-services
            />{{ tr('查看本机服务与端口') }}</label
          >
          <p>{{ tr(' 只读查看 Windows 事件日志、搜索、更新服务和 TCP 11434、8188。开始后需停止监控才能更改。 ') }}</p>
        </fieldset>
        <details>
          <summary>{{ tr('本机采样范围') }}</summary>
          <span
            >{{ tr('基础监控读取 CPU、内存、进程总数、系统盘容量和物理网卡流量。') }}</span
          >
          <fieldset :disabled="enabled">
            <legend>{{ tr('本次附加读数') }}</legend>
            <label
              ><input
                type="checkbox"
                v-model="performanceCounters"
                data-performance
              />{{ tr('磁盘读写速率、GPU 最忙引擎和专用显存') }}</label
            >
          </fieldset>
          <span
            >{{ tr('GPU 计数按引擎汇总，不保存进程标识。不连接应用，不读取会话或网络内容。') }}</span
          >
        </details>
      </section>
      <Feedback v-if="!enabled && !stopStatus && historyResult" reveal
        :tone="historyResult" :urgent="historyResult === 'error'" class="history-feedback"
        :title="historyResult === 'success' ? tr('已清除本机和服务器的资源历史。') : tr('清除历史的结果尚未确认')"
        :detail="historyResult === 'error' ? tr('请先查看历史记录，核对清除结果后再操作。') : undefined" />
      <div v-if="!enabled && !stopStatus" class="archive">
        <div>
          <b>{{ tr('最近 24 小时') }}</b>
          <p>{{ tr('资源读数保存在本机。停止后保留历史，未采样时段留空。') }}</p>
        </div>
        <template v-if="confirming">
          <span>{{ tr('清除本机和所有服务器的历史？') }}</span>
          <button
            class="outline"
            :disabled="clearing"
            @click="confirming = false"
          >{{ tr(' 取消 ') }}</button>
          <button class="primary" :disabled="clearing" @click="clearHistory">
            {{ clearing ? tr('正在清除…') : tr('确认清除') }}
          </button>
        </template>
        <template v-else>
          <button ref="historyButton" class="outline" data-review @click="reviewing = !reviewing">
            {{ reviewing ? tr('收起历史') : tr('查看本机历史') }}
          </button>
          <button @click="historyResult = undefined; confirming = true">{{ tr('清除历史') }}</button>
        </template>
      </div>
      <SystemOverview
        v-if="reviewing"
        :visible="visible"
        :host="false"
        :gpu="true"
        :stale="true"
      />
    </template>
  </main>
</template>
<style scoped>
.live {
  padding-top: 18px;
}
.live header {
  margin-bottom: 14px;
}
.live h1 {
  font-size: 24px;
  margin: 0;
}
.live header span {
  font-size: 13px;
  color: #625b72;
}

.intro {
  padding: 20px 22px;
}
.intro h2 {
  margin: 0 0 12px;
  font-size: 18px;
}
.guide {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(158px, 1fr));
  gap: 22px;
}
.intro .meta { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
.intro .meta .wu-link { color: var(--wu-accent); padding: 5px 8px; }
.broker label { margin-bottom: 0; cursor: pointer; }
.intro .broker p { margin: 0; }
.guide b {
  color: #573499;
}
.intro p,
.archive p {
  font-size: 14px;
  color: #625b72;
  margin: 6px 0;
  line-height: 1.75;
}
.broker {
  margin: 18px 0 0;
  min-width: 0;
  border: 0;
  border-top: 1px solid #e8e4ef;
  padding: 18px 0 4px;
  border-radius: 0;
}
.history-feedback { margin-top: 16px; scroll-margin-bottom: 125px; }
.archive {
  scroll-margin-bottom: 16px;
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  margin: 20px 0;
}
.archive div {
  margin-right: auto;
}
.archive button {
  font-size: 14px;
}
summary {
  cursor: pointer;
  color: #6142b8;
  padding: 12px 0;
}
fieldset {
  border: 1px solid #ded9e9;
  border-radius: 10px;
  padding: 12px 18px;
  text-align: left;
  display: grid;
  gap: 8px;
  max-width: 100%;
}
fieldset input {
  accent-color: #6142b8;
}
.reserve,
.reserve label {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
.reserve {
  margin-bottom: 16px;
  font-size: 13px;
}
.reserve label {
  margin-left: auto;
  gap: 6px;
}
.reserve input {
  width: 85px;
  accent-color: #62459b;
}
.low {
  color: #8e400c;
  background: #fff2df;
  padding: 4px 8px;
  border-radius: 6px;
}
.trend,
.storage {
  margin-bottom: 16px;
}
.filters {
  display: flex;
  gap: 8px;
  align-items: center;
}
select {
  background: white;
  color: #392859;
  font: inherit;
  border: 1px solid #ded9e9;
  border-radius: 8px;
  padding: 6px;
}
.net {
  background: #faf9fc;
  flex-wrap: wrap;
}
.storage,
.empty {
  text-wrap: pretty;
  flex-wrap: wrap;
}
.filters button {
  white-space: nowrap;
}
@media (max-height: 650px) {
  .intro { padding: 16px 18px; }
  .intro h2 { margin-bottom: 10px; }
  .guide { gap: 16px; }
  .intro p, .archive p { font-size: 13px; line-height: 1.55; margin: 4px 0; }
  .broker { margin-top: 10px; padding: 12px 0 2px; gap: 5px; }
  .intro summary { padding: 8px 0 2px; }
  .archive { margin: 14px 0; }
}
</style>
