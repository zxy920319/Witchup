<script setup lang="ts">
import { ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { FolderOpen } from "@lucide/vue";
const props = defineProps<{ id: number; path: string; folder: boolean }>();
const busy = ref(false),
  error = ref("");
async function open() {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    await invoke("open_index_folder", {
      id: props.id,
      path: props.path,
      folder: props.folder,
    });
  } catch {
    error.value = "无法打开文件夹，请检查磁盘连接或重新扫描。";
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <button
    data-locate
    class="outline"
    type="button"
    :disabled="busy"
    @click="open"
  >
    <FolderOpen />打开文件夹</button
  ><small v-if="error" role="status">{{ error }}</small>
</template>
