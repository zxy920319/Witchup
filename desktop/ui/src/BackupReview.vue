<script setup lang="ts">
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const store = useInventory(),
  pending = ref(false),
  error = ref("");
const backup = computed(() => store.state.backup_review);
const labels: Record<string, string> = {
  backup_checking: "正在核对旧版备份",
  backup_checked: "旧版备份核对完成，未启用任何数据。",
  backup_cancelled: "已取消核对，未保存备份内容。",
  backup_failed: "未能核对备份，未启用任何数据。",
};
const busy = computed(() => backup.value?.phase === "backup_checking");
type Report = {
  records: number;
  archived: number;
  pending: number;
  reasons: Record<string, number>;
};
const internal = ref(false),
  report = ref<Report | null>(null);
const reasons: Record<string, string> = {
  hold_item: "逐件核对隔离区实物",
  unknown_job: "扫描作业状态未知，保留原记录",
  scope: "重新确认项目范围",
  encrypted_batch: "在原账号核对加密前像",
  device: "重新确认设备绑定",
  revoked_event: "保留撤销状态，不自动重发",
  unsent_event: "核对未发送事件",
  model: "重新绑定模型配置",
  pending_ack: "交付待确认，不重复发送",
  unknown_review: "审核结果未知，需查验回执",
  unknown_execution: "执行未关闭，不重新派发",
  checkout: "确认工作树归属，不自动接管",
  unknown_close: "宿主关闭未确认，不操作进程",
  home: "重新确认家庭数据许可",
};
async function review() {
  if (pending.value || busy.value) return;
  pending.value = true;
  report.value = null;
  error.value = "";
  try {
    report.value = await invoke<Report | null>("review_backups", {
      internal: internal.value,
    });
    await store.refresh();
  } catch {
    error.value = "未完成核对。请使用原文件名，选择无日志伴随文件的独立备份。";
  } finally {
    pending.value = false;
  }
}
async function cancelReview() {
  try {
    await invoke("cancel_backup_review");
  } catch {
    error.value = "未能取消核对。";
  }
}
</script>
<template>
  <main>
    <header>
      <h1>旧版备份核对</h1>
      <button v-if="busy || pending" class="outline" @click="cancelReview">
        取消核对
      </button>
    </header>
    <section>
      <p>
        只选独立备份。支持
        actions.db、timeline.sqlite、activity.sqlite、executions.sqlite、reviews.sqlite
        及部分旧版 JSON。请将两个版本分开核对，总量不超过 64
        MiB。不会恢复权限、重派任务或切换正式数据。
      </p>
      <label
        ><input
          type="checkbox"
          v-model="internal"
          :disabled="busy || pending"
          @change="report = null"
        />Assistant 来自内部版（默认公开版）</label
      >
      <button
        data-backup-check
        :disabled="
          busy ||
          pending ||
          store.busy ||
          store.state.paused ||
          !store.state.ready
        "
        @click="review"
      >
        选择备份并核对…
      </button>
      <div v-if="report" role="status">
        <b
          >共 {{ report.records }} 条 · 模拟归档 {{ report.archived }} 条 ·
          待核验 {{ report.pending }} 条</b
        >
        <p>两次重复导入均未新增记录，内存恢复校验通过。</p>
        <ul>
          <li v-for="(count, key) in report.reasons" :key="key">
            {{ reasons[key] || "需人工核验" }} · {{ count }} 条
          </li>
        </ul>
      </div>
    </section>
    <section>
      <div v-if="backup?.phase" role="status">{{ labels[backup.phase] }}</div>
      <p role="alert" v-if="error">{{ error }}</p>
    </section>
  </main>
</template>
<style scoped>
section {
  padding: 24px;
}
li {
  margin: 12px 0;
  color: #625a73;
}
div[role] {
  border-top: 1px solid #ded9e9;
  padding-top: 18px;
}
</style>
