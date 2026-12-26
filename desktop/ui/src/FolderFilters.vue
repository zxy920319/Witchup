<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { Search, ChevronLeft, ChevronRight } from "@lucide/vue";
defineProps<{ label: string; types: string[]; count: number; size: number }>();
const query = defineModel<string>("query", { required: true });
const category = defineModel<string>("category", { required: true });
const page = defineModel<number>("page", { required: true });
</script>
<template>
  <div class="folder-filters">
    <label
      ><Search :size="16" aria-hidden="true" /><input
        type="search"
        v-model="query"
        :aria-label="tr('搜索{0}', displayMessage(label))"
        :placeholder="tr('搜索名称或路径')"
    /></label>
    <select :aria-label="tr('{0}分类', displayMessage(label))" v-model="category">
      <option value="">{{ tr('全部分类') }}</option>
      <option v-for="name in types" :key="name" :value="name">
        {{ name }}
      </option>
    </select>
    <nav v-if="count > size" :aria-label="tr('{0}翻页', displayMessage(label))">
      <button
        type="button"
        :aria-label="tr('上一页')"
        :disabled="page === 0"
        @click="page--"
      >
        <ChevronLeft :size="16" />
      </button>
      <span aria-live="polite"
        >{{ page + 1 }} / {{ Math.ceil(count / size) }}</span
      >
      <button
        type="button"
        :aria-label="tr('下一页')"
        :disabled="(page + 1) * size >= count"
        @click="page++"
      >
        <ChevronRight :size="16" />
      </button>
    </nav>
    <small v-else-if="count" aria-live="polite">{{ tr('{0} 项', count) }}</small>
  </div>
  <p v-if="!count" role="status">{{ tr(' 没有匹配的目录。') }}<button
      class="inv-link"
      @click="
        query = '';
        category = '';
      "
    >{{ tr(' 清除筛选 ') }}</button>
  </p>
</template>
<style scoped>
.folder-filters,
.folder-filters label,
nav {
  display: flex;
  align-items: center;
  gap: 8px;
}
.folder-filters {
  flex-wrap: wrap;
  margin: 12px 0;
}
.folder-filters label,
select {
  background: white;
  border: 1px solid #dcd7e7;
  border-radius: 9px;
  color: #564e67;
  padding: 0 12px;
  height: 38px;
  margin: 0;
}
.folder-filters label {
  flex: 1 1 190px;
}
.folder-filters label:focus-within {
  outline: 2px solid #7652bb;
}
.folder-filters input {
  flex: 1;
  min-width: 0;
  width: 100%;
  border: 0;
  outline: none;
  padding: 0;
  background: transparent;
  font: inherit;
}
nav {
  white-space: nowrap;
  font-size: 13px;
  font-variant-numeric: tabular-nums;
}
nav button {
  padding: 7px;
  min-width: 32px;
  min-height: 32px;
  background: #f1edfc;
  color: #6042a2;
  border-radius: 8px;
}
nav button:disabled {
  opacity: 0.45;
}
</style>
