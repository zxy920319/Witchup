<script setup lang="ts">
import { ref, onMounted, onUnmounted, computed, watch } from "vue";
import type { Scan } from "./inventory";
import type { Proposal } from "./Proposal.vue";
import { taskMessage } from "./taskStatus";
import Trend from "./Trend.vue";
import ProcessTree from "./ProcessTree.vue";
import LocalModels from "./LocalModels.vue";
import CpuExplanation from "./CpuExplanation.vue";
import ServiceList, { type ServiceSnapshot } from "./ServiceList.vue";
import SystemOverview from "./SystemOverview.vue";
import MonitorBroker from "./MonitorBroker.vue";
defineProps<{
  visible?: boolean;
  busy?: boolean;
  files?: number;
  phase?: Proposal["phase"];
  native?: boolean;
  last?: Scan;
}>();
const emit = defineEmits<{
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
  services?: ServiceSnapshot | null;
  performance?: {
    at_ms: number;
    read_bps: number | null;
    write_bps: number | null;
    dedicated_bytes: number | null;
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
  if (stopFailed.value) return "停止未确认，请重试或从托盘停止本机监控。";
  return starting.value || releasing.value !== undefined ? "等待停止确认" : "";
});
watch(stopStatus, (value) => emit("stopping", value, stopFailed.value));
watch(
  () => enabled.value || !!stopStatus.value,
  (value) => emit("active", value),
);
import { activeRequests, sampleValue } from "./monitor";
import { useInventory } from "./inventory";
const inventory = useInventory();
const range = defineModel<number>("limit",{default:30});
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

const brokerForm=ref<InstanceType<typeof MonitorBroker>>()
const hostEnabled=ref(false)
const expanded=ref(false)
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
>("metric",{default:"cpu"});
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
      case "processes": value = sampleValue(row,"processes"); break;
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
  expanded.value=false;
  hostEnabled.value=false;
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
        message.value = "本机监控已停止，订阅和趋势已清空。";
      } else early = id;
    };
    if (
      !performanceCounters.value &&
      ["gpu", "read", "write"].includes(metric.value)
    )
      metric.value = "cpu";
    let remote
    try {remote=brokerForm.value?.config()}
    catch{stop();message.value="请检查 MQTT 代理地址和状态主题，或取消勾选仅查看本机。";return}
    hostEnabled.value=!!remote
    const g = await Promise.race([
      invoke<number | null>("start_local", {
        revoked,
        broker:remote?.broker??null,
        saved:remote?.saved??false,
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
      message.value = remote?"无法开启，请检查 MQTT 地址、主题与已保存配置，或取消勾选仅查看本机。":"窗口不可见，未开始采样。";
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
  new Date(n).toLocaleTimeString("zh-CN", { hour12: false });
</script>
<template>
  <main>
    <header>
      <div>
        <h1>系统监控</h1>
        <span>本机每 2 秒更新 · 隐藏到托盘后每 10 秒更新</span>
      </div>
      <button data-monitor-stop class="outline" v-if="enabled" @click="stop">
        <Square />停止并清空
      </button>
      <button
        v-else-if="stopStatus"
        data-retry-stop
        class="outline"
        :disabled="!stopFailed"
        @click="stop"
      >
        {{ stopFailed ? "重试停止" : stopStatus }}
      </button>
      <button data-monitor-start class="primary" v-else @click="start">
        <Activity />开启本次监控
      </button>
    </header>
    <div role="alert" v-if="stopStatus || message" class="alert">
      {{ stopStatus || message }}
    </div>
    <template v-if="latest">
      <SystemOverview :latest="latest" :stale="stale" :visible="visible" :host="hostEnabled" :gpu="performanceCounters" />
      <details @toggle="expanded=($event.target as HTMLDetailsElement).open">
      <summary>本机采样详情</summary>
      <div class="stats">
        <div>
          <span>CPU 使用率</span
          ><strong>{{ stale ? "已过期" : percent(latest.cpu_percent) }}</strong>
        </div>
        <div>
          <span>已用物理内存</span
          ><strong>{{ stale ? "已过期" : memory(latest) }}</strong>
        </div>
        <div>
          <span>系统进程数</span
          ><strong>{{
            stale ? "已过期" : (latest.process_count ?? "未知")
          }}</strong>
        </div>
      </div>
      <p class="meta">
        来源 {{ latest.source }} · 最近采样 {{ time(latest.at_ms) }}
      </p>
      <p class="meta">
        <template v-if="phase"
          >Desktop ·
          {{
            phase === "running"
              ? "1 项受托任务 · 进程运行中，进度未知"
              : taskMessage(phase, native)
          }}
          <a href="#current-task">查看本次受托任务与活动</a>
          ·
        </template>
        外部工具任务活动未知
      </p>
      <div class="reserve">
        <span
          v-for="r in remaining"
          :key="r.name"
          :class="{ low: r.value != null && r.value < threshold }"
        >
          {{ r.name }}可用
          {{ stale || r.expired ? "已过期" : percent(r.value) }}
          <strong v-if="r.value != null && r.value < threshold">
            · 低于 {{ threshold }}%</strong
          >
        </span>
        <label
          >本次提醒阈值
          <input
            type="range"
            min="0"
            max="30"
            step="5"
            v-model.number="threshold"
            aria-label="余量提醒阈值"
          />
          {{ threshold ? threshold + "%" : "关闭" }}
        </label>
      </div>
      <section class="trend">
        <button data-metric="processes" :aria-pressed="metric === 'processes'" @click="metric = 'processes'">系统进程数</button>
        <label><input data-active-requests type="checkbox" v-model="showTasks" />查看本桌面已报告的任务进度</label>
        <p v-if="progress">本机受托请求 · 执行中 {{ progress.running }} · 等待 {{ progress.waiting }} · 待核对 {{ progress.uncertain }}。按请求去重，与系统进程数分开统计。</p>
        <button data-monitor-vault @click="stop(); emit('inventory',false)">停止监控并查看文件</button>
        <div class="tools">
          <h2>资源趋势</h2>
          <div class="filters">
            <select aria-label="监控指标" v-model="metric">
              <option value="cpu">CPU 使用率</option>
              <option value="processes">系统进程数</option>
              <option value="memory">内存使用率</option>
              <option v-if="performanceCounters" value="gpu">
                GPU 最忙引擎
              </option>
              <option value="receive">网络接收</option>
              <option value="send">网络发送</option>
              <option v-if="performanceCounters" value="read">磁盘读取</option>
              <option v-if="performanceCounters" value="write">磁盘写入</option>
            </select>
            <select data-sample-limit aria-label="采样范围" v-model="range">
              <option :value="10">最近 10 条</option>
              <option :value="30">最近 30 条</option>
            </select>
          </div>
        </div>
        <Trend
          v-if="points.length"
          :points="points"
          :percent="metric === 'cpu' || metric === 'memory' || metric === 'gpu'"
        />
        <p v-else class="meta">暂无可用读数</p>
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
          <span>物理网卡合计</span
          ><span>接收 {{ stale ? "已过期" : rate(latest.receive_bps) }}</span
          ><span>发送 {{ stale ? "已过期" : rate(latest.send_bps) }}</span>
        </div>
        <div v-if="performanceCounters" class="tools net">
          <span>物理磁盘合计</span>
          <span>读取 {{ expired ? "已过期" : rate(perf?.read_bps) }}</span>
          <span>写入 {{ expired ? "已过期" : rate(perf?.write_bps) }}</span>
        </div>
        <div v-if="performanceCounters" class="tools net">
          <span
            >GPU 最忙引擎
            {{
              expired ? "已过期" : percent(perf?.busiest_gpu_percent ?? null)
            }}</span
          >
          <span>专用显存合计</span>
          <span>{{
            expired
              ? "已过期"
              : perf?.dedicated_bytes == null
                ? "未知"
                : (perf.dedicated_bytes / 1073741824).toFixed(2) + " GiB"
          }}</span>
          <span>Windows PDH · {{ perf ? time(perf.at_ms) : "暂无数据" }}</span>
        </div>
      </section>
      <ProcessTree
        v-if="expanded && visible !== false && !stale && generation != null"
        :key="generation"
        :generation="generation"
      />
      <ServiceList
        v-if="services"
        :history="rows.map((row) => row.services)"
        :snapshot="latest.services"
        :target="{
          device: 'local',
          source: 'Windows SCM',
          generation: generation!,
        }"
        :now="observedAt"
        :stale="stale"
      />
      <section class="tools storage">
        <div>
          <h2>本机模型</h2>
          <LocalModels
            v-if="expanded && visible !== false && !stale && generation != null"
            :key="generation"
            :generation="generation"
            :now="observedAt"
          />
          <p v-else>模型状态未知</p>
          <p v-if="!last">尚无可查的目录盘点。</p>
          <p v-else-if="last.status === 'partial'">
            部分文件离线，仅可查本次已读取的模型文件。
          </p>
        </div>
        <button
          data-model-files
          v-if="last"
          @click="emit('inventory', false, true)"
        >
          查看已盘点的模型文件
        </button>
      </section>
      <section class="tools storage">
        <div>
          <h2>Windows 系统盘</h2>
          <span v-if="volume">
            可用 {{ (volume.free / 1073741824).toFixed(1) }} /
            {{ (volume.total / 1073741824).toFixed(1) }} GiB ·
            {{ time(volume.at_ms) }} </span
          ><span v-else>{{ stale ? "已过期" : "容量未知" }}</span>
          <div v-if="busy">盘点中 · {{ files ?? 0 }} 个文件</div>
          <div v-else-if="last">
            {{
              last.status === "partial"
                ? "部分离线 · 已读取"
                : "最近一次目录盘点 ·"
            }}
            {{ last.files }} 个文件
          </div>
        </div>
        <div class="filters">
          <button
            data-inventory
            class="outline"
            @click="emit('inventory', false)"
          >
            文件盘点
          </button>
        </div>
      </section>
      <section>
        <div class="tools">
          <h2>本次采样</h2>
          <span>显示 {{ visibleRows.length }} 条 · 停止后清空</span>
        </div>
        <table>
          <thead>
            <tr>
              <th>本机时间</th>
              <th>CPU</th>
              <th>已用内存</th>
              <th>进程数</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="r of visibleRows" :key="r.at_ms">
              <td>{{ time(r.at_ms) }}</td>
              <td>{{ percent(r.cpu_percent) }}</td>
              <td>{{ memory(r) }}</td>
              <td>{{ r.process_count ?? "未知" }}</td>
            </tr>
          </tbody>
        </table>
      </section>
      </details>
    </template>
    <section v-else class="empty">
      <Activity />
      <h2>
        {{
          enabled
            ? "正在读取本机计数"
            : stopStatus
              ? "本机趋势已清空"
              : "尚未开启监控"
        }}
      </h2>
      <span>无需连接 Hub 即可查看本机资源。</span>
      <fieldset :disabled="enabled" class="broker"><MonitorBroker ref="brokerForm"/></fieldset>
      <span>历史仅在本次监控期间保留，最长 24 小时。停止后清空。</span>
      <details><summary>本机采样范围</summary>
      <span>基础监控读取 CPU、内存、进程总数、系统盘容量和物理网卡流量。</span>
      <fieldset :disabled="enabled">
        <legend>本次附加读数</legend>
        <label
          ><input
            type="checkbox"
            v-model="performanceCounters"
            data-performance
          />磁盘读写速率、GPU 最忙引擎和专用显存</label
        >
        <label
          ><input
            type="checkbox"
            v-model="services"
            data-services
          />事件日志、搜索、系统更新服务和 TCP 11434、8188 监听状态</label
        >
      </fieldset>
      <span
        >GPU
        计数按引擎汇总，不保存进程标识。不连接应用，不读取会话或网络内容。</span
      >
      </details>
      <span
        >切换页面或隐藏到托盘后继续采样。</span
      >
    </section>
  </main>
</template>
<style scoped>
.broker{width:min(100%,680px);min-width:0;border:none}summary{cursor:pointer;color:#6142b8;padding:12px 0}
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
</style>
