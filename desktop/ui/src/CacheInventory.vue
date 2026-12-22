<script setup lang="ts">
import AskIcon from "./AskIcon.vue";

import { ref, computed, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import {
  Package,
  FolderOpen,
  HardDrive,
  Layers,
  Boxes,
  CheckCircle,
} from "@lucide/vue";
const props = defineProps<{
  rows: { index: number; path: string; bytes: number }[];
  size: (n: number | null) => string;
}>();
defineEmits<{ locate: [number]; analyze: [string, string] }>();
const tools = [
  {
    key: "uv",
    path: "uv\\cache",
    text: "Python 包与构建缓存",
    action: "清理未使用项",
  },
  {
    key: "pip",
    path: "pip\\cache",
    text: "Python 安装包缓存",
    action: "清空缓存",
  },
  {
    key: "npm",
    path: "npm-cache",
    text: "Node.js 包与元数据缓存",
    action: "校验并回收",
  },
  {
    key: "pnpm",
    path: "pnpm\\store",
    text: "内容寻址存储",
    action: "清理未引用项",
  },
];
type Preview = {
  files: number;
  bytes: number;
  skipped: number;
  tool_found: boolean;
  truncated: boolean;
  unavailable: boolean;
};
const checked = ref<Record<string, Preview>>({}),
  busy = ref(""),
  messages = ref<Record<string, string>>({}),
  finished = ref<string[]>([]);
const list = computed(() =>
  tools.map((t) => {
    const locations = props.rows.filter((r) =>
      r.path.toLowerCase().endsWith("\\" + t.path),
    );
    const match = locations.length === 1 ? locations[0] : undefined;
    const p = checked.value[t.key];
    return {
      ...t,
      match,
      p,
      bytes: p ? (p.unavailable ? null : p.bytes) : (match?.bytes ?? null),
      allowed:
        p && p.tool_found && !p.unavailable && !p.truncated && !p.skipped,
    };
  }),
);
const known = computed(() =>
  list.value.filter((t) => t.bytes != null).sort((a, b) => b.bytes! - a.bytes!),
);
let epoch = 0;
function reset() {
  if (document.hidden) {
    epoch++;
    checked.value = {};
    busy.value = "";
    messages.value = {};
  }
}
document.addEventListener("visibilitychange", reset);
onBeforeUnmount(() => {
  epoch++;
  document.removeEventListener("visibilitychange", reset);
});
async function run(kind: string, apply: boolean) {
  if (busy.value) return;
  const token = ++epoch;
  busy.value = kind;
  messages.value[kind] = "";
  try {
    if (!apply) {
      const result = await invoke<Preview | null>("cache_preview", { kind });
      if (token !== epoch) return;
      if (!result) {
        messages.value[kind] = "已取消核对";
        return;
      }
      checked.value[kind] = result;
      messages.value[kind] = result.unavailable
        ? "默认目录不可用"
        : !result.tool_found
          ? "未在常用位置找到工具"
          : result.truncated || result.skipped
            ? "仅部分可读，请检查权限"
            : result.files + " 个文件 · 已核对默认目录";
    } else {
      delete checked.value[kind];
      const receipt = await invoke<{
        code: number | null;
        before: number;
        after: number | null;
      } | null>("cache_apply", { kind });
      if (token !== epoch) return;
      messages.value[kind] = !receipt
        ? "已取消"
        : receipt.code !== 0 || receipt.after == null
          ? "维护结果未确认，请重新核对"
          : "已维护 · 当前 " + props.size(receipt.after);
      if (receipt?.code === 0 && receipt.after != null) {
        finished.value = [...new Set([...finished.value, kind])];
        checked.value[kind] = {
          bytes: receipt.after,
          files: 0,
          skipped: 0,
          tool_found: true,
          truncated: false,
          unavailable: false,
        };
      }
    }
  } catch {
    if (token === epoch)
      messages.value[kind] = "未完成，请检查默认位置和工具安装状态。";
  } finally {
    if (token === epoch) busy.value = "";
  }
}
</script>
<template>
  <section class="totals">
    <div>
      <small><Boxes />已统计位置</small><b>{{ known.length }} / 4</b>
    </div>
    <div>
      <small><HardDrive />缓存占用</small
      ><b>{{
        known.length ? size(known.reduce((n, t) => n + t.bytes!, 0)) : "待核对"
      }}</b>
    </div>
    <div>
      <small><Layers />最大缓存</small
      ><b>{{
        known[0] ? known[0].key + " · " + size(known[0].bytes) : "待核对"
      }}</b>
    </div>
    <div>
      <small><CheckCircle />本次已维护</small><b>{{ finished.length }}</b>
    </div>
  </section>
  <p class="notice">
    使用工具自身的维护方式，作用于整个默认缓存库，不受快速清理时间筛选限制。先核对位置和大小，再单独确认。
  </p>
  <section class="tools-list">
    <div class="inv-bar" v-for="t in list" :key="t.key">
      <i class="inv-symbol"><Package /></i
      ><AskIcon
        @click="
          $emit(
            'analyze',
            t.match && !t.p ? ':group:' + t.match.index : ':cache:' + t.key,
            t.key + ' 缓存',
          )
        "
      />
      <div>
        <b>{{ t.key }} · {{ t.bytes == null ? "待核对" : size(t.bytes) }}</b>
        <small
          >{{ t.text }} ·
          {{ t.p ? "当前用户默认位置" : "扫描记录或默认位置" }}</small
        >
        <small>{{
          !t.p && t.match ? t.match.path : "%LOCALAPPDATA%\\" + t.path
        }}</small>
        <small role="status">{{ messages[t.key] }}</small>
      </div>
      <button
        class="inv-link"
        v-if="t.match && !t.p"
        @click="$emit('locate', t.match.index)"
      >
        <FolderOpen />打开文件夹
      </button>
      <button
        class="outline"
        :disabled="!!busy"
        @click="run(t.key, !!t.allowed)"
      >
        {{ busy === t.key ? "核对中…" : t.allowed ? t.action : "核对缓存" }}
      </button>
    </div>
  </section>
</template>
<style scoped>
.totals {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  margin: 18px 0;
  padding: 16px 0;
}
.totals svg {
  color: #6941bf;
  width: 16px;
  height: 16px;
}
.totals div {
  padding: 0 20px;
}
.totals div + div {
  border-left: 1px solid #ece8f5;
}
.totals b {
  display: block;
  font-size: 19px;
  margin-top: 8px;
}
.tools-list {
  padding: 0;
}
.tools-list .inv-bar {
  padding: 18px 24px;
  justify-content: flex-start;
  gap: 14px;
  flex-wrap: wrap;
}
.tools-list .inv-bar + .inv-bar {
  border-top: 1px solid #eeeaf5;
}
.inv-bar div {
  margin-right: auto;
  overflow-wrap: anywhere;
  min-width: 0;
}
@media (max-width: 850px) {
  .totals {
    grid-template-columns: repeat(2, 1fr);
    gap: 12px;
  }
}
</style>
