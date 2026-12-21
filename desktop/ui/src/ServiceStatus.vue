<script setup lang="ts">
import { ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { Search } from "@lucide/vue";
type Status = {
  reply: { code: string; state: string; epoch: number; actions: string[] };
  job: { id: number; state: string } | null;
  last: { started: number; files: number } | null;
};
const info = ref<Status>(),
  busy = ref(false),
  error = ref("");
const feedback = ref("");
const labels: Record<string, string> = {
  offline: "未启动",
  ready: "就绪",
  busy: "繁忙",
  running: "扫描中",
  complete: "已完成",
  cancelled: "已取消",
  cancelling: "正在取消",
  failed: "失败",
  partial: "部分完成",
};
async function check() {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  info.value = undefined;
  try {
    info.value = await invoke<Status>("local_status", {
      request: "snapshot",
      cancel: null,
    });
    feedback.value = "查询完成 · " + new Date().toLocaleTimeString("zh-CN");
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <div class="wu-row">
    <Search />
    <div class="wu-grow">
      <b>本次扫描与上次完整盘点</b>
      <p role="status">
        {{
          busy
            ? "查询中…"
            : info
              ? feedback
              : "只读取这台电脑上的记录，不会开始扫描。"
        }}
      </p>
    </div>
    <button class="wu-link" data-health :disabled="busy" @click="check">
      {{ info ? "重新查询" : "查询记录" }}
    </button>
  </div>
  <div class="wu-row" v-if="info && (info.last || info.job)">
    <div class="wu-grow">
      <p v-if="info.last">
        上次完整扫描 ·
        {{ new Date(info.last.started * 1000).toLocaleString("zh-CN") }} ·
        {{ info.last.files }} 个文件
      </p>
      <p v-if="info.job">
        本次运行 #{{ info.job.id }} · {{ labels[info.job.state] }}
        <span v-if="info.job.state === 'running'"
          >如需取消，请前往「通用」中的本机活动。</span
        >
      </p>
    </div>
  </div>
  <p class="wu-row" v-if="info && !info.last && !info.job">
    当前没有扫描，也没有完整盘点记录。
  </p>
  <p class="wu-row" role="alert" v-if="error">{{ error }}</p>
</template>
