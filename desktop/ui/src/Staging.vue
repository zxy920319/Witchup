<script setup lang="ts">
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const store = useInventory(),
  pending = ref(false),
  error = ref("");
const copy = computed(() => store.state.copy);
const labels: Record<string, string> = {
  selecting: "选择两个目录",
  inspecting: "正在核对目录和文件内容",
  review: "等待原生窗口确认",
  copying: "复制并逐项校验",
  verified: "已验证副本",
  cancelled: "已取消，保留已有副本",
  failed: "暂存未完成。请检查卷、受保护项和目标冲突后重新选择。",
};
const busy = computed(() =>
  ["selecting", "inspecting", "review", "copying"].includes(
    copy.value?.phase || "",
  ),
);
async function action(stop: boolean) {
  if (!stop && pending.value) return;
  error.value = "";
  if (!stop) pending.value = true;
  try {
    await invoke(stop ? "cancel_copy" : "stage_copy");
    await store.refresh();
  } catch {
    error.value = "操作未完成，请检查窗口和其他任务状态。";
  } finally {
    if (!stop) pending.value = false;
  }
}
</script>
<template>
  <main>
    <header>
      <div>
        <h1>跨卷暂存</h1>
        <span>保留原文件，不替换目标，不切换正式路径。</span>
      </div>
      <button v-if="busy" class="outline" @click="action(true)">
        取消暂存
      </button>
      <button
        v-else
        class="primary"
        :disabled="
          pending || store.busy || store.state.paused || !store.state.ready
        "
        @click="action(false)"
      >
        选择源和目标
      </button>
    </header>
    <section>
      <h2>复制与恢复</h2>
      <ol>
        <li>选择允许读取内容的源目录，再选择另一块卷上的空目录。</li>
        <li>核对原生窗口列出的源、目标、文件数和字节数。确认后才开始写入。</li>
        <li>
          中断后重新选择原来的两个目录，复核已有副本并补传。发现冲突时停止。
        </li>
      </ol>
      <div v-if="copy?.phase" role="status">
        <b>{{ labels[copy.phase] }}</b>
        <p v-if="copy.files">
          {{ copy.files }} 个文件 · {{ copy.bytes.toLocaleString() }} 字节
        </p>
        <progress
          v-if="copy.phase === 'copying'"
          :max="copy.files"
          :value="copy.verified"
        />
        <p v-if="copy.phase === 'verified'">
          新复制 {{ copy.copied }} 个，复核已有 {{ copy.rechecked }} 个。
        </p>
      </div>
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
progress {
  width: 100%;
}
</style>
