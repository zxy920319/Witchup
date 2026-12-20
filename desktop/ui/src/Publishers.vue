<script setup lang="ts">
import { ref, computed, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
type Feed = {
  publisher: string;
  at: number | null;
  entries: { id: string; pipeline_tag: string; createdAt: string }[];
  unavailable: boolean;
};
const feeds = ref<Feed[]>([]),
  busy = ref(false),
  info = ref(""),
  query = ref("");
const matches = computed(() =>
  feeds.value
    .flatMap((f) => f.entries)
    .filter((m) =>
      m.id.toLowerCase().includes(query.value.trim().toLowerCase()),
    ),
);
let turn = 0;
async function load(online: boolean) {
  if (busy.value) return;
  const id = ++turn;
  busy.value = true;
  info.value = "";
  try {
    const result = await invoke<Feed[] | null>("model_publishers", { online });
    if (turn !== id) return;
    if (result === null) {
      info.value = "已取消更新。";
      return;
    }
    feeds.value = result;
    if (result.some((f) => f.unavailable))
      info.value = "部分来源不可用，保留上次有效记录。";
    else if (!result.some((f) => f.entries.length))
      info.value = "本机暂无公开目录。";
  } catch {
    if (turn === id) info.value = "未能确认目录状态，已有结果仍可查看。";
  } finally {
    busy.value = false;
  }
}
onBeforeUnmount(() => ++turn);
</script>
<template>
  <p>
    仅展示公开目录，不表示适合本机。更新需确认，24 小时内复用缓存，每家最多 80
    条。
  </p>
  <button data-cache class="outline" :disabled="busy" @click="load(false)">
    读取本机缓存
  </button>
  <button
    data-refresh-publishers
    class="outline"
    :disabled="busy"
    @click="load(true)"
  >
    更新公开目录
  </button>
  <p v-if="busy || info" role="status">{{ busy ? "正在核对…" : info }}</p>
  <p v-for="feed in feeds" :key="feed.publisher">
    {{ feed.publisher }} · {{ feed.entries.length }} 条 ·
    {{ feed.at ? new Date(feed.at * 1000).toLocaleString() : "无缓存" }}
    {{ feed.unavailable ? "上次更新未成功" : "" }}
  </p>
  <template v-if="feeds.length">
    <input
      type="search"
      aria-label="搜索公开模型"
      placeholder="按发布者或模型名称筛选"
      v-model="query"
    />
    <span> {{ matches.length }} 条</span>
    <ul>
      <li v-for="entry in matches" :key="entry.id">
        {{ entry.id }} · {{ entry.pipeline_tag || "未分类" }} ·
        {{ entry.createdAt || "日期未知" }}
      </li>
    </ul>
  </template>
</template>
<style scoped>
ul {
  overflow: auto;
  max-height: 300px;
}
input {
  width: 240px;
  max-width: 100%;
  padding: 8px;
}
button {
  margin: 4px;
}
</style>
