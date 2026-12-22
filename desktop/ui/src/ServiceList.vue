<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { subscriptionGuard } from "./subscription";
type Target = { device: string; source: string; generation: number };
const states = {
  running: "运行中",
  stopped: "已停止",
  starting: "启动中",
  stopping: "停止中",
  paused: "已暂停",
  unknown: "未知",
};
type Item = { name: string; error?: number | null; state: keyof typeof states };
export type ServiceSnapshot = Target & {
  at_ms: number;
  ttl_ms: number;
  items: Item[];
  listeners?: { port: number; listening: boolean | null }[];
};
const props = defineProps<{
  status?: string;
  sequence?: number;
  target: Target | null;
  snapshot?: ServiceSnapshot | null;
  history?: (ServiceSnapshot | null | undefined)[];
  now: number;
  stale?: boolean;
  offline?: boolean;
}>();
const latest = ref<ServiceSnapshot>();
const filter = ref("");
const selected = ref("");
const disconnected = ref(false);
const accepts = subscriptionGuard();
// A missing poll clears the display, not the last observed timestamp.
const clearedThrough = ref(-1);
function matches(s: ServiceSnapshot) {
  const t = props.target;
  return (
    !!t &&
    s.device === t.device &&
    s.source === t.source &&
    s.generation === t.generation &&
    Number.isSafeInteger(s.at_ms) &&
    s.at_ms >= 0 &&
    s.at_ms > clearedThrough.value &&
    Number.isSafeInteger(props.now) &&
    s.at_ms <= 8640000000000000 &&
    s.at_ms <= props.now &&
    Number.isSafeInteger(s.ttl_ms) &&
    s.ttl_ms > 0
  );
}
const timeline = computed(() => {
  const current = latest.value;
  if (disconnected.value || !current || !selected.value || !matches(current))
    return [];
  const unique = new Map<number, string>();
  for (const sample of [current, ...(props.history ?? [])]) {
    if (
      !sample ||
      !matches(sample) ||
      sample.at_ms > current.at_ms ||
      unique.has(sample.at_ms)
    )
      continue;
    const entry = sample.items.find((item) => item.name === selected.value);
    unique.set(
      sample.at_ms,
      entry ? (states[entry.state] ?? "未知") : "无读数",
    );
  }
  return [...unique].sort(([a], [b]) => b - a).slice(0, 30);
});
const names = new Map([
  ["EventLog", "Windows 事件日志"],
  ["WSearch", "Windows 搜索"],
  ["wuauserv", "Windows 更新"],
]);
const identity = computed(() =>
  props.target
    ? JSON.stringify([
        props.target.device,
        props.target.source,
        props.target.generation,
      ])
    : "",
);
watch(identity, () => {
  clearedThrough.value = -1;
  selected.value = "";
  latest.value = undefined;
  filter.value = "";
});
watch(
  [identity, () => props.snapshot, () => props.offline],
  () => {
    const s = props.snapshot,
      t = props.target;
    disconnected.value = !accepts(t, !props.offline);
    if (!t || !s || disconnected.value) {
      if (latest.value) clearedThrough.value = latest.value.at_ms;
      selected.value = "";
      latest.value = undefined;
      return;
    }
    if (!matches(s) || (latest.value && s.at_ms <= latest.value.at_ms)) return;
    latest.value = s;
  },
  { immediate: true },
);
const unavailable = computed(() =>
  !props.target
    ? "未授权"
    : props.offline
      ? "已离线"
      : disconnected.value || !latest.value
        ? "未知"
        : props.stale ||
            props.now - latest.value.at_ms >= latest.value.ttl_ms ||
            props.now < latest.value.at_ms
          ? "已过期"
          : "",
);
const entries = computed(
  () =>
    latest.value?.items.filter(
      (s) =>
        !filter.value ||
        s.name.toLowerCase().includes(filter.value.toLowerCase()) ||
        (props.target?.source === "Windows SCM" &&
          names.get(s.name)?.includes(filter.value)),
    ) ?? [],
);
const sending = ref(false);
const requested = ref(0);
const failed = ref(false);
watch(
  () => props.sequence,
  () => {
    failed.value = false;
  },
);
const refreshing = computed(
  () =>
    sending.value ||
    (props.sequence ?? 0) < requested.value ||
    props.status === "pending",
);
async function refresh() {
  if (!props.target || refreshing.value) return;
  sending.value = true;
  failed.value = false;
  try {
    const id = await invoke<number | null>("refresh_services", {
      generation: props.target.generation,
    });
    if (!id) throw Error();
    requested.value = id;
  } catch {
    failed.value = true;
  } finally {
    sending.value = false;
  }
}
const feedback = computed(() => {
  if (refreshing.value) return "正在核对本机服务与端口…";
  if (failed.value) return "刷新请求失败，原因未知。请点击刷新重试。";
  switch (props.status) {
    case "timeout":
      return "查询超时，将自动重试。也可点击刷新。";
    case "busy":
      return "之前的查询仍未返回，将自动重试。也可稍后点击刷新。";
    case "spawn_failed":
      return "无法启动查询线程，将自动重试。也可点击刷新。";
    case "failed":
      return "未收到查询结果，原因未知。请点击刷新重试。";
    case "complete":
      if (latest.value?.items.some((s) => s.error))
        return "部分服务读取失败，请核对下方原因后点击刷新。";

      if (
        latest.value?.items.some((s) => s.state === "unknown") ||
        latest.value?.listeners?.some((l) => l.listening == null)
      )
        return "部分状态未知，无法确认原因。请点击刷新重试。";
      return unavailable.value ? "" : "核对完成";
    default:
      return "";
  }
});
</script>
<template>
  <section class="services">
    <div class="tools">
      <h2>服务状态</h2>
      <button
        v-if="target?.device === 'local' && target.source === 'Windows SCM'"
        type="button"
        class="outline"
        data-refresh-services
        :disabled="refreshing || disconnected"
        @click="refresh"
      >
        {{ refreshing ? "刷新中…" : "刷新服务与端口" }}
      </button>
      <input
        type="search"
        v-model.trim="filter"
        aria-label="筛选服务"
        placeholder="筛选服务"
      />
    </div>
    <p v-if="feedback" role="status" class="meta">{{ feedback }}</p>
    <p class="meta">
      {{ target?.source ?? "无数据源" }} ·
      {{
        latest
          ? "上次核对 " +
            new Date(latest.at_ms).toLocaleTimeString("zh-CN", {
              hour12: false,
            })
          : "暂无读数"
      }}
      · {{ unavailable || "运行状态不代表服务健康" }}
    </p>
    <ul v-if="entries.length">
      <li v-for="s of entries" :key="s.name" class="service">
        <button
          type="button"
          class="detail"
          :aria-expanded="selected === s.name"
          :disabled="disconnected"
          @click="selected = selected === s.name ? '' : s.name"
        >
          {{
            target?.source === "Windows SCM"
              ? (names.get(s.name) ?? s.name)
              : s.name
          }}
          <span v-if="target?.source === 'Windows SCM' && names.has(s.name)">{{
            s.name
          }}</span>
          <span>{{ selected === s.name ? "收起" : "查看历史" }}</span>
        </button>
        <span :class="{ running: !unavailable && s.state === 'running' }"
          >{{ unavailable || states[s.state] || "未知"
          }}<template v-if="!unavailable && s.error">
            ·
            {{
              s.error === 5
                ? "访问被拒绝"
                : s.error === 1060
                  ? "未安装该服务"
                  : "原因未知，Windows 错误 " + s.error
            }}</template
          ></span
        >
        <div v-if="selected === s.name" class="timeline">
          <strong
            >{{ target?.device === "local" ? "本机" : target?.device }} ·
            {{ target?.source }} · {{ s.name }}</strong
          >
          <p>本次监控的历史读数，按采样时间去重。应用健康未核实。</p>
          <ol aria-label="服务历史读数">
            <li v-for="[at, label] in timeline" :key="at">
              <time :datetime="new Date(at).toISOString()">{{
                new Date(at).toLocaleTimeString("zh-CN", { hour12: false })
              }}</time>
              <span>{{ label }}</span>
            </li>
          </ol>
        </div>
      </li>
    </ul>
    <p v-else-if="latest" class="meta">没有匹配的服务</p>
    <template
      v-if="
        target?.device === 'local' &&
        target.source === 'Windows SCM' &&
        latest?.listeners
      "
    >
      <div class="tools">
        <h2>本机 TCP 监听</h2>
        <span>Windows IP Helper</span>
      </div>
      <p class="meta">
        仅查看默认端口。应用身份、服务健康、模型驻留和推理活动均未核实。
      </p>
      <ul>
        <li v-for="item in latest.listeners" :key="item.port">
          <div>
            TCP {{ item.port
            }}<span>{{
              item.port === 11434
                ? "Ollama 默认端口"
                : item.port === 8188
                  ? "ComfyUI 默认端口"
                  : ""
            }}</span>
          </div>
          <span>{{
            unavailable ||
            (item.listening == null
              ? "未知"
              : item.listening
                ? "有监听"
                : "未监听")
          }}</span>
        </li>
      </ul>
    </template>
  </section>
</template>
<style scoped>
.services {
  margin-bottom: 16px;
}
.service {
  flex-wrap: wrap;
  align-items: center;
}
.detail {
  background: transparent;
  color: #392859;
  padding: 4px 0;
  font: inherit;
  flex-wrap: wrap;
}
.detail span:last-child {
  color: #6142b8;
  font-size: 13px;
}
.timeline {
  flex-basis: 100%;
  margin-top: 10px;
  padding: 12px;
  background: #faf9fc;
  border-radius: 8px;
  font-size: 13px;
  overflow-wrap: anywhere;
}
.timeline ol {
  margin: 0;
  padding: 0;
  max-height: 180px;
  overflow: auto;
}
.timeline li {
  padding: 6px 0;
  font-variant-numeric: tabular-nums;
}
.tools {
  padding-bottom: 0;
}
input {
  padding: 7px 10px;
  border: 1px solid #ded9e9;
  border-radius: 8px;
  width: 160px;
}
ul {
  list-style: none;
  padding: 0;
  margin: 0;
}
li {
  display: flex;
  justify-content: space-between;
  border-top: 1px solid #eeeaf5;
  padding: 11px 22px;
}
li span {
  margin-left: 8px;
}
.running {
  color: #246448;
  font-weight: 600;
}
</style>
