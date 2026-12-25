<script setup lang="ts">
import { type Run, stage, running } from "./development";
defineProps<{ run: Run }>();
</script>
<template>
  <div class="wu-row dispatch">
    <div class="wu-grow">
      <b
        >{{ run.title || "Hub 开发任务" }} ·
        {{ run.key || run.branch || "请求 " + run.request.slice(0, 8) }}</b
      >
      <p class="stage">
        {{
          run.agent === "dsh"
            ? "DeepSeek Harness"
            : run.agent === "agy"
              ? "Antigravity"
              : run.agent === "grok"
                ? "Grok"
                : run.agent === "codebuddy"
                  ? "CodeBuddy"
                  : "Codex"
        }} ·
        {{ stage(run) }}
      </p>
      <p
        v-if="
          run.summary &&
          !running(run) &&
          !(run.phase === 'done' && run.dispatchPhase === 'failed')
        "
      >
        {{
          run.phase === "done"
            ? run.summary.replace(
                /^(Codex|DeepSeek Harness|Antigravity|Grok|CodeBuddy) · 待审核 · /,
                "执行结果 · ",
              )
            : run.summary
        }}
      </p>
      <p v-if="run.phase === 'review' && !run.blocked">
        在 Hub 原票核对 PR、合并和验收。关票后点击「刷新」。
      </p>
      <details>
        <summary>查看执行详情{{ run.changes ? "与变更文件" : "" }}</summary>
        <p v-if="run.started">
          {{ new Date(run.started * 1000).toLocaleString("zh-CN") }}
        </p>
        <p v-if="run.phase === 'done' && run.dispatchPhase === 'failed'">
          原派发记录 · {{ run.summary }}
        </p>
        <p v-if="run.branch">分支 {{ run.branch }}</p>
        <p v-if="run.checkout">工作树 {{ run.checkout }}</p>
        <pre v-if="run.changes">{{ run.changes }}</pre>
        <p>
          请求 {{ run.request }}<br />工单 {{ run.ticket }}<br />执行
          {{ run.execution || "尚未登记" }} · {{ run.turn }} 轮
        </p>
      </details>
    </div>
  </div>
</template>
<style scoped>
.dispatch {
  overflow-wrap: anywhere;
  align-items: flex-start;
}
.dispatch p {
  margin: 6px 0;
  line-height: 1.55;
}
.stage,
summary {
  color: #594392;
  font-weight: 600;
}
details {
  font-size: 13px;
  margin-top: 8px;
}
summary {
  cursor: pointer;
}
pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
