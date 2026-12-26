<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed, ref, shallowRef, onMounted, onUnmounted, watch } from "vue";
import { Monitor, Server } from "@lucide/vue";
import { invoke } from "@tauri-apps/api/core";
type Metric = "cpu" | "memory" | "disk" | "gpu" | "vram" | "temperature";
type Point = { at: number; gap?: boolean; uptime?: number | null } & Record<
  Metric,
  number | null
>;
type Timeline = {
  host_epoch?: number;
  local: Point[];
  hub: Point[];
  save_error?: boolean;
  state: string;
  latest: Point | null;
};
type Reading = {
  generation: number;
  at_ms: number;
  cpu_percent: number | null;
  available_bytes: number | null;
  total_bytes: number | null;
  volume?: { at_ms: number; total: number; free: number } | null;
  performance?: {
    at_ms: number;
    dedicated_total?: number | null;
    dedicated_bytes?: number | null;
    busiest_gpu_percent?: number | null;
  } | null;
};
const props = defineProps<{
  latest?: Reading;
  stale: boolean;
  visible?: boolean;
  host: boolean;
  gpu: boolean;
}>();
const history = shallowRef<Timeline>(),
  now = ref(Date.now()),
  error = ref(false);
const metric = ref<Metric>(props.gpu ? "gpu" : "memory"),
  hours = ref(props.latest ? 1 : 24);
const labels: Record<Metric, string> = {
  cpu: "CPU",
  memory: "内存",
  disk: "系统盘",
  gpu: "GPU",
  vram: "显存",
  temperature: "温度",
};
const help: Record<Metric, string> = {
  gpu: "生成内容时 GPU 占用高很常见。这里显示全机最忙的显卡引擎。",
  vram: "模型权重和上下文会占用显存。显存快满时，可以尝试更小的模型或缩短上下文。",
  memory:
    "模型、编辑器和浏览器共用内存。内存持续接近满载时，系统可能频繁读写磁盘。",
  cpu: "CPU 负责准备数据、编译代码，也能运行模型。编译时短暂升高很常见。",
  disk: "下载模型前，先核对系统盘剩余空间。模型保存在其他盘时，请查看对应磁盘。",
  temperature: "长时间运行任务时，留意服务器温度是否持续升高。",
};
const localKeys = computed<Metric[]>(() =>
  props.gpu ? ["gpu", "vram", "memory", "cpu"] : ["memory", "cpu"],
);
const hubKeys: Metric[] = ["cpu", "memory", "disk", "temperature"];
const keys = computed<Metric[]>(() => [
  ...localKeys.value,
  "disk",
  ...(props.host ? ["temperature" as const] : []),
]);
const gib = (n: number) => n / 1073741824;
const format = (v?: number | null) =>
  v == null
    ? "—"
    : metric.value === "vram"
      ? v.toFixed(1) + " GiB"
      : metric.value === "temperature"
        ? Math.round(v) + " °C"
        : percent(v);

const clock = (at: number) =>
  new Date(at).toLocaleTimeString(language(), { hour12: false });
const percent = (n?: number | null) =>
  n == null || !Number.isFinite(n) || n < 0 || n > 100
    ? "—"
    : Math.round(n) + "%";
const age = (at: number) => now.value - at;
const used = (total?: number | null, free?: number | null) =>
  total && total > 0 && free != null && free >= 0 && free <= total
    ? 100 * (1 - free / total)
    : null;
const pc = computed<Point | null>(() => {
  if (!props.latest) return null;
  const r = props.latest,
    v = r.volume,
    p = r.performance;
  return {
    at: r.at_ms,
    temperature: null,
    vram:
      p &&
      p.at_ms <= r.at_ms &&
      age(p.at_ms) < 15000 &&
      p.dedicated_bytes != null
        ? gib(p.dedicated_bytes)
        : null,
    cpu: r.cpu_percent,
    memory: used(r.total_bytes, r.available_bytes),
    disk:
      v && v.at_ms <= r.at_ms && age(v.at_ms) < 60000
        ? used(v.total, v.free)
        : null,
    gpu:
      p && p.at_ms <= r.at_ms && age(p.at_ms) < 15000
        ? (p.busiest_gpu_percent ?? null)
        : null,
  };
});
const remote = computed(() => history.value?.latest);
const healthySample = computed(
  () =>
    props.host &&
    !error.value &&
    history.value?.state === "ok" &&
    remote.value &&
    age(remote.value.at) < 45000 &&
    age(remote.value.at) >= -5000,
);
const high = computed(() => {
  const r = remote.value;
  return (
    r && (["cpu", "memory", "disk"] as const).find((k) => (r[k] ?? 0) >= 90)
  );
});
const waitingSince = ref(Date.now());
const status = computed(() => {
  if (!props.host) return "未启用";
  if (error.value) return "读取失败";
  const h = history.value;
  if (!h) return "正在连接";
  if (healthySample.value) {
    if (high.value) return labels[high.value] + " 占用高";
    if (
      [h.latest?.cpu, h.latest?.memory, h.latest?.disk].some((v) => v == null)
    )
      return "部分数据缺失";
    return "资源正常";
  }
  if (h.state === "denied") return "无查看权限";
  if (!h.state || h.state === "unavailable") return "服务器监控暂不可用";
  if (h.state === "offline") return "连接中断，重试中";
  if (h.state === "invalid") return "数据无效或过期";
  if (h.state === "waiting")
    return age(waitingSince.value) > 45000 ? "未收到采样" : "等待新采样";
  if (h.state === "checking") return "正在连接";
  return remote.value && age(remote.value.at) >= 75000
    ? "数据已过期"
    : "采样中断";
});
const hint = computed(() => {
  if (status.value === "无查看权限") return "请在设备连接中核对 Hub 授权。";
  if (status.value === "未收到采样")
    return "服务器还没有发来新的读数，本机监控正常运行。";
  if (status.value === "数据无效或过期") return "正在等待服务器更新读数。";
  return "本机监控可继续使用，服务器读数会自动更新。";
});
function uptime(sec?: number | null) {
  if (sec == null) return "—";
  return sec >= 86400
    ? Math.floor(sec / 86400) + " 天"
    : sec >= 3600
      ? Math.floor(sec / 3600) + " 小时"
      : Math.floor(sec / 60) + " 分钟";
}
const capacity = computed(() => props.latest?.performance?.dedicated_total);
function usage(k: Metric) {
  if (props.stale || !pc.value) return null;
  if (k === "vram")
    return capacity.value && pc.value.vram != null
      ? (100 * pc.value.vram) / gib(capacity.value)
      : null;
  return pc.value[k];
}
function value(k: Metric) {
  if (props.stale || !pc.value) return "—";
  const v = pc.value[k];
  if (k === "vram" && v != null && !capacity.value)
    return v.toFixed(1) + " GiB";
  return percent(usage(k));
}
function detail(k: Metric) {
  if (props.stale || !pc.value) return "等待更新";
  const v = pc.value[k];
  if (v == null)
    return k === "gpu" || k === "vram" ? "暂未获取读数" : "等待采样";
  if (k === "memory" && props.latest?.total_bytes)
    return (
      gib((props.latest.total_bytes * v) / 100).toFixed(1) +
      " / " +
      gib(props.latest.total_bytes).toFixed(1) +
      " GiB"
    );
  if (k === "vram" && capacity.value)
    return v.toFixed(1) + " / " + gib(capacity.value).toFixed(1) + " GiB";
  return k === "gpu"
    ? "最忙显卡引擎"
    : k === "vram"
      ? "已用专用显存"
      : "处理器负载";
}
const availableDisk = computed(() =>
  !props.stale && pc.value?.disk != null && props.latest?.volume
    ? gib(props.latest.volume.free).toFixed(1) + " GiB"
    : null,
);
let alive = true,
  busy = false,
  timer = 0,
  lastSync = 0;
async function sync() {
  if (document.hidden || props.visible === false) return;
  now.value = Date.now();
  if (
    busy ||
    (now.value >= lastSync &&
      now.value - lastSync < (props.latest ? 4000 : 60000))
  )
    return;
  busy = true;
  lastSync = now.value;
  try {
    const hadHost = props.host;
    const h = await invoke<Timeline | null>("system_timeline", {
      generation: props.latest?.generation ?? null,
      localAfter: history.value?.local.at(-1)?.at ?? 0,
      hubAfter: history.value?.hub.at(-1)?.at ?? 0,
    });
    if (!alive || hadHost !== props.host) return;
    if (!h || !Array.isArray(h.local) || !Array.isArray(h.hub)) {
      error.value = true;
      return;
    }
    if (h.state === "waiting" && history.value?.state !== "waiting")
      waitingSince.value = Date.now();
    const merge = (prev: Point[] = [], next: Point[]) => {
      const tail = prev.at(-1)?.at ?? 0;
      return prev
        .concat(next.filter((p) => p.at > tail))
        .filter(
          (p) => p.at >= now.value - 86400000 && p.at <= now.value + 5000,
        );
    };
    const changed = h.host_epoch !== history.value?.host_epoch;
    history.value = {
      ...h,
      local: merge(history.value?.local, h.local),
      hub:
        !props.host || h.state === "denied"
          ? []
          : merge(changed ? [] : history.value?.hub, h.hub),
    };
    error.value = false;
  } catch {
    error.value = true;
  } finally {
    busy = false;
  }
}
function refresh() {
  lastSync = 0;
  void sync();
}
watch(() => props.visible, refresh);
watch(
  () => props.host,
  () => {
    if (history.value)
      history.value = {
        ...history.value,
        hub: [],
        latest: null,
        state: "checking",
      };
    if (!props.host && metric.value === "temperature") metric.value = "gpu";
    refresh();
  },
);
onMounted(() => {
  if (!props.latest) refresh();
  timer = window.setInterval(sync, 1000);
  document.addEventListener("visibilitychange", refresh);
});
onUnmounted(() => {
  alive = false;
  clearInterval(timer);
  document.removeEventListener("visibilitychange", refresh);
});
const cursor = ref<number>();
const series = computed(() => {
  const h = history.value;
  function list(points: Point[], last?: Point | null) {
    const start = now.value - hours.value * 3600000;
    const items = points.filter(
      (p) => p.at >= start && p.at <= now.value + 5000,
    );
    if (last && last.at >= start && last.at > (items.at(-1)?.at ?? 0))
      items.push(last);
    return items;
  }
  const sets =
    metric.value === "temperature"
      ? []
      : [
          {
            label: "本机",
            color: "#008177",
            items: list(h?.local ?? [], pc.value),
          },
        ];
  if (props.host && !["gpu", "vram"].includes(metric.value))
    sets.unshift({
      label: "Hub 主机",
      color: "#7047d2",
      items: list(h?.hub ?? [], remote.value),
    });
  return sets;
});
const span = computed(() =>
  Math.min(
    hours.value * 3600000,
    Math.max(
      60000,
      ...series.value.map((s) => now.value - (s.items[0]?.at ?? now.value)),
    ),
  ),
);
const x = (at: number) =>
  Math.min(1000, 1000 * (1 - (now.value - at) / span.value));
const ceiling = computed(() => {
  if (metric.value !== "vram") return 100;
  let max = capacity.value ? gib(capacity.value) : 1;
  for (const s of series.value)
    for (const p of s.items) max = Math.max(max, p.vram ?? 0);
  return Math.ceil(max);
});
function tick(n: number) {
  return metric.value === "temperature"
    ? n + "°C"
    : metric.value === "vram"
      ? +((ceiling.value * n) / 100).toFixed(2) + " GiB"
      : n + "%";
}
const plots = computed(() =>
  series.value.map((s) => {
    let path = "",
      area = "",
      lastX = 0,
      prior = 0;
    const dots: { x: number; y: number }[] = [];
    for (const p of s.items) {
      const v = p[metric.value];
      if (v == null) {
        if (prior) area += "L" + lastX + " 100 Z ";
        prior = 0;
        continue;
      }
      const y = Math.max(0, Math.min(100, 100 - (100 * v) / ceiling.value));
      const px = x(p.at);
      const gap = !prior || p.gap || p.at - prior > 45000;
      if (gap) {
        if (prior) area += "L" + lastX + " 100 Z ";
        area += "M" + px + " 100 ";
      }
      area += "L" + px.toFixed(2) + " " + y.toFixed(2) + " ";
      lastX = px;
      if (gap || p === s.items.at(-1)) dots.push({ x: px, y });
      path += (gap ? "M" : "L") + px.toFixed(2) + " " + y.toFixed(2) + " ";
      prior = p.at;
    }
    if (prior) area += "L" + lastX + " 100 Z ";
    return { ...s, path, dots, area };
  }),
);
const atCursor = computed(
  () => now.value - span.value * (1 - (cursor.value ?? 1)),
);
function nearest(items: Point[]) {
  let distance = 22501,
    value: number | null = null;
  for (const p of items) {
    const d = Math.abs(p.at - atCursor.value);
    if (d < distance) {
      distance = d;
      value = p[metric.value];
    }
  }
  return format(value);
}
function move(e: PointerEvent) {
  const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
  cursor.value = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
}
function step(dir: number) {
  cursor.value = Math.min(
    1,
    Math.max(0, (cursor.value ?? 1) + (dir * 16000) / span.value),
  );
}
</script>
<template>
  <div class="overview">
    <section v-if="latest" class="computer">
      <div class="line">
        <strong><Monitor :size="19" />{{ tr('我的电脑') }}</strong
        ><small>{{ stale ? tr('采样已过期') : tr('更新于 {0}', clock(latest.at_ms)) }}</small>
      </div>
      <div class="meters">
        <button
          v-for="k in localKeys"
          :key="k"
          :aria-pressed="metric === k"
          @click="metric = k"
        >
          <span>{{ displayMessage(labels[k]) }}</span><b>{{ value(k) }}</b>
          <div class="track">
            <div :style="{ width: Math.min(100, usage(k) ?? 0) + '%' }" />
          </div>
          <small>{{ displayMessage(detail(k)) }}</small>
        </button>
      </div>
      <div v-if="host" class="server">
        <div class="line">
          <strong><Server :size="18" />{{ tr('Hub 服务器') }}</strong>
          <span :class="['status', { ok: status === '资源正常' }]"
            >{{ displayMessage(status) }} {{ remote ? " · " + clock(remote.at) : "" }}</span
          >
        </div>
        <template v-if="host">
          <div class="remote" v-if="healthySample && remote">
            <button
              v-for="k in hubKeys"
              :key="k"
              @click="metric = k"
              :aria-pressed="metric === k"
            >
              {{ displayMessage(labels[k]) }}
              <b>{{ k === "temperature" ? remote.temperature == null ? "—" : Math.round(remote.temperature) + "°C" : percent(remote[k]) }}</b>
            </button>
            <small>{{ tr('已运行 {0}', displayMessage(uptime(remote.uptime))) }}</small>
          </div>
          <p v-else>{{ displayMessage(hint) }}</p>
        </template>
      </div>
    </section>
    <section class="chart">
      <div class="line">
        <h2>{{ latest ? tr('历史趋势') : tr('本机历史') }}</h2>
        <div class="group" :aria-label="tr('指标')">
          <button
            v-for="k in keys"
            :key="k"
            :aria-pressed="metric === k"
            @click="metric = k"
          >
            {{ displayMessage(labels[k]) }}
          </button>
        </div>
        <div class="filters">
          <div class="group">
            <button
              v-for="n in [1, 6, 24]"
              :key="n"
              :aria-pressed="n === hours"
              @click="hours = n"
            >
              {{ tr('{0} 小时 ', n) }}</button>
          </div>
        </div>
      </div>
      <div class="legend">
        <div class="group">
          <span class="key" v-for="s in plots" :key="s.label"
            ><i :style="{ background: s.color }" />{{ displayMessage(s.label) }}</span
          >
        </div>
        <p class="tip">
          {{ displayMessage(help[metric]) }}
          {{ metric === "disk" && availableDisk ? tr('本机剩余 {0}', availableDisk) : "" }}
        </p>
      </div>
      <div
        class="plot"
        tabindex="0"
        role="img"
        :aria-label="tr('{0} 历史读数，左右方向键查看数值', displayMessage(labels[metric]))"
        @keydown.left.prevent="step(-1)"
        @keydown.right.prevent="step(1)"
        @keydown.esc="cursor = undefined"
        @blur="cursor = undefined"
        @pointermove="move"
        @pointerleave="cursor = undefined"
      >
        <div
          class="rule"
          v-for="n in [0, 25, 50, 75, 100]"
          :key="n"
          :style="{ bottom: n + '%' }"
        >
          <span>{{ tick(n) }}</span>
        </div>
        <svg viewBox="0 0 1000 100" preserveAspectRatio="none">
          <path
            v-for="s in plots"
            :key="'fill' + s.label"
            :d="s.area"
            :fill="s.color"
            opacity="0.08"
          />
          <path
            v-for="s in plots"
            :key="s.label"
            :d="s.path"
            :stroke="s.color"
            fill="none"
            stroke-width="2.2"
            stroke-linejoin="round"
            vector-effect="non-scaling-stroke"
          />
        </svg>
        <template v-for="s in plots" :key="s.label"
          ><i
            class="dot"
            v-for="p in s.dots"
            :key="p.x"
            :style="{
              left: p.x / 10 + '%',
              top: p.y + '%',
              background: s.color,
            }"
        /></template>
        <span class="emptyPlot" v-if="!plots.some((s) => s.path)">{{ !latest ? tr('这段时间没有记录，开始监控后会自动保存') : metric === "gpu" ? tr('暂未获得 GPU 读数，可先查看内存') : tr('等待有效采样') }}</span>
        <div
          class="marker"
          v-if="cursor != null"
          :style="{ left: cursor * 100 + '%' }"
        >
          <div class="tooltip" :class="{ flip: cursor > 0.5 }">
            {{ clock(atCursor) }}
            <div v-for="s in plots" :key="s.label">
              {{ displayMessage(s.label) }}　{{ displayMessage(nearest(s.items)) }}
            </div>
          </div>
        </div>
      </div>
      <div class="axis">
        <span v-for="t in [0, 0.25, 0.5, 0.75, 1]" :key="t">{{
          clock(now - span * (1 - t)).slice(0, span <= 240000 ? 8 : 5)
        }}</span>
      </div>
      <p v-if="error || history?.save_error" role="alert">
        {{ error ? tr('历史暂时无法刷新。') : tr('部分历史未能保存，请检查本机可用空间。') }}
      </p>
      <p v-else>{{ tr(' 仅在本机保留最近 24 小时的读数。曲线断开表示监控暂停或缺少采样。 ') }}</p>
    </section>
  </div>
</template>
<style scoped>
.overview {
  container-type: inline-size;
}
section {
  padding: 0 26px;
  margin-bottom: 12px;
  border-color: #e4e0ea;
}
.computer {
  padding-block: 12px 0;
}
.meters {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
  gap: 10px;
  margin-bottom: 12px;
}
.meters button {
  display: grid;
  text-align: left;
  gap: 2px;
  padding: 8px 12px;
  background: #f8f8fb;
  min-width: 0;
}
.meters button[aria-pressed="true"] {
  background: #f3efff;
  box-shadow: inset 0 0 0 1px #cab8f5;
}
.meters b {
  font:
    600 26px/1.3 "Segoe UI",
    sans-serif;
  color: #211a30;
}
.meters small {
  font-weight: 400;
  padding: 0;
}
.track {
  background: #e5e1ed;
  border-radius: 4px;
  overflow: hidden;
  height: 5px;
  margin: 4px 0;
}
.track div {
  height: 100%;
  background: #008177;
}
.server {
  padding-top: 10px;
  border-top: 1px solid #e8e4ef;
}
strong,
.remote {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.remote {
  margin: -4px 0 10px;
}
.remote button {
  font-size: 13px;
  padding: 5px 8px;
}
.remote small {
  margin-left: auto;
}
.quiet {
  color: #665e75;
  font-size: 13px;
}
.legend {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.legend p {
  margin: 0;
}
.legend .group {
  flex-shrink: 0;
}
.chart button {
  padding: 5px 8px;
}
.chart h2 {
  white-space: nowrap;
}
.tip {
  font-size: 14px;
  line-height: 1.6;
}
.line,
.group,
.key {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}
strong {
  font-size: 17px;
}
.status {
  font-size: 13px;
  color: #8f4b10;
}
.status.ok {
  color: #07745a;
}
small,
p,
.axis,
.key,
.rule {
  font-size: 13px;
  color: #665e75;
}
p {
  margin: 0 0 10px;
}
.chart {
  padding-top: 12px;
}
.line {
  justify-content: space-between;
  margin-bottom: 8px;
}
h2 {
  font-size: 19px;
  margin: 0;
}
.group {
  gap: 4px;
}
button {
  padding: 6px 12px;
  color: #5e566d;
  font-size: 14px;
}
button[aria-pressed="true"] {
  color: #6039bb;
  background: #eee9fc;
  font-weight: 600;
}
.key {
  margin-right: 12px;
  gap: 6px;
}
i {
  width: 8px;
  height: 8px;
  border-radius: 50%;
}
.plot {
  position: relative;
  height: clamp(128px, calc(100vh - 596px), 250px);
  margin: 16px 12px 0 64px;
  cursor: crosshair;
}
.plot svg,
.emptyPlot {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  overflow: visible;
}
.emptyPlot {
  display: grid;
  place-items: center;
  color: #685d76;
}
.rule {
  position: absolute;
  width: 100%;
  border-top: 1px solid #ebe8f1;
}
.rule span {
  white-space: nowrap;
  position: absolute;
  right: calc(100% + 9px);
  transform: translateY(-50%);
}
.dot {
  position: absolute;
  transform: translate(-50%, -50%);
}
.axis {
  margin: 8px 0 10px 44px;
  display: flex;
  justify-content: space-between;
}
.marker {
  position: absolute;
  top: 0;
  bottom: 0;
  border-left: 1px dashed #81778e;
  pointer-events: none;
}
.tooltip {
  position: absolute;
  left: 8px;
  top: 8px;
  padding: 8px 12px;
  background: #282036;
  color: white;
  white-space: nowrap;
  font-size: 13px;
  border-radius: 8px;
}
.flip {
  left: auto;
  right: 8px;
}
@container (max-width:680px) {
  section {
    padding-inline: 16px;
  }
  .meters {
    grid-template-columns: repeat(2, 1fr);
  }
  .meters b {
    font-size: 22px;
  }
  .axis span:nth-child(even) {
    display: none;
  }
  button {
    padding: 6px 8px;
  }
  .group {
    gap: 2px;
  }
}
</style>
