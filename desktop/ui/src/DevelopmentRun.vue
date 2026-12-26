<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { type Run, stage, running } from "./development";
defineProps<{ run: Run }>();
</script>
<template>
  <div class="wu-row dispatch">
    <div class="wu-grow">
      <b
        >{{ run.title || tr('Hub 开发任务') }} ·
        {{ run.key || run.branch || tr('请求 {0}', run.request.slice(0, 8)) }}</b
      >
      <p class="stage">
        {{ run.agent === "dsh" ? "DeepSeek Harness" : run.agent === "agy" ? "Antigravity" : run.agent === "grok" ? "Grok" : run.agent === "codebuddy" ? "CodeBuddy" : "Codex" }} ·
        {{ displayMessage(stage(run)) }}
      </p>
      <p
        v-if="
          run.summary &&
          !running(run) &&
          !(run.phase === 'done' && run.dispatchPhase === 'failed')
        "
      >
        {{ run.phase === "done" ? run.summary.replace(
                /^(Codex|DeepSeek Harness|Antigravity|Grok|CodeBuddy) · 待审核 · /,
                tr("执行结果 · "),
              ) : displayMessage(run.summary) }}
      </p>
      <p v-if="run.phase === 'review' && !run.blocked">{{ tr(' 在 Hub 原票核对 PR、合并和验收。关票后点击「刷新」。 ') }}</p>
      <details>
        <summary>{{ tr('查看执行详情{0}', run.changes ? tr('与变更文件') : "") }}</summary>
        <p v-if="run.started">
          {{ new Date(run.started * 1000).toLocaleString(language()) }}
        </p>
        <p v-if="run.phase === 'done' && run.dispatchPhase === 'failed'">{{ tr(' 原派发记录 · {0}', displayMessage(run.summary)) }}
        </p>
        <p v-if="run.branch">{{ tr('分支 {0}', run.branch) }}</p>
        <p v-if="run.checkout">{{ tr('工作树 {0}', run.checkout) }}</p>
        <pre v-if="run.changes">{{ run.changes }}</pre>
        <p>{{ tr(' 请求 ') }}{{ run.request }}<br />{{ tr('工单 ') }}{{ run.ticket }}<br />{{ tr('执行 ') }}{{ run.execution || tr('尚未登记') }} · {{ run.turn }}{{ tr(' 轮 ') }}</p>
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
