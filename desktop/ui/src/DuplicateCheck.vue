<script setup lang="ts">
import { ref, watch, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { FolderOpen, X, ChevronLeft, ChevronRight } from "@lucide/vue";
const props = defineProps<{
  id: number;
  folder: string;
  models: boolean;
  partial: boolean;
  size: (n: number | null) => string;
}>();
const emit = defineEmits<{ close: [] }>();
type Stats = {
  eligible: number;
  checked: number;
  read_bytes: number;
  skipped: number;
  groups: number;
  matched: number;
};
type Page = {
  stats: Stats;
  rows: {
    entry: number;
    path: string;
    bytes: number;
    group: number;
    copies: number;
  }[];
};
const models = ref(props.models),
  folder = ref(props.folder),
  minimum = ref(0);
const running = ref(false),
  stopping = ref(false),
  busy = ref(false);
const result = ref<Page>(),
  progress = ref<Stats>(),
  message = ref(""),
  offset = ref(0);
let token = "",
  timer = 0,
  live = true;
async function status(cancel = false) {
  if (cancel) stopping.value = true;
  const active = token;
  try {
    const s = await invoke<Stats | null>("duplicate_progress", {
      token: active,
      cancel,
    });
    if (live && token === active && s && running.value) progress.value = s;
  } catch {
    if (cancel) {
      stopping.value = false;
      message.value = "未能确认停止，请稍后重试。";
    }
  }
}
function reset() {
  if (result.value && token) {
    void status(true);
    token = "";
  }
  result.value = undefined;
  offset.value = 0;
  message.value = "";
  progress.value = undefined;
}
watch(
  () => props.models,
  (value) => {
    if (!running.value && !result.value && !busy.value) models.value = value;
  },
);
async function run() {
  if (running.value || busy.value) return;
  reset();
  token = crypto.randomUUID();
  running.value = true;
  stopping.value = false;
  timer = window.setInterval(() => void status(), 700);
  try {
    const page = await invoke<Page | null>("check_duplicates", {
      token,
      filter: {
        id: props.id,
        models: models.value,
        folder: folder.value,
        minimum: minimum.value,
      },
    });
    if (!live) return;
    if (page && !stopping.value) result.value = page;
    else message.value = "已取消，本次未生成查重结果。";
  } catch (e) {
    message.value =
      e === "busy"
        ? "正在处理其他任务，请稍后重试。"
        : e === "worker"
          ? "文件组件不可用，请检查安装。"
          : "查重中断。请检查磁盘连接和盘点范围，必要时重新盘点。";
  } finally {
    window.clearInterval(timer);
    running.value = false;
    stopping.value = false;
  }
}
async function read(next: number, entry?: number) {
  if (busy.value || running.value) return;
  busy.value = true;
  message.value = "";
  try {
    const page = await invoke<Page | null>("duplicate_result", {
      token,
      offset: next,
      entry,
    });
    if (page) {
      result.value = page;
      offset.value = next;
    }
  } catch {
    message.value =
      entry === undefined
        ? "结果已失效，请重新查重。"
        : "无法定位，文件可能已变动，请重新盘点。";
  } finally {
    busy.value = false;
  }
}
onBeforeUnmount(() => {
  live = false;
  window.clearInterval(timer);
  if (token) void status(true);
});
</script>
<template>
  <div class="duplicates" aria-label="按范围查重" role="region">
    <div class="config">
      <label
        >查重范围<select
          aria-label="查重范围"
          v-model="folder"
          :disabled="running || busy"
          @change="reset"
        >
          <option value="">全部盘点位置</option>
          <option v-if="props.folder" :value="props.folder">
            当前目录及子目录
          </option>
        </select></label
      >
      <label
        >文件类型<select
          aria-label="文件类型"
          v-model="models"
          :disabled="running || busy"
          @change="reset"
        >
          <option :value="false">全部文件</option>
          <option :value="true">模型候选</option>
        </select></label
      >
      <label
        >文件大小<select
          aria-label="文件大小"
          v-model="minimum"
          :disabled="running || busy"
          @change="reset"
        >
          <option :value="0">非空文件</option>
          <option v-for="n in [1, 4, 16, 64, 100, 512]" :value="n" :key="n">
            至少 {{ n }} MiB
          </option>
        </select></label
      >
      <button
        v-if="running"
        :disabled="stopping"
        class="outline"
        @click="status(true)"
      >
        {{ stopping ? "正在停止…" : "停止查重" }}
      </button>
      <button
        v-else
        class="primary"
        data-start-check
        :disabled="busy"
        @click="run"
      >
        {{ result ? "重新查重" : "开始查重" }}
      </button>
      <button
        class="dismiss"
        aria-label="收起查重"
        :disabled="running"
        @click="emit('close')"
      >
        <X />
      </button>
    </div>
    <p v-if="folder">目录范围 · {{ folder }}</p>
    <p v-if="running" role="status">
      {{
        progress
          ? "已核对 " +
            progress.checked.toLocaleString() +
            " 个文件 · 读取 " +
            size(progress.read_bytes)
          : "等待确认或正在筛选同大小文件…"
      }}
    </p>
    <p v-else-if="!result">
      只核对索引中大小相同的候选，忽略搜索词。跳过空文件、硬链接和受保护文件，不会删除文件。
    </p>
    <p v-if="message" role="status">{{ message }}</p>
    <template v-if="result">
      <p role="status">
        <b>{{
          result.stats.groups
            ? result.stats.groups +
              " 组重复文件 · " +
              result.stats.matched +
              " 个文件"
            : result.stats.checked
              ? "已核对的文件中未发现重复项"
              : result.stats.skipped
                ? "没有可完成核对的文件"
                : "范围内没有大小相同的候选"
        }}</b>　范围内
        {{ result.stats.eligible.toLocaleString() }} 个候选，已核对
        {{ result.stats.checked.toLocaleString() }} 个，读取
        {{ size(result.stats.read_bytes) }}。
      </p>
      <p v-if="partial || result.stats.skipped" class="incomplete">
        {{ partial ? "原盘点范围不完整。" : ""
        }}{{
          result.stats.skipped
            ? "跳过 " +
              result.stats.skipped +
              " 个已变化、链接或无法读取的候选。"
            : ""
        }}结果仅覆盖已核对的文件。
      </p>
      <div v-if="result.rows.length" class="groups">
        <template v-for="(row, i) in result.rows" :key="row.entry">
          <div
            class="group"
            v-if="!i || result.rows[i - 1].group !== row.group"
          >
            第 {{ row.group }} 组　{{ row.copies }} 份 · 每份
            {{ size(row.bytes) }}
          </div>
          <div class="member">
            <bdi>{{ row.path }}</bdi><button
              :disabled="busy"
              @click="read(offset, row.entry)"
            >
              <FolderOpen />定位
            </button>
          </div>
        </template>
      </div>
      <div class="pages" v-if="result.stats.matched > 50">
        <button
          aria-label="上一页"
          :disabled="busy || !offset"
          @click="read(offset - 50)"
        >
          <ChevronLeft />
        </button>
        {{ offset / 50 + 1 }} / {{ Math.ceil(result.stats.matched / 50) }}
        <button
          aria-label="下一页"
          :disabled="busy || offset + 50 >= result.stats.matched"
          @click="read(offset + 50)"
        >
          <ChevronRight />
        </button>
      </div>
    </template>
  </div>
</template>
<style scoped>
.duplicates {
  padding: 14px 0;
  border-bottom: 1px solid #e6e2ef;
  font-size: 13px;
}
.config,
.config label,
.member,
.pages {
  display: flex;
  align-items: center;
  gap: 8px;
}
.config {
  gap: 12px;
  flex-wrap: wrap;
}
.config label,
.duplicates p {
  margin: 0;
  color: #56506a;
}
.duplicates p {
  margin-top: 10px;
  overflow-wrap: anywhere;
}
.duplicates b {
  color: #2c2240;
}
.config select,
.duplicates button {
  min-height: 34px;
  padding: 6px 10px;
}
.dismiss {
  margin-left: auto;
}
.duplicates p.incomplete {
  color: #80500e;
}
.groups {
  max-height: 320px;
  overflow: auto;
  margin-top: 12px;
}
.group {
  position: sticky;
  top: 0;
  background: #f2effa;
  padding: 7px 10px;
  font-weight: 600;
  color: #493185;
}
.member {
  padding: 4px 10px;
  border-bottom: 1px solid #eeeaf6;
  justify-content: space-between;
}
.member bdi {
  overflow-wrap: anywhere;
}
.member button {
  color: #5935ad;
  flex: none;
}
.pages {
  justify-content: end;
}
</style>
