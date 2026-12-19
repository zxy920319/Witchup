<script setup lang="ts">
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const store = useInventory(),
  shared = ref(false),
  pending = ref(false),
  error = ref("");
const copy = computed(() => store.state.copy);
const labels: Record<string, string> = {
  selecting: "选择两个目录",
  inspecting: "正在核对目录和文件内容",
  review: "等待原生窗口确认",
  copying: "复制并逐项校验",
  cache_target: "已核验副本，演练配置已指向目标。重新选择同一对目录可回退。",
  cache_source: "演练配置已回退到源目录，两份缓存均保留。",
  verified: "已验证副本",
  cancelled: "已取消，保留已有副本",
  failed: "暂存未完成。请检查卷、受保护项和目标冲突后重新选择。",
};
const busy = computed(() =>
  ["selecting", "inspecting", "review", "copying"].includes(
    copy.value?.phase || "",
  ),
);
async function action(stop: boolean, checkout = false, cache = false) {
  if (!stop && pending.value) return;
  error.value = "";
  if (!stop) pending.value = true;
  try {
    if (cache)
      await invoke(
        "stage_copy",
        shared.value ? { cache: true, shared: true } : { cache: true },
      );
    else if (checkout) await invoke("stage_copy", { checkout: true });
    else await invoke(stop ? "cancel_copy" : "stage_copy");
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
      <h2>附加工作树跨卷恢复</h2>
      <p>
        选择已完工的源工作树、另一卷的目标工作树及对应主仓库。两棵树须使用不同分支、相同提交与索引。目标仅可含
        Git 登记或本次已核验的副本。
      </p>
      <p>
        复制包括未跟踪和忽略文件，发现保护项或冲突会停止。保留源树和双方 Git
        登记。恢复时选择另一棵符合条件的空工作树，不覆盖原树。
      </p>
      <button
        data-stage-tree
        :disabled="
          busy ||
          pending ||
          store.busy ||
          store.state.paused ||
          !store.state.ready
        "
        @click="action(false, true)"
      >
        选择两棵工作树…
      </button>
    </section>
    <section>
      <h2>共享缓存迁移演练</h2>
      <p>
        先停止使用缓存，选择源和另一卷的空目录。支持 uv 空标记和已关闭的 pnpm
        v11
        索引。项目链接保留在源端，遇到未核实的硬链接或活动日志会停止。验证后切换桌面演练配置，保留原缓存和工具设置。回退时按原顺序重选两个目录。
      </p>
      <label
        ><input
          type="checkbox"
          data-shared-cache
          v-model="shared"
          :disabled="busy || pending"
        />另选 .venv 或 node_modules 核对硬链接</label
      >
      <p v-if="shared">
        逐个选择 1–16 个项目的依赖目录。每个包文件最多 64
        个硬链接，必须全部核对，漏选时停止。目标为独立副本，原依赖保持不变。回退时重选同一组目录，顺序不限。
      </p>
      <button
        data-stage-cache
        :disabled="
          busy ||
          pending ||
          store.busy ||
          store.state.paused ||
          !store.state.ready
        "
        @click="action(false, false, true)"
      >
        迁移或回退缓存…
      </button>
    </section>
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
