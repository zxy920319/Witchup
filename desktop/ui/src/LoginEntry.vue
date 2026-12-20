<script setup lang="ts">
import { ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
const status = ref<boolean>(),
  busy = ref(false),
  error = ref("");
async function check(enable: boolean | null) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    status.value = await invoke<boolean>("login_entry", { enable });
  } catch (e) {
    status.value = undefined;
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section>
    <p>
      登录 Windows 时打开 Witchup ·
      {{ status === undefined ? "尚未检查" : status ? "已登记" : "未登记" }}
    </p>
    <button data-login :disabled="busy" @click="check(null)">检查登录项</button>
    <button
      v-if="status !== undefined"
      :disabled="busy"
      @click="check(!status)"
    >
      {{ status ? "禁用" : "启用" }}
    </button>
    <p v-if="error" role="alert">{{ error }}</p>
  </section>
</template>
