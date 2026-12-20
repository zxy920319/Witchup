<script setup lang="ts">
import { ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
const status = ref<boolean>(),
  busy = ref(false),
  error = ref("");
async function check(enable: boolean | null, repair = false) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    status.value = await invoke<boolean>(
      "login_entry",
      repair ? { enable, repair: true } : { enable },
    );
  } catch (e) {
    status.value = undefined;
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
const protocol = ref("");
const outcomes: Record<string, string> = {
  missing: "未注册",
  verified: "已核验 CLI 启动目标",
  conflict: "目标陈旧或注册冲突，已保留原项",
};
async function uri(register = false) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    protocol.value = await invoke<string>("uri_entry", { register });
  } catch (e) {
    protocol.value = "";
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
      v-if="error.includes('属于其他安装')"
      data-repair
      :disabled="busy"
      @click="check(true, true)"
    >
      核对并修复登录路径…
    </button>
    <button
      v-if="status !== undefined"
      :disabled="busy"
      @click="check(!status)"
    >
      {{ status ? "禁用" : "启用" }}
    </button>
    <p>Witchup 链接 · {{ outcomes[protocol] || "尚未检查" }}</p>
    <button data-uri :disabled="busy" @click="uri()">检查启动目标</button>
    <button
      data-register
      v-if="protocol === 'missing'"
      :disabled="busy"
      @click="uri(true)"
    >
      通过 CLI 注册…
    </button>
    <p v-if="error" role="alert">{{ error }}</p>
  </section>
</template>
