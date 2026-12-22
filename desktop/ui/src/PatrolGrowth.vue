<script setup lang="ts">
import { computed } from "vue";
import ScanChanges from "./ScanChanges.vue";
import type { Scan } from "./inventory";
const props = defineProps<{
  alert: {
    scan: number;
    previous: number;
    elapsed: number;
    bytes: number;
    level: number;
  };
  history: Scan[];
  size: (bytes: number) => string;
}>();
const record = computed(() =>
  props.history.find((s) => s.id === props.alert.scan),
);
const duration = computed(() => {
  const seconds = props.alert.elapsed;
  const minutes = Math.floor(seconds / 60);
  if (!minutes) return "不到 1 分钟";
  const hours = Math.floor(minutes / 60);
  return [hours && hours + " 小时", minutes % 60 && (minutes % 60) + " 分钟"]
    .filter(Boolean)
    .join(" ");
});
</script>
<template>
  <section class="notice patrol-growth">
    <strong role="alert"
      >{{ ["", "值得关注", "明显增长", "严重增长"][alert.level] }} ·
      {{ duration }}内增加 {{ size(alert.bytes) }}</strong
    >
    <p>扫描 #{{ alert.previous }} 至 #{{ alert.scan }} · 按文件逻辑大小计算</p>
    <ScanChanges
      v-if="record?.available && record.change"
      :key="record.id"
      :scan="record"
      :label="record.ranges?.join('、') || '巡检目录'"
      :size="size"
    />
    <p v-else>本次对比明细暂不可用，请查看扫描历史。</p>
  </section>
</template>
<style scoped>
.patrol-growth {
  display: block;
  overflow-wrap: anywhere;
}
.patrol-growth p {
  margin: 6px 0;
}
</style>
