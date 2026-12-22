<script setup lang="ts">
import { computed, ref, shallowRef, onMounted, onUnmounted, watch } from "vue";
import { Monitor, Server } from "@lucide/vue";
import { invoke } from "@tauri-apps/api/core";
type Metric = "cpu" | "memory" | "disk" | "gpu";
type Point = { at: number; uptime?: number | null } & Record<
  Metric,
  number | null
>;
type Timeline = {
  local: Point[];
  hub: Point[];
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
  performance?: { at_ms: number; busiest_gpu_percent?: number | null } | null;
};
const props = defineProps<{
  latest: Reading;
  stale: boolean;
  visible?: boolean;
  host: boolean;
  gpu: boolean;
}>();
const history = shallowRef<Timeline>(),
  now = ref(Date.now()),
  error = ref(false);
const metric = ref<Metric>("cpu"),
  hours = ref(1);
const labels: Record<Metric, string> = {
  cpu: "CPU",
  memory: "内存",
  disk: "系统盘",
  gpu: "GPU",
};
const keys = Object.keys(labels) as Metric[];
const clock = (at: number) =>
  new Date(at).toLocaleTimeString("zh-CN", { hour12: false });
const percent = (n?: number | null) =>
  n == null || !Number.isFinite(n) || n < 0 || n > 100
    ? "—"
    : Math.round(n) + "%";
const age = (at: number) => now.value - at;
const used = (total?: number | null, free?: number | null) =>
  total && total > 0 && free != null && free >= 0 && free <= total
    ? 100 * (1 - free / total)
    : null;
const pc = computed<Point>(() => {
  const r = props.latest,
    v = r.volume,
    p = r.performance;
  return {
    at: r.at_ms,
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
  if (h.state === "denied") return "订阅被拒绝";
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
  if (!props.host)
    return "当前仅监控本机。下次开启时可勾选 MQTT，查看 Hub 所在主机。";
  if (status.value === "订阅被拒绝")
    return "请检查 MQTT 账号、密码和状态主题的读取权限。";
  if (status.value === "未收到采样")
    return "请核对主题和主机采集器。MQTT 连接成功后仍需等待新消息。";
  if (status.value === "数据无效或过期")
    return "请核对采样时间、设备时钟和 Smart Home 消息格式。";
  return "MQTT 仅反映服务器资源，Hub 应用可用性需单独确认。";
});
function uptime(sec?: number | null) {
  if (sec == null) return "—";
  return sec >= 86400
    ? Math.floor(sec / 86400) + " 天"
    : sec >= 3600
      ? Math.floor(sec / 3600) + " 小时"
      : Math.floor(sec / 60) + " 分钟";
}
const rows = computed(() => [
  {
    name: "Hub 主机",
    icon: Server,
    status: status.value,
    ok: status.value === "资源正常",
    at: remote.value?.at,
    data: healthySample.value ? remote.value : null,
    hub: true,
  },
  {
    name: "本机",
    icon: Monitor,
    status: props.stale ? "已过期" : "正在采样",
    ok: !props.stale,
    at: pc.value.at,
    data: props.stale ? null : pc.value,
    hub: false,
  },
]);
let alive = true,
  busy = false,
  timer = 0,
  lastSync = 0;
async function sync() {
  if (document.hidden || props.visible === false) return;
  now.value = Date.now();
  if (busy || now.value - lastSync < 4000) return;
  busy = true;
  lastSync = now.value;
  try {
    const h = await invoke<Timeline | null>("system_timeline", {
      generation: props.latest.generation,
      localAfter: history.value?.local.at(-1)?.at ?? 0,
      hubAfter: history.value?.hub.at(-1)?.at ?? 0,
    });
    if (!alive) return;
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
    history.value = {
      ...h,
      local: merge(history.value?.local, h.local),
      hub: h.state === "denied" ? [] : merge(history.value?.hub, h.hub),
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
onMounted(() => {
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
  const sets = [
    { label: "本机", color: "#008177", items: list(h?.local ?? [], pc.value) },
  ];
  if (props.host && metric.value !== "gpu")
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
const plots = computed(() =>
  series.value.map((s) => {
    let path = "",
      prior = 0;
    const dots: { x: number; y: number }[] = [];
    for (const p of s.items) {
      const v = p[metric.value];
      if (v == null) {
        prior = 0;
        continue;
      }
      const y = 100 - v;
      const px = x(p.at);
      const gap = !prior || p.at - prior > 45000;
      if (gap || p === s.items.at(-1)) dots.push({ x: px, y });
      path += (gap ? "M" : "L") + px.toFixed(2) + " " + y.toFixed(2) + " ";
      prior = p.at;
    }
    return { ...s, path, dots };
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
  return percent(value);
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
    <section>
      <div class="host" v-for="r in rows" :key="r.name">
        <div class="nameplate">
          <component :is="r.icon" :size="27" />
          <div>
            <strong>{{ r.name }}</strong>
            <div :class="['status', { ok: r.ok }]" role="status">
              {{ r.status }}
            </div>
            <small v-if="r.at">采样 {{ clock(r.at) }}</small>
          </div>
        </div>
        <div class="cell" v-for="key in keys" :key="key">
          <small>{{
            key === "gpu" && r.hub ? "连续运行" : labels[key]
          }}</small><b>{{
            key === "gpu" && r.hub
              ? uptime(r.data?.uptime)
              : percent(r.data?.[key])
          }}</b>
        </div>
      </div>
      <p>{{ hint }}</p>
    </section>
    <section class="chart">
      <div class="line">
        <h2>历史趋势</h2>
        <div class="group" aria-label="指标">
          <button
            v-for="k in keys.filter((k) => k !== 'gpu' || gpu)"
            :key="k"
            :aria-pressed="metric === k"
            @click="metric = k"
          >
            {{ labels[k] }}
          </button>
        </div>
      </div>
      <div class="line">
        <div class="group">
          <span class="key" v-for="s in plots" :key="s.label"
            ><i :style="{ background: s.color }" />{{ s.label }}</span
          >
        </div>
        <div class="group">
          <button
            v-for="n in [1, 6, 24]"
            :key="n"
            :aria-pressed="n === hours"
            @click="hours = n"
          >
            {{ n }} 小时
          </button>
        </div>
      </div>
      <div
        class="plot"
        tabindex="0"
        role="img"
        :aria-label="labels[metric] + ' 使用率历史，左右方向键查看数值'"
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
          <span>{{ n }}%</span>
        </div>
        <svg viewBox="0 0 1000 100" preserveAspectRatio="none">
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
        <span class="emptyPlot" v-if="!plots.some((s) => s.path)">{{
          metric === "gpu" ? "暂无 GPU 读数" : "等待有效采样"
        }}</span>
        <div
          class="marker"
          v-if="cursor != null"
          :style="{ left: cursor * 100 + '%' }"
        >
          <div class="tooltip" :class="{ flip: cursor > 0.5 }">
            {{ clock(atCursor) }}
            <div v-for="s in plots" :key="s.label">
              {{ s.label }}　{{ nearest(s.items) }}
            </div>
          </div>
        </div>
      </div>
      <div class="axis">
        <span v-for="t in [0, 0.25, 0.5, 0.75, 1]" :key="t">{{
          clock(now - span * (1 - t)).slice(0, span <= 240000 ? 8 : 5)
        }}</span>
      </div>
      <p>
        {{
          error
            ? "趋势暂时无法刷新。"
            : metric === "gpu"
              ? "本机 GPU 最忙引擎。"
              : metric === "disk"
                ? "系统盘已用空间占比。"
                : ""
        }}仅显示本次监控已有的采样，缺失处留空。
      </p>
    </section>
  </div>
</template>
<style scoped>
.overview {
  container-type: inline-size;
}
section {
  padding: 0 26px;
  margin-bottom: 16px;
  border-color: #e4e0ea;
}
.host {
  display: grid;
  grid-template-columns: 1.55fr repeat(4, 1fr);
  align-items: center;
  gap: 12px;
  padding: 17px 0;
}
.host + .host {
  border-top: 1px solid #ece9f1;
}
.nameplate,
.line,
.group,
.key {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}
.nameplate {
  flex-wrap: nowrap;
}
.nameplate svg {
  color: #665398;
  flex: none;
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
.cell b {
  font:
    600 24px/1.35 "Segoe UI",
    "Microsoft YaHei",
    sans-serif;
}
.cell small {
  display: block;
}
p {
  margin: 0 0 16px;
}
.chart {
  padding-top: 20px;
}
.line {
  justify-content: space-between;
  margin-bottom: 12px;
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
  height: clamp(155px, 24vh, 240px);
  margin: 24px 12px 0 48px;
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
  margin: 12px 0 14px 28px;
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
  .host {
    grid-template-columns: repeat(4, 1fr);
  }
  .nameplate {
    grid-column: 1/-1;
  }
  .nameplate div {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  .cell b {
    font-size: 19px;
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
