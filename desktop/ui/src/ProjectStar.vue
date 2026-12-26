<script setup lang="ts">
import { ui } from "./i18n";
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
    :title="ui.star"
    @click="openProject"
  >
    <Star aria-hidden="true" /><span>GitHub<span class="rail-long"> Star</span></span>
  </button>
  <small v-if="failed" role="alert">{{ ui.browserError }}</small>
</template>
