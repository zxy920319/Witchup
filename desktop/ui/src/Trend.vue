<script setup lang="ts">
import { tr, language } from "./messages";
import { computed } from "vue";
const props = defineProps<{
  points: { at: number; value: number | null }[];
  percent: boolean;
}>();
const chart = computed(() => {
  const first = props.points[0]?.at ?? 0;
  const last = props.points.at(-1)?.at ?? first;
  const max = props.percent
    ? 100
    : Math.max(1024, ...props.points.map((p) => p.value ?? 0));
  const dots: { x: number; y: number }[] = [];
  let line = "",
    prior: number | undefined;
  for (const { at, value } of props.points) {
    if (value === null || !Number.isFinite(value)) {
      prior = undefined;
      continue;
    }
    const x = 4 + (592 * (at - first)) / Math.max(1, last - first),
      y = 106 - (100 * value) / max;
    line +=
      (prior === undefined || at - prior > 15000 ? "M" : "L") +
      x +
      " " +
      y +
      " ";
    prior = at;
    dots.push({ x, y });
  }
  return { first, last, max, dots, line };
});
const time = (at: number) =>
  new Date(at).toLocaleTimeString(language(), { hour12: false });
</script>
<template>
  <figure>
    <div class="axis">
      <span>{{
        percent ? "100%" : (chart.max / 1024).toFixed(1) + " KiB/s"
      }}</span><span>0</span>
    </div>
    <svg
      viewBox="0 0 600 112"
      preserveAspectRatio="none"
      role="img"
      :aria-label="tr('按实际时间绘制的采样趋势，缺失读数留空')"
    >
      <path
        d="M0 6H600 M0 56H600 M0 106H600"
        stroke="#ded9e9"
        stroke-dasharray="4 4"
        fill="none"
      />
      <path
        :d="chart.line"
        stroke="#6142b8"
        stroke-width="2.5"
        vector-effect="non-scaling-stroke"
        fill="none"
      />
      <circle
        v-for="(dot, i) in chart.dots"
        :key="i"
        :cx="dot.x"
        :cy="dot.y"
        r="3"
        fill="#6142b8"
      />
    </svg>
    <div class="labels">
      <span>{{ time(chart.first) }}</span><span>{{ chart.dots.length < 2 ? tr('等待连续读数') : tr('缺失读数留空') }}</span
      ><span>{{ time(chart.last) }}</span>
    </div>
  </figure>
</template>
<style scoped>
figure {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: 8px 14px;
  margin: 0 22px 14px;
}
.axis,
.labels {
  display: flex;
  justify-content: space-between;
}
.axis {
  flex-direction: column;
  align-items: end;
}
.labels {
  grid-column: 2;
}
svg {
  width: 100%;
  height: 112px;
}
span {
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}
</style>
