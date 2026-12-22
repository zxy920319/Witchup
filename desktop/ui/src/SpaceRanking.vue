<script setup lang="ts">
import AskIcon from "./AskIcon.vue";
import FolderButton from "./FolderButton.vue";

import { Folder, File } from "@lucide/vue";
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
  <section class="space" aria-label="本层排名">
    <table>
      <thead>
        <tr>
          <th>名称</th>
          <th>文件数</th>
          <th>逻辑大小 ↓</th>
          <th>本层占比</th>
          <th>操作</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(r, i) in rows.slice(0, 50)" :key="r.name">
          <td>
            <button
              class="name-button"
              :class="{ file: !r.folder }"
              :data-index="i"
              :data-child="r.folder ? '' : undefined"
              @click="$emit('open', r)"
            >
              <Folder v-if="r.folder" /><File v-else />{{ r.name }}
            </button>
          </td>
          <td>{{ r.files.toLocaleString() }}</td>
          <td>{{ size(r.bytes) }}</td>
          <td>
            <progress :max="r.total || 1" :value="r.bytes" />{{
              r.total ? ((100 * r.bytes) / r.total).toFixed(1) + "%" : "—"
            }}
          </td>
          <td>
            <button class="outline" @click="$emit('inspect', r)">详情</button>
            <AskIcon v-if="!archived" @click="$emit('ask', r)" />
            <FolderButton
              :id="id"
              :path="[...dirs, r.name].join('\\')"
              :folder="r.folder"
            />
          </td>
        </tr>
      </tbody>
    </table>
    <footer v-if="offset || rows.length > 50">
      <button :disabled="!offset" @click="$emit('page', offset - 50)">
        上一页
      </button>
      第 {{ offset / 50 + 1 }} 页 · 共 {{ rows[0]?.items }} 项
      <button :disabled="rows.length <= 50" @click="$emit('page', offset + 50)">
        下一页
      </button>
    </footer>
  </section>
</template>
<style scoped>
.space {
  overflow: auto;
}
.name-button {
  white-space: normal;
  overflow-wrap: anywhere;
  text-align: left;
  background: transparent;
  color: #5736a4;
  padding: 6px;
  max-width: 38vw;
}
.name-button svg {
  flex-shrink: 0;
}
progress {
  width: 6vw;
  margin-right: 8px;
  accent-color: #7952cb;
}
</style>
