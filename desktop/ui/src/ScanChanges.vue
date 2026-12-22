<script setup lang="ts">
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { ChevronDown } from "@lucide/vue";
import type { Scan } from "./inventory";
const props = defineProps<{
  scan: Scan;
  label: string;
  size: (n: number) => string;
  roots?: string[];
}>();
const change = computed(() =>
  props.scan.status === "complete" ? props.scan.change : null,
);
const multi = computed(() => (props.scan.ranges?.length ?? 0) > 1);
const subset = computed(
  () => props.roots && props.roots.length < (props.scan.ranges?.length ?? 0),
);
const title = computed(() =>
  subset.value
    ? props.roots!.map((r) => r.split(" · ")[0]).join("、")
    : props.label,
);
const expanded = ref(false),
  loading = ref(false),
  error = ref(false),
  root = ref("");
const rows = ref<[string, number][]>([]);
function delta(n: number) {
  return (n > 0 ? "+" : n < 0 ? "−" : "") + props.size(Math.abs(n));
}
async function load(key = "") {
  root.value = key;
  loading.value = true;
  error.value = false;
  try {
    const list = await invoke<[string, number][]>("directory_changes", {
      id: props.scan.id,
      root: key,
    });
    rows.value =
      key || !subset.value
        ? list
        : list.filter(([name]) =>
            props.scan.ranges?.some(
              (r) =>
                r.startsWith(name + " · ") &&
                props.roots?.some(
                  (d) => d.split(" · ")[1] === r.split(" · ")[1],
                ),
            ),
          );
  } catch {
    error.value = true;
  } finally {
    loading.value = false;
  }
}
function toggle() {
  expanded.value = !expanded.value;
  if (expanded.value && !loading.value) void load();
}
</script>
<template>
  <div class="scan-change">
    <div class="change-line">
      <b :title="title">{{ title }}</b><span
        v-if="!subset"
        title="扫描文件的逻辑大小"
        >{{ size(scan.bytes) }}</span
      >
      <button
        class="inv-link"
        v-if="change"
        title="查看目录变化"
        :aria-expanded="expanded"
        @click="toggle"
      >
        {{ subset ? "查看各盘变化" : "较上次完整扫描 " + delta(change.delta) }}
        <ChevronDown />
      </button>
      <span
        v-else
        :title="
          scan.status === 'partial'
            ? '部分扫描无法可靠对比'
            : '需要同范围的完整扫描'
        "
        >暂无对比</span
      >
    </div>
    <p
      v-for="total in scan.skill_totals"
      :key="total.position"
      class="skill-total"
    >
      {{ scan.ranges?.[total.position] }} · {{ total.count }} 个技能 ·
      {{ size(total.bytes) }}
      <template v-if="total.net !== null && total.delta !== null">
        ·
        {{
          total.net > 0
            ? "净增 " + total.net + " 个"
            : total.net < 0
              ? "净减 " + Math.abs(total.net) + " 个"
              : "数量不变"
        }}
        · {{ delta(total.delta) }}
      </template>
      <template v-else> · 首次完整记录</template>
    </p>
    <div v-if="change && expanded" class="change-body">
      <template v-if="!subset"
        >新增 {{ change.added }} 项 · 减少 {{ change.removed }} 项 · 大小变化
        {{ change.resized }} 项
        <small v-if="change.same_size"
          >大小相同的文件中，{{ change.same_size.changed }} 项内容变化，{{
            change.same_size.unverified
          }}
          项未核对内容。</small
        ></template
      >
      <p v-if="loading" role="status">正在核对两次扫描…</p>
      <p v-else-if="error" role="status">对比明细已过期或无法读取。</p>
      <template v-else>
        <button class="inv-link" v-if="root" @click="load()">
          返回扫描范围 · {{ root }}
        </button>
        <p v-if="!rows.length">本层没有净大小变化。</p>
        <div v-for="[name, net] in rows" :key="name" class="change-line">
          <button
            v-if="multi && !root && name"
            class="inv-link"
            @click="load(name)"
          >
            {{ name }}</button><span v-else>{{ name || "本层文件" }}</span>
          <b :class="{ reduced: net < 0 }">{{ delta(net) }}</b>
        </div>
        <small
          >按逻辑大小比较，最多显示变化最大的 32
          项。包含其他程序产生的变化。</small
        >
      </template>
    </div>
  </div>
</template>
<style scoped>
.scan-change {
  font-size: 13px;
  font-variant-numeric: tabular-nums;
  color: #625778;
  border-bottom: 1px solid #e8e4ef;
  padding: 5px 0;
}
.change-line {
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 32px;
  flex-wrap: wrap;
}
.change-line > :first-child {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 100%;
  color: #302641;
}
.change-line > :last-child {
  margin-left: auto;
}
.change-line button,
.change-body button {
  padding: 4px 0;
  min-height: 30px;
  font-size: 13px;
  color: #6141af;
}
.change-line svg {
  width: 15px;
}
[aria-expanded="true"] svg {
  transform: rotate(180deg);
}
.change-body {
  padding: 8px 0;
}
small {
  padding: 0;
  margin: 4px 0;
  display: block;
  line-height: 1.6;
}
.reduced {
  color: #176957;
}
</style>
