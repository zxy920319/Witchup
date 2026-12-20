<script setup lang="ts">
import { ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
type Status = {
  reply: { code: string; state: string; epoch: number; actions: string[] };
  job: { id: number; state: string } | null;
  last: { started: number; files: number } | null;
};
const info = ref<Status>(),
  busy = ref(false),
  error = ref("");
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
async function check(action = "status", cancel: number | null = null) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  const epoch =
    ["stop", "restart"].includes(action) || cancel
      ? info.value?.reply.epoch
      : undefined;
  try {
    const result = await invoke<Status>("local_status", {
      request: JSON.stringify({ action, epoch }),
      cancel,
    });
    if (result.reply.code !== "ok")
      throw new Error(
        result.reply.code === "busy"
          ? "请等待本次操作结束"
          : "连接已变化，请刷新",
      );
    info.value = result;
  } catch (e) {
    info.value = undefined;
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section>
    <p>本机状态接口 · {{ info ? labels[info.reply.state] : "未查询" }}</p>
    <button data-health :disabled="busy" @click="check()">查询</button>
    <template v-if="info">
      <button
        v-if="info.reply.actions.includes('start')"
        :disabled="busy"
        @click="check('start')"
      >
        启动
      </button>
      <template v-else>
        <button :disabled="busy" @click="check('restart')">重启</button>
        <button :disabled="busy" @click="check('stop')">停止接口</button>
        <p v-if="info.last">
          上次完整扫描 ·
          {{ new Date(info.last.started * 1000).toLocaleString() }} ·
          {{ info.last.files }} 个文件
        </p>
        <p v-if="info.job">
          本次运行 #{{ info.job.id }} · {{ labels[info.job.state] }}
          <button
            v-if="info.job.state === 'running'"
            :disabled="busy"
            @click="check('status', info.job.id)"
          >
            取消这次扫描
          </button>
        </p>
      </template></template
    >
    <p role="alert" v-if="error">{{ error }}</p>
  </section>
</template>
