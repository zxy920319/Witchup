<script setup lang="ts">
import { ref, onMounted, onUnmounted, computed } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { Activity, Square } from "@lucide/vue";
import {
  type Reading,
  type Metric,
  trend,
  labels,
  activeRequests,
  sampleValue,
} from "./monitor";
import { useInventory } from "./inventory";
const inventory = useInventory();
const metric = defineModel<Metric>("metric", { default: "cpu" });
const limit = defineModel<number>("limit", { default: 30 });
defineEmits<{ vault: [] }>();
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
const visibleRows = computed(() => rows.value.slice(0, limit.value));
const chart = computed(() => trend(visibleRows.value, metric.value));
const display = (n: number | null) =>
  n === null
    ? "未知"
    : metric.value === "processes"
      ? String(n)
      : n.toFixed(1) + "%";

const rows = ref<Reading[]>([]);
const latest = computed(() => rows.value[0]);
const enabled = ref(false),
  message = ref(""),
  stale = ref(false);
let version = 0,
  generation: number | undefined,
  timer = 0,
  expiry = 0;
function release(g: number) {
  void invoke("stop_local", { generation: g }).catch(() => {
    message.value = "无法确认停止，请关闭窗口。";
  });
}
function stop() {
  ++version;
  enabled.value = false;
  rows.value = [];
  showTasks.value = false;
  stale.value = false;
  clearTimeout(timer);
  clearTimeout(expiry);
  if (generation !== undefined) release(generation);
  generation = undefined;
}
async function read(token: number, g: number) {
  try {
    const sample = await invoke<Reading | null>("read_local", {
      generation: g,
    });
    if (token !== version) return;
    if (!sample || sample.device !== "local" || sample.source !== "Win32") {
      stop();
      return;
    }
    const left = sample.at_ms + sample.ttl_ms - Date.now();
    if (
      left > 0 &&
      left <= sample.ttl_ms + 1000 &&
      (!latest.value || sample.at_ms > latest.value.at_ms)
    ) {
      clearTimeout(expiry);
      stale.value = false;
      rows.value = [sample, ...rows.value].slice(0, 30);
      expiry = window.setTimeout(() => {
        if (token === version) stale.value = true;
      }, left);
    }
    timer = window.setTimeout(() => read(token, g), 2000);
  } catch {
    if (token === version) {
      stop();
      message.value = "采样中断，请重新开启。";
    }
  }
}
async function start() {
  if (enabled.value || document.hidden) return;
  message.value = "";
  enabled.value = true;
  const token = ++version;
  try {
    const g = await invoke<number | null>("start_local");
    if (token !== version) {
      if (g != null) release(g);
      return;
    }
    if (g == null) {
      stop();
      message.value = "窗口不可见，未开始采样。";
      return;
    }
    generation = g;
    await read(token, g);
  } catch {
    if (token === version) {
      stop();
      message.value = "本机计数器暂不可用。";
    }
  }
}
function visibility() {
  if (document.hidden) stop();
}
onMounted(() => document.addEventListener("visibilitychange", visibility));
onUnmounted(() => {
  document.removeEventListener("visibilitychange", visibility);
  stop();
});
const percent = (n: number | null) =>
  n === null ? "未知" : n.toFixed(1) + "%";
const memory = (r: Reading) =>
  sampleValue(r, "memory") === null ||
  r.total_bytes === null ||
  r.available_bytes === null
    ? "未知"
    : ((r.total_bytes - r.available_bytes) / 1073741824).toFixed(1) + " GiB";
const time = (n: number) =>
  new Date(n).toLocaleTimeString("zh-CN", { hour12: false });
</script>
<template>
  <main>
    <header>
      <div>
        <h1>本机监控</h1>
        <span>Windows · 只读系统计数 · 每 2 秒更新</span>
      </div>
      <button class="outline" v-if="enabled" @click="stop">
        <Square />停止并清空
      </button>
      <button class="primary" data-start-monitor v-else @click="start">
        <Activity />开启本次监控
      </button>
    </header>
    <div role="alert" v-if="message" class="alert">{{ message }}</div>
    <template v-if="latest">
      <div class="stats">
        <div>
          <span>CPU 使用率</span
          ><strong>{{
            stale ? "已过期" : percent(sampleValue(latest, "cpu"))
          }}</strong>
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
        来源 {{ latest.source }} · 最近采样 {{ time(latest.at_ms) }} ·
        外部任务活动未知
      </p>
      <section class="trend">
        <div class="tools">
          <nav aria-label="监控指标">
            <button
              v-for="(label, key) in labels"
              :key="key"
              :data-metric="key"
              :aria-pressed="metric === key"
              @click="metric = key"
            >
              {{ label }}
            </button>
          </nav>
          <label
            >最近<select data-sample-limit v-model.number="limit">
              <option :value="10">10 条</option>
              <option :value="30">30 条</option>
            </select></label
          >
        </div>
        <div class="summary">
          <b>{{ labels[metric] }}</b>
          <span>中位数 {{ display(chart.median) }}</span
          ><span>峰值 {{ display(chart.peak) }}</span>
          <span>{{ chart.size }} / {{ visibleRows.length }} 条有效</span>
        </div>
        <svg
          viewBox="0 0 600 124"
          role="img"
          :aria-label="labels[metric] + '变化，缺失处留空'"
        >
          <path
            d="M8 9H592 M8 60H592 M8 111H592"
            stroke="#ded9e9"
            stroke-dasharray="3 4"
          />
          <path
            :d="chart.path"
            fill="none"
            stroke="#6142b8"
            stroke-width="2.2"
          />
          <circle
            v-for="point of chart.points"
            :key="point.time"
            :cx="point.x"
            :cy="point.y"
            r="3.3"
            fill="#6142b8"
          >
            <title>{{ time(point.time) }} · {{ display(point.value) }}</title>
          </circle>
        </svg>
        <div class="summary axis">
          <span>{{
            time(visibleRows[visibleRows.length - 1].at_ms)
          }}</span><span>0 – {{ display(chart.max) }} · 缺失处留空</span
          ><span>{{ time(latest.at_ms) }}</span>
        </div>
        <p class="hint" v-if="stale">数据已过期，只显示历史记录。</p>
        <p class="hint" v-else-if="metric === 'processes'">
          系统进程数只反映当前进程总量，无法据此判断任务数、服务健康或模型是否在推理。
        </p>
        <p class="hint" v-else-if="chart.latest === null">
          本次没有有效读数，等待新的系统计数。
        </p>
        <p class="hint warn" v-else-if="chart.high">
          最近 3 次连续采样均达到 90%，请留意持续高负载。
        </p>
        <p class="hint" v-else>
          本地提示条件为连续 3 次采样达到 90%。时间中断或未知值会重新计数。
        </p>
        <div class="tools">
          <label
            ><input
              data-active-requests
              type="checkbox"
              v-model="showTasks"
            />查看本桌面已报告的任务进度</label
          >
          <button class="outline" data-monitor-vault @click="$emit('vault')">
            返回文件盘点
          </button>
        </div>
        <p v-if="showTasks && !progress" class="hint">任务进度未知或已过期。</p>
        <p class="hint" v-if="progress">
          本机受托请求 · 执行中 {{ progress.running }} · 等待
          {{ progress.waiting }} · 待核对
          {{ progress.uncertain }}。按请求去重，与系统进程数分开统计。
        </p>
      </section>
      <section>
        <div class="tools">
          <h2>本次采样</h2>
          <span>离开或隐藏窗口时清空</span>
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
              <td>{{ percent(sampleValue(r, "cpu")) }}</td>
              <td>{{ memory(r) }}</td>
              <td>{{ r.process_count ?? "未知" }}</td>
            </tr>
          </tbody>
        </table>
      </section>
    </template>
    <section v-else class="empty">
      <Activity />
      <h2>{{ enabled ? "正在读取本机计数" : "尚未开启监控" }}</h2>
      <span>仅采集 CPU、物理内存与进程总数，不读取会话。</span>
      <span>离开此页或隐藏窗口时停止采样并清空记录。</span>
    </section>
  </main>
</template>
<style scoped>
.trend {
  margin-bottom: 16px;
}
.trend nav,
.summary {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  align-items: center;
}
.trend .tools {
  flex-wrap: wrap;
  gap: 12px;
}
.summary,
.hint {
  margin: 0 22px;
  color: #625a73;
  font-size: 14px;
}
.summary b {
  color: #211a30;
}
.axis {
  justify-content: space-between;
  font-variant-numeric: tabular-nums;
}
.hint {
  margin-block: 12px;
}
.warn {
  color: #854619;
  background: #fff0df;
  padding: 10px 12px;
  border-radius: 8px;
}
select {
  font: inherit;
  border: 1px solid #ded9e9;
  background: white;
  color: inherit;
  padding: 5px;
  border-radius: 6px;
}
.trend svg {
  display: block;
  height: auto;
  width: calc(100% - 44px);
  margin: 8px 22px;
}
</style>
