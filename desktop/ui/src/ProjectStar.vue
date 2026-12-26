<script setup lang="ts">
import { Star } from "@lucide/vue";
import { invoke } from "@tauri-apps/api/core";
import { ref } from "vue";
const emit = defineEmits<{ opened: [] }>();
const failed = ref(false);
async function openProject() {
  failed.value = false;
  try {
    await invoke("open_wumode_repository");
    emit("opened");
  } catch {
    failed.value = true;
  }
}
</script>
<template>
  <button
    data-access
    type="button"
    title="在浏览器打开 WuMode 项目，点星需在 GitHub 上操作"
    @click="openProject"
  >
    <Star aria-hidden="true" /><span>GitHub<span class="rail-long"> Star</span></span>
  </button>
  <small v-if="failed" role="alert">无法打开浏览器，请重试。</small>
</template>
