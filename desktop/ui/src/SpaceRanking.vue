<script setup lang="ts">
import { tr, language } from "./messages";
import AskIcon from "./AskIcon.vue";
import FolderButton from "./FolderButton.vue";

import { Folder, File, Info } from "@lucide/vue";
import type { SpaceEntry } from "./space";
defineProps<{
  rows: SpaceEntry[];
  id: number;
  dirs: string[];
  archived: boolean;
  offset: number;
  size: (n: number | null) => string;
}>();
defineEmits<{
  open: [row: SpaceEntry];
  ask: [row: SpaceEntry];
  inspect: [row: SpaceEntry];
  page: [offset: number];
}>();
</script>
<template>
  <section class="space" :aria-label="tr('本层排名')">
    <table class="ranking-table">
      <thead>
        <tr>
          <th>{{ tr('名称') }}</th>
          <th>{{ tr('文件数') }}</th>
          <th>{{ tr('逻辑大小 ↓') }}</th>
          <th>{{ tr('本层占比') }}</th>
          <th>{{ tr('操作') }}</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(r, i) in rows.slice(0, 50)" :key="r.name">
          <td>
            <button
              class="name-button"
              :title="r.name"
              :class="{ file: !r.folder }"
              :data-index="i"
              :data-child="r.folder ? '' : undefined"
              @click="$emit('open', r)"
            >
              <Folder v-if="r.folder" /><File v-else /><span>{{ r.name }}</span>
            </button>
          </td>
          <td>{{ r.files.toLocaleString(language()) }}</td>
          <td>{{ size(r.bytes) }}</td>
          <td>
            <div class="usage-share">
              <progress
                :aria-label="tr('本层占比')"
                :max="r.total || 1"
                :value="r.bytes"
              />{{
                r.total ? ((100 * r.bytes) / r.total).toFixed(1) + "%" : "—"
              }}
            </div>
          </td>
          <td>
            <div class="result-actions">
              <button
                :title="tr('详情')"
                :aria-label="tr('详情')"
                @click="$emit('inspect', r)"
              >
                <Info />
              </button>
              <AskIcon v-if="!archived" @click="$emit('ask', r)" />
              <FolderButton
                :id="id"
                :path="[...dirs, r.name].join('\\')"
                :folder="r.folder"
              />
            </div>
          </td>
        </tr>
      </tbody>
    </table>
    <footer v-if="offset || rows.length > 50">
      <button :disabled="!offset" @click="$emit('page', offset - 50)">{{ tr(' 上一页 ') }}</button>{{ tr(' 第 ') }}{{ offset / 50 + 1 }}{{ tr(' 页 · 共 ') }}{{ rows[0]?.items }}{{ tr(' 项 ') }}<button :disabled="rows.length <= 50" @click="$emit('page', offset + 50)">{{ tr(' 下一页 ') }}</button>
    </footer>
  </section>
</template>
<style scoped>
.space {
  border: 0;
  border-radius: 0;
  padding: 0;
  overflow: auto;
}
.ranking-table {
  table-layout: fixed;
  min-width: 500px;
}
.ranking-table :is(td, th) {
  padding: 8px 10px;
  font-size: 13px;
}
.ranking-table th {
  color: #615b72;
  font-weight: 600;
  background: #f8f7fb;
  padding-block: 10px;
}
.ranking-table :is(td, th):first-child {
  padding-left: 16px;
}
.ranking-table th:nth-child(2) {
  width: 15%;
}
.ranking-table th:nth-child(3) {
  width: 16%;
}
.ranking-table th:nth-child(4) {
  width: 22%;
}
.ranking-table th:last-child {
  width: 128px;
  text-align: center;
}
.ranking-table tr:last-child td {
  border-bottom: 0;
}
.ranking-table tr:hover td {
  background: #faf9fe;
}
.ranking-table .name-button {
  min-width: 0;
  max-width: 100%;
  padding: 4px 0;
  gap: 8px;
  min-height: 32px;
  font-size: 14px;
  font-weight: 500;
  color: #29233d;
}
.name-button span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.name-button svg {
  color: #7453be;
  fill: #f1edfc;
}
.name-button:hover {
  color: #55329d;
  background: transparent;
  text-decoration: underline;
}
.usage-share {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 10px;
}
.usage-share progress {
  appearance: none;
  flex: 1;
  min-width: 0;
  width: 0;
  height: 6px;
  border: 0;
}
progress::-webkit-progress-bar {
  background: #edeaf5;
  border-radius: 6px;
}
progress::-webkit-progress-value {
  background: #7854c6;
  border-radius: 6px;
}
@container results (max-width:610px) {
  .ranking-table :is(td, th) {
    padding-inline: 6px;
  }
  .ranking-table :is(td, th):first-child {
    padding-left: 8px;
  }
  .ranking-table th:last-child {
    width: 112px;
  }

  .ranking-table th:nth-child(3) {
    width: 18%;
  }
  .ranking-table th:nth-child(4) {
    width: 16%;
  }
  .usage-share progress {
    display: none;
  }
}
</style>
