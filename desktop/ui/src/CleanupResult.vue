<script lang="ts">
export type Outcome<T> = {
  items: T[];
  skipped: number;
  free_delta: number | null;
};
export type Receipt = {
  files: number;
  folders: number;
  skipped: number;
  failed: number;
  delta: number | null;
};
export function fileReceipt(count: number, result: Outcome<number>): Receipt {
  return {
    files: count - result.items.length,
    folders: 0,
    skipped: result.skipped,
    failed: result.items.length - result.skipped,
    delta: result.free_delta,
  };
}
</script>
<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed } from "vue";
const props = defineProps<{ value: Receipt }>();
const space = computed(() => {
  const n = props.value.delta;
  if (n == null) return "空间变化未核实";
  if (n === 0) return "可用空间未变";
  const unit = Math.min(4, Math.floor(Math.log(Math.abs(n)) / Math.log(1024)));
  return (
    (n > 0 ? "可用空间增加 " : "可用空间减少 ") +
    (Math.abs(n) / 1024 ** unit).toLocaleString(language(), {
      maximumFractionDigits: 2,
    }) +
    " " +
    ["B", "KiB", "MiB", "GiB", "TiB"][unit]
  );
});
</script>
<template>
  <div class="cleanup-result" role="status">
    <strong
      >{{ tr('已删除 ') }}<template v-if="value.files || !value.folders"
        >{{ tr('{0} 个文件', value.files.toLocaleString(language())) }}</template
      >{{ value.files && value.folders ? "、" : ""
      }}<template v-if="value.folders"
        >{{ tr('{0} 个目录', value.folders) }}</template
      ></strong
    >
    <span>{{ tr('跳过 {0} · 失败或未确认 {1}', value.skipped, value.failed) }}</span>
    <b
      :title="tr('操作前后各相关卷的可用空间净变化，可能受其他程序影响。目录按项统计。')"
      >{{ displayMessage(space) }}</b
    >
  </div>
</template>
<style scoped>
.cleanup-result {
  display: flex;
  align-items: baseline;
  gap: 6px 16px;
  flex-wrap: wrap;
  padding: 12px 0;
  margin-top: 8px;
  border-block: 1px solid #e7e2f1;
  font-size: 13px;
  font-variant-numeric: tabular-nums;
  color: #645c76;
}
.cleanup-result strong {
  color: #28203c;
  font-size: 15px;
}
.cleanup-result b {
  margin-left: auto;
  color: #563599;
}
</style>
