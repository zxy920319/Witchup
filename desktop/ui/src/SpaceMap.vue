<script setup lang="ts">
import { ref, watch, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { Folder, File, ChevronRight } from "@lucide/vue";
type Entry = {
  name: string;
  folder: boolean;
  files: number;
  bytes: number;
  total: number;
};
const props = defineProps<{
  id: number;
  partial?: boolean;
  filter: string;
  modelsOnly: boolean;
  size: (n: number) => string;
}>();
const open = ref(false);
const parts = ref<string[]>([]);
const offset = ref(0);
const rows = ref<Entry[]>([]);
const loading = ref(false);
const error = ref("");
const retry = ref(0);
const list = ref<HTMLElement>();
const heading = ref<HTMLElement>();
const parents: { offset: number; index: number; top: number }[] = [];
let restore: (typeof parents)[number] | undefined;
function reset() {
  parts.value = [];
  offset.value = 0;
  parents.length = 0;
  restore = undefined;
}
watch(() => [props.id, props.filter, props.modelsOnly], reset);
function descend(name: string, index: number) {
  parents.push({ offset: offset.value, index, top: window.scrollY });
  parts.value = [...parts.value, name];
  offset.value = 0;
  heading.value?.focus();
}
function back() {
  restore = parents.pop();
  if (!restore) return;
  offset.value = restore.offset;
  parts.value = parts.value.slice(0, -1);
}
watch([open, parts, offset, retry], (_, __, cleanup) => {
  rows.value = [];
  error.value = "";
  if (!open.value) return;
  loading.value = true;
  let live = true;
  let deadline = 0;
  const timer = window.setTimeout(async () => {
    try {
      const data = await Promise.race([
        invoke<Entry[]>("space_map", {
          id: props.id,
          prefix: parts.value.join("\\"),
          filter: props.filter,
          modelsOnly: props.modelsOnly,
          offset: offset.value,
        }),
        new Promise<never>((_, reject) => {
          deadline = window.setTimeout(reject, 6000);
        }),
      ]);
      if (!live) return;
      rows.value = data;
      loading.value = false;
      await nextTick();
      if (live && restore) {
        list.value
          ?.querySelector<HTMLElement>('[data-index="' + restore.index + '"]')
          ?.focus({ preventScroll: true });
        window.scrollTo(0, restore.top);
        restore = undefined;
      }
    } catch {
      if (live) {
        loading.value = false;
        error.value = "无法读取本次盘点的空间分布。";
      }
    } finally {
      clearTimeout(deadline);
    }
  }, 180);
  cleanup(() => {
    live = false;
    clearTimeout(timer);
    clearTimeout(deadline);
  });
});
const percent = (r: Entry) => (r.total ? (100 * r.bytes) / r.total : 0);
</script>
<template>
  <div class="space">
    <button
      class="outline"
      data-space
      :aria-expanded="open"
      @click="open = !open"
    >
      <Folder />{{ open ? "收起空间分布" : "查看空间分布" }}
    </button>
    <section v-if="open" aria-label="目录空间分布">
      <div class="tools">
        <h2 tabindex="-1" ref="heading">
          盘点根目录{{ parts.length ? " ＼ " + parts.join(" ＼ ") : "" }}
        </h2>
        <button v-if="parts.length" class="outline" data-up @click="back">
          返回上级
        </button>
      </div>
      <p class="meta">
        按当前筛选统计各项占本层逻辑大小的比例。硬链接可能重复计入，不能据此估算可释放空间。
      </p>
      <p role="status" v-if="loading">正在统计…</p>
      <div v-else-if="error" role="alert">
        {{ error }}<button @click="retry++">重试</button>
      </div>
      <p v-else-if="!rows.length">没有匹配的文件。</p>
      <template v-else>
        <strong
          >{{ partial ? "本层可读文件合计" : "本层合计" }}
          {{ size(rows[0].total) }}</strong
        >
        <ol ref="list" :start="offset + 1">
          <li v-for="(row, index) in rows.slice(0, 50)" :key="row.name">
            <button
              v-if="row.folder"
              :data-index="index"
              @click="descend(row.name, index)"
            >
              <Folder /><span>{{ row.name }}</span
              ><ChevronRight />
            </button>
            <div v-else class="file">
              <File /><span>{{ row.name }}</span>
            </div>
            <div class="bar" aria-hidden="true">
              <i :style="{ width: percent(row) + '%' }" />
            </div>
            <span
              >{{ row.files }} 项 · {{ size(row.bytes) }} ·
              {{ percent(row).toFixed(1) }}%</span
            >
          </li>
        </ol>
        <footer v-if="offset || rows.length > 50">
          <button :disabled="!offset" @click="offset -= 50">上一组</button>
          第 {{ offset / 50 + 1 }} 页
          <button :disabled="rows.length <= 50" @click="offset += 50">
            下一组
          </button>
        </footer>
      </template>
    </section>
  </div>
</template>
<style scoped>
.space {
  margin: 12px 20px;
}
section > strong,
section > ol,
section > p,
section > [role="alert"] {
  margin: 10px 20px;
  padding: 0;
}
section > strong {
  font-size: 16px;
}
section {
  margin-top: 12px;
}
ol {
  padding: 0;
}
li {
  display: grid;
  grid-template-columns: minmax(0, 1.3fr) minmax(50px, 1fr) auto;
  align-items: center;
  gap: 12px;
  padding: 4px 0;
  font-size: 13px;
  font-variant-numeric: tabular-nums;
}
h2,
li span {
  overflow-wrap: anywhere;
  min-width: 0;
}
li button,
.file {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  padding: 7px;
  text-align: left;
}
svg {
  flex: none;
  width: 17px;
}
li button {
  color: #6142b8;
}
.bar,
i {
  display: block;
  height: 9px;
  border-radius: 6px;
  background: #eeeaf6;
}
i {
  background: #7854cd;
}
@media (max-width: 900px) {
  li {
    grid-template-columns: 1fr auto;
  }
  .bar {
    grid-row: 2;
    grid-column: 1/-1;
  }
}
</style>
