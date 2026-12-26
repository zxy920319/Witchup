<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed } from "vue";
import { HardDrive, Folder, Clock3 } from "@lucide/vue";
import type { Scan } from "./inventory";
const props = defineProps<{
  rows: Scan[];
  current?: number;
  date: (n: number) => string;
  size: (n: number) => string;
  labels: Record<string, string>;
  scope: (ranges?: string[]) => string | undefined;
}>();
defineEmits<{ open: [id: number] }>();
const groups = computed(() => {
  const map = new Map<string, Scan[]>(),
    other: Scan[] = [];
  for (const row of props.rows) {
    if (!["partial", "complete"].includes(row.status)) {
      other.push(row);
      continue;
    }
    const keys = new Set(
      row.ranges?.map(
        (r) =>
          r
            .replace(/^[a-z]盘(?:-\d+)? · /i, "")
            .match(/^([a-z])(?::|盘$)/i)?.[1]
            ?.toUpperCase() || "其他范围",
      ),
    );
    const drives = [...keys].filter(k => k.length === 1).sort();
    const key = drives.length > 1
      ? "跨盘扫描 · " + drives.join("、") + " 盘" + (keys.size > drives.length ? "及其他范围" : "")
      : keys.size === 1 ? [...keys][0] : "其他范围";
    if (!map.has(key)) map.set(key, []);
    map.get(key)!.push(row);
  }
  return [
    ...Array.from(map, ([key, rows]) => ({ key, rows, other: false })),
    ...(other.length
      ? [{ key: "未完成的扫描", rows: other, other: true }]
      : []),
  ];
});
</script>
<template>
  <section class="history-list">
    <article v-for="group in groups" :key="group.key">
      <h2 v-if="!group.other">
        <HardDrive v-if="group.key.length === 1" /><Folder v-else />{{ group.key.length === 1 ? tr('{0} 盘', group.key) : group.key }}
      </h2>
      <template v-for="older in [false, true]" :key="String(older)">
        <component
          :is="older ? 'details' : 'div'"
          v-if="older ? group.other || group.rows.length > 1 : !group.other"
        >
          <summary v-if="older">
            <Clock3 />{{ group.other ? tr('未完成的扫描') : tr('更早的记录') }} ·
            {{ group.rows.length - (group.other ? 0 : 1) }}
          </summary>
          <div
            class="history-line"
            v-for="row in older
              ? group.rows.slice(group.other ? 0 : 1)
              : group.rows.slice(0, 1)"
            :key="row.id"
          >
            <div>
              <span
                tabindex="-1"
                :data-scan-row="
                  row.id !== current || row.available === false
                    ? row.id
                    : undefined
                "
                >{{ date(row.started) }}</span
              >
              · {{ displayMessage(labels[row.status]) || displayMessage(row.status) }}
              <small :title="row.ranges?.join('\n')"
                ><template
                  v-if="
                    group.other ||
                    row.ranges?.length !== 1 ||
                    !/^[a-z]:\\?$/i.test(row.ranges[0])
                  "
                  >{{ displayMessage(scope(row.ranges)) }}{{ group.other ? "" : " · " }}</template
                ><template v-if="!group.other"
                  >{{ tr('{0} 个文件 · {1}{2}', row.files.toLocaleString(language()), size(row.bytes), (row.ranges?.length ?? 0) > 1 ? tr('（合计）') : "") }}</template
                ></small
              >
            </div>
            <button
              v-if="!group.other && (row.available ?? row.id === current)"
              class="inv-link"
              :data-scan-row="row.id === current ? row.id : undefined"
              @click="$emit('open', row.id)"
            >{{ tr(' 查看明细 ') }}</button>
            <small v-else-if="!group.other">{{ tr('仅摘要') }}</small>
          </div>
        </component>
      </template>
    </article>
  </section>
</template>
<style scoped>
.history-list {
  padding: 0 20px;
}
article {
  padding: 16px 0;
}
article + article {
  border-top: 1px solid #ebe8f1;
}
h2,
summary,
.history-line {
  display: flex;
  align-items: center;
  gap: 8px;
}
h2 {
  font-size: 16px;
  margin: 0;
}
svg {
  width: 17px;
  color: #6642ba;
}
summary {
  cursor: pointer;
  font-size: 13px;
  color: #625778;
  width: fit-content;
}
summary:after {
  content: "⌄";
}
details[open] summary:after {
  transform: rotate(180deg);
}
.history-line {
  justify-content: space-between;
  padding: 9px 0;
  flex-wrap: wrap;
  font-size: 14px;
  font-variant-numeric: tabular-nums;
}
.history-line div {
  min-width: 0;
}
small {
  padding: 0;
  margin: 3px 0 0;
  display: block;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
details .history-line {
  border-top: 1px solid #eeebf5;
  margin-top: 8px;
}
</style>
