<script setup lang="ts">
import { computed, ref, watch } from "vue";
type Target = { device: string; source: string; generation: number };
const states = {
  running: "运行中",
  stopped: "已停止",
  starting: "启动中",
  stopping: "停止中",
  paused: "已暂停",
  unknown: "未知",
};
type Item = { name: string; state: keyof typeof states };
export type ServiceSnapshot = Target & {
  at_ms: number;
  ttl_ms: number;
  items: Item[];
  listeners?: { port: number; listening: boolean | null }[];
};
const props = defineProps<{
  target: Target | null;
  snapshot?: ServiceSnapshot | null;
  now: number;
  stale?: boolean;
  offline?: boolean;
}>();
const latest = ref<ServiceSnapshot>();
const filter = ref("");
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
  latest.value = undefined;
  filter.value = "";
});
watch(
  [identity, () => props.snapshot, () => props.offline],
  () => {
    const s = props.snapshot,
      t = props.target;
    if (!t || !s) {
      latest.value = undefined;
      return;
    }
    if (
      props.offline ||
      s.device !== t.device ||
      s.generation !== t.generation ||
      s.source !== t.source ||
      !Number.isSafeInteger(s.at_ms) ||
      s.at_ms > props.now ||
      s.ttl_ms <= 0 ||
      !Number.isFinite(s.ttl_ms) ||
      (latest.value && s.at_ms <= latest.value.at_ms)
    )
      return;
    latest.value = s;
  },
  { immediate: true },
);
const unavailable = computed(() =>
  !props.target
    ? "未授权"
    : props.offline
      ? "已离线"
      : !latest.value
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
        names.get(s.name)?.includes(filter.value),
    ) ?? [],
);
</script>
<template>
  <section class="services">
    <div class="tools">
      <h2>服务状态</h2>
      <input
        type="search"
        v-model.trim="filter"
        aria-label="筛选服务"
        placeholder="筛选服务"
      />
    </div>
    <p class="meta">
      {{ target?.source ?? "无数据源" }} ·
      {{
        latest
          ? new Date(latest.at_ms).toLocaleTimeString("zh-CN", {
              hour12: false,
            })
          : "暂无读数"
      }}
      · {{ unavailable || "运行状态不代表服务健康" }}
    </p>
    <ul v-if="entries.length">
      <li v-for="s of entries" :key="s.name">
        <div>
          {{ names.get(s.name) ?? s.name }}
          <span v-if="names.has(s.name)">{{ s.name }}</span>
        </div>
        <span :class="{ running: !unavailable && s.state === 'running' }">{{
          unavailable || states[s.state] || "未知"
        }}</span>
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
