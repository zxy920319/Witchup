<script setup lang="ts">
import { ref } from "vue";
import { invoke } from "@tauri-apps/api/core";

const reasons = {
  no_update: "两个版本相同，无需更新。",
  defer: "尚未核对在途任务和回退条件，暂缓更新。",
  review_source: "签发者或发布渠道已变化，请先核对来源。",
  conflicting_version: "版本与文件内容不一致，请核对原安装包。",
  rollback_review: "目标版本较旧。回退前需保留新增数据和待补报记录。",
  worker_requires_matching_host: "文件组件与当前宿主不匹配，请使用完整安装包。",
};
type Report = {
  decision: keyof typeof reasons;
  current: string;
  target: string;
  source: string;
  changed: string[];
  internal: boolean;
};
const report = ref<Report | null>(null);
const busy = ref(false);
const error = ref(false);
async function compare() {
  if (busy.value) return;
  busy.value = true;
  error.value = false;
  report.value = null;
  try {
    const result = await invoke<Report | null>("preview_update");
    if (result && !Object.hasOwn(reasons, result.decision)) throw new Error();
    report.value = result;
  } catch {
    error.value = true;
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section aria-labelledby="update-heading">
    <h2 id="update-heading">组件版本</h2>
    <div class="row">
      <p>
        选择已解包的版本目录，比较宿主与文件组件。不会下载、安装或停止任务。
      </p>
      <button class="outline" type="button" :disabled="busy" @click="compare">
        {{ busy ? "正在核对…" : "比较本地版本" }}
      </button>
    </div>
    <div aria-live="polite">
      <p v-if="error">
        无法验证当前安装或所选目录。请使用完整的签名版本，并检查清单、证书与文件。
      </p>
      <div v-if="report" class="result">
        <strong>当前 {{ report.current }} → 目标 {{ report.target }}</strong>
        <p>{{ reasons[report.decision] }}</p>
        <p v-if="report.changed.length">
          变更组件：{{
            report.changed
              .map((name) =>
                name === "witchup-desktop.exe" ? "桌面宿主" : "文件组件",
              )
              .join("、")
          }}
        </p>
        <p>
          清单声明的来源：{{ report.source
          }}{{ report.internal ? "（内部演练）" : "" }}
        </p>
        <p>仅核对本地文件，尚未验证发布记录。</p>
      </div>
    </div>
  </section>
</template>
<style scoped>
h2 {
  color: #6142b8;
  font-size: 15px;
  margin: 20px 0 7px;
}
.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  border-top: 1px solid #eeeaf5;
  padding: 10px 0;
}
.row p {
  flex: 1 1 260px;
}
p {
  color: #595168;
  font-size: 14px;
  margin: 4px 0;
  overflow-wrap: anywhere;
}
.result {
  padding: 12px;
  border-radius: 8px;
  background: #f3eefb;
}
</style>
