<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed, ref, watch } from "vue";
import { subscriptionGuard } from "./subscription";

// Presentation only. The caller must supply an authorized target and observations.
type Target = {
  device: string;
  source: string;
  model: string;
  generation: number;
};
type Signal = { value: boolean | null; at_ms: number; ttl_ms: number };
export type ModelReading = Target & {
  health?: Signal;
  resident?: Signal;
  inference?: Signal;
};
const props = defineProps<{
  target?: Target;
  reading?: ModelReading;
  now: number;
  connection: "unconfigured" | "denied" | "offline" | "connected";
  stale?: boolean;
}>();
const messages = {
  unconfigured: "未连接模型服务",
  denied: "未获模型状态读取权限",
  offline: "模型服务连接已断开",
  connected: "",
};
const signals = [
  ["health", "服务健康", "正常", "异常"],
  ["resident", "模型驻留", "已驻留", "未驻留"],
  ["inference", "推理活动", "推理中", "无推理"],
] as const;
const identity = computed(() => {
  const t = props.target;
  return t && JSON.stringify([t.device, t.source, t.model, t.generation]);
});
const disconnected = ref(false);
const accepts = subscriptionGuard();
const allowed = computed(
  () => props.connection === "connected" && !disconnected.value && props.target,
);
const sample = ref<Partial<Record<(typeof signals)[number][0], Signal>>>({});
watch(
  [identity, () => props.connection, () => props.reading],
  ([id, connection], [previous]) => {
    if (id !== previous) {
      sample.value = {};
    }
    disconnected.value = !accepts(props.target, connection === "connected");
    if (disconnected.value) {
      sample.value = {};
      return;
    }
    const t = allowed.value,
      r = props.reading;
    const matched =
      t &&
      r &&
      t.device === r.device &&
      t.source === r.source &&
      t.model === r.model &&
      t.generation === r.generation;
    if (!matched) return;
    for (const [key] of signals) {
      const s = r[key];
      // Signals arrive independently. A newer explicit null clears one value.
      if (
        !s ||
        !Number.isSafeInteger(s.at_ms) ||
        s.at_ms < 0 ||
        s.at_ms > 8640000000000000 ||
        !Number.isSafeInteger(props.now) ||
        s.at_ms > props.now ||
        !Number.isSafeInteger(s.ttl_ms) ||
        s.ttl_ms <= 0 ||
        s.at_ms <= (sample.value[key]?.at_ms ?? -1)
      )
        continue;
      sample.value[key] = { ...s };
    }
  },
  { immediate: true, deep: true },
);
const rows = computed(() => {
  return signals.map(([key, title, yes, no]) => {
    const s = sample.value[key];
    if (
      !s ||
      !allowed.value ||
      !Number.isSafeInteger(props.now) ||
      props.now < s.at_ms
    )
      return { title, value: "未知" };
    const expired = props.stale || props.now - s.at_ms >= s.ttl_ms;
    return {
      title,
      value: expired
        ? "已过期"
        : s.value === true
          ? yes
          : s.value === false
            ? no
            : "未知",
      time: new Date(s.at_ms).toLocaleTimeString(language(), { hour12: false }),
    };
  });
});
</script>
<template>
  <div class="model-status">
    <span v-if="allowed"
      >{{ allowed.device }} · {{ allowed.source }} · {{ allowed.model }}</span
    >
    <span v-else>{{ displayMessage(messages[connection]) || tr('无已授权目标') }}</span>
    <dl>
      <div v-for="row in rows" :key="row.title">
        <dt>{{ displayMessage(row.title) }}</dt>
        <dd>
          {{ row.value }} <time v-if="row.time">{{ row.time }}</time>
        </dd>
      </div>
    </dl>
  </div>
</template>
<style scoped>
.model-status {
  font-size: 13px;
  overflow-wrap: anywhere;
}
dl {
  display: flex;
  flex-wrap: wrap;
  gap: 8px 22px;
  margin: 10px 0 0;
}
dt,
time {
  color: #655c72;
}
dd {
  margin: 0;
  font-weight: 600;
}
time {
  font-weight: 400;
  font-variant-numeric: tabular-nums;
}
</style>
