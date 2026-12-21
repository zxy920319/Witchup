<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { ShieldCheck, Square } from "@lucide/vue";
import { taskMessage, taskStatus as messages } from "./taskStatus";
export type Proposal = {
  codex?: boolean;
  activity?: {
    number: number;
    at_ms: number | null;
    phase: keyof typeof messages;
  }[];
  native?: boolean;
  agy?: boolean;
  dsh_api?: boolean;
  linked?: boolean;
  answer?: string | number | null;
  text_task?: boolean;
  prompt?: string | null;
  phase: keyof typeof messages;
  project: string;
  ticket: string;
  revision: number;
  request: string;
  execution?: string;
  preview?: {
    device: string;
    epoch: string;
    version: string;
    expires: number;
    proof: string;
  } | null;
};
const props = defineProps<{
  card: Proposal;
  paused: boolean;
  stale?: boolean;
  batch?: boolean;
}>();
const name = computed(() => {
  const c = props.card;
  if (!c.native) return c.codex ? "Codex" : "DSH";
  const tool = c.codex ? "Codex" : c.agy ? "Antigravity CLI" : "DSH";
  return !props.stale && c.preview?.version
    ? tool + " " + c.preview.version
    : tool;
});
const emit = defineEmits<{ refresh: [] }>();
const expired = ref(true);
const missingTask = computed(
  () =>
    props.card.text_task &&
    (!props.card.prompt?.trim() || !props.card.execution),
);
watch(
  () => props.card.preview,
  (p, _, cleanup) => {
    const left = (p?.expires ?? 0) * 1000 - Date.now();
    expired.value = !p?.proof || !Number.isSafeInteger(left) || left <= 0;
    if (!expired.value) {
      const timer = window.setTimeout(
        () => (expired.value = true),
        Math.min(left, 2147483647),
      );
      cleanup(() => clearTimeout(timer));
    }
  },
  { immediate: true },
);
const pending = ref(false),
  failed = ref(false);
async function decide(
  action:
    "approve_proposal" | "apply_filter_change" | "stop_proposal" | "sync_stop",
) {
  const approval =
    action === "approve_proposal" || action === "apply_filter_change";
  const preview = props.card.preview;
  if (
    approval &&
    (!preview ||
      expired.value ||
      missingTask.value ||
      preview.expires * 1000 <= Date.now())
  )
    return;
  if (
    pending.value ||
    ((document.hidden || props.stale) && action !== "stop_proposal") ||
    (props.paused &&
      (action === "approve_proposal" || action === "apply_filter_change"))
  )
    return;
  pending.value = true;
  failed.value = false;
  try {
    const result = props.batch
      ? await invoke("batch_action", {
          action,
          request: props.card.request,
          ...(approval ? { proof: preview?.proof } : {}),
        })
      : await invoke(action, {
          request: props.card.request,
          ...(approval ? { proof: preview?.proof } : {}),
        });
    failed.value = result === false;
  } catch {
    failed.value = true;
  } finally {
    pending.value = false;
    emit("refresh");
  }
}
</script>
<template>
  <section
    :data-proposal-request="card.request"
    :id="batch ? undefined : 'current-task'"
    tabindex="-1"
    class="proposal"
    aria-label="本次受托任务"
    :data-phase="card.phase"
  >
    <div class="summary">
      <ShieldCheck /><strong
        >受托任务 · {{ card.ticket ? name : "核对中" }}</strong
      ><span role="status">{{
        stale
          ? "任务状态未知，等待重新核对。"
          : card.phase === "running"
            ? name + " 正在运行"
            : taskMessage(card.phase, card.native)
      }}</span>
    </div>
    <div v-if="card.ticket && !stale" class="binding">
      <span>项目 {{ card.project }}</span
      ><span>工单 {{ card.ticket }} · 版本 {{ card.revision }}</span
      ><span v-if="card.execution" data-execution
        >执行号 {{ card.execution }}</span
      >
      <span v-if="!card.native || !card.linked"
        >无可用原生会话引用 · 仅跟踪本轮，不支持续聊</span
      >
    </div>
    <div
      v-if="!stale && ['review', 'change_review'].includes(card.phase)"
      class="binding"
    >
      <span v-if="!card.preview || expired" role="status"
        >授权缺失或已到期，请重新核对。</span
      >
      <template v-else>
        <span>设备 {{ card.preview.device }}</span>
        <span
          >工具版本 {{ card.preview.version }} · 授权代次
          {{ card.preview.epoch }}</span
        >
        <span
          >有效至
          {{
            new Date(card.preview.expires * 1000).toLocaleTimeString("zh-CN", {
              hour12: false,
            })
          }}</span
        >
      </template>
    </div>
    <p
      v-if="
        card.phase === 'review' &&
        card.text_task &&
        (missingTask || expired || stale)
      "
      role="status"
    >
      本次文本任务暂时无法核对，请勿发送。
    </p>
    <p v-else-if="!stale && card.phase === 'review' && card.native">
      <template v-if="card.dsh_api"
        >仅本次向 {{ name }} 传入本机 DEEPSEEK_API_KEY，使用官方
        api.deepseek.com。启动器只在内存中传递，Hub 不接收密钥。</template
      >
      <template v-else
        >原生受信模式将使用本机 {{ name }} 的账号或 API 配置。</template
      >
      {{
        card.prompt
          ? "下方任务将发给模型，完整答案按当前 Windows 用户加密保存在本机。"
          : "向模型发送一次 6 × 7 的算术题。"
      }}可能消耗额度。工具可能具有当前用户的文件和网络权限。此次不授权修改文件，Hub
      只接收状态。
    </p>
    <p v-else-if="!stale && card.phase === 'review' && card.codex">
      使用本机 Codex 已有登录，向模型发送一次固定的 Rust
      过滤条件编程题。工具自行鉴权，可能拥有当前用户的文件与网络权限。写入独立工作树前需再次确认。
    </p>
    <p v-else-if="!stale && card.phase === 'review'">
      仅运行一次本机验证，使用临时目录、合成身份和本机模型。不会修改项目文件。Hub
      只接收执行状态与回执。
    </p>
    <pre
      v-if="
        !stale &&
        !expired &&
        !missingTask &&
        card.execution &&
        card.native &&
        card.prompt &&
        card.phase === 'review'
      "
      class="task-text"
      >{{ card.prompt }}</pre>
    <pre
      v-if="
        !stale &&
        card.execution &&
        card.native &&
        card.text_task &&
        card.phase === 'proposed'
      "
      class="task-text"
      >{{ card.answer }}</pre>
    <p
      v-if="
        !stale &&
        card.execution &&
        !card.text_task &&
        card.native &&
        card.phase === 'proposed' &&
        card.answer != null
      "
    >
      本次结果为 {{ card.answer }} ·
      {{ card.linked ? "已关联本次原生会话" : "仅记录执行号，不能续聊" }}
    </p>
    <div v-if="card.codex && !card.native && card.phase === 'change_review'">
      <p>
        仅在分支 codex/assistant-056-codex-turn 修改
        desktop/core/src/store.rs。分页查询将拒绝嵌入空字符的过滤词，并提示过滤条件无效。
      </p>
      <code>filter.len() &gt; 512 || filter.contains('\0')</code>
    </div>
    <div
      v-if="
        (batch && card.phase === 'checking') ||
        ['review', 'change_review', 'starting', 'running', 'waiting'].includes(
          card.phase,
        )
      "
      class="actions"
    >
      <button
        v-if="card.codex && !card.native && card.phase === 'change_review'"
        data-apply
        :disabled="paused || pending || stale || expired"
        @click="decide('apply_filter_change')"
      >
        应用这一处修改
      </button>
      <button
        v-if="card.phase === 'review'"
        data-approve
        class="primary"
        :disabled="paused || pending || stale || expired || missingTask"
        @click="decide('approve_proposal')"
      >
        {{
          stale
            ? "等待核对"
            : card.dsh_api
              ? "授权本次 DSH API 调用"
              : card.codex && !card.native
                ? "允许本次运行"
                : card.prompt
                  ? "发送本次任务"
                  : "允许本次验证"
        }}
      </button>
      <button
        data-stop
        class="outline"
        :disabled="pending"
        @click="decide('stop_proposal')"
      >
        <Square />{{
          card.phase === "review"
            ? "拒绝本次请求"
            : card.phase === "change_review"
              ? "不写入"
              : "停止受托任务"
        }}
      </button>
    </div>
    <button
      v-if="card.phase === 'stopped_pending'"
      class="outline"
      data-sync
      :disabled="pending || stale"
      @click="decide('sync_stop')"
    >
      核对停止回执
    </button>
    <p v-if="failed" role="alert">
      操作未确认，请核对最新状态。也可以从托盘停止任务。
    </p>
    <details v-if="!stale && card.activity?.length">
      <summary>本次任务活动 · {{ card.activity.length }} 条</summary>
      <p v-if="card.activity[0].number > 1">仅显示最近 32 条状态变化。</p>
      <ol :start="card.activity[0].number">
        <li v-for="step in card.activity" :key="step.number">
          <time
            v-if="step.at_ms != null"
            :datetime="new Date(step.at_ms).toISOString()"
            >{{
              new Date(step.at_ms).toLocaleTimeString("zh-CN", {
                hour12: false,
              })
            }}</time
          >
          <span v-else>时间未知</span>
          {{ taskMessage(step.phase, card.native) }}
        </li>
      </ol>
    </details>
  </section>
</template>
<style scoped>
details {
  margin-top: 12px;
}
summary {
  cursor: pointer;
  color: #6142b8;
}
ol {
  max-height: 210px;
  overflow: auto;
  line-height: 1.9;
}
li time,
li span {
  font-variant-numeric: tabular-nums;
  margin-right: 12px;
  color: #625a73;
}
.proposal {
  padding: 18px 22px;
  margin: 20px clamp(22px, 4vw, 62px) 0 calc(200px + clamp(22px, 4vw, 62px));
  border-left: 4px solid #6142b8;
}
.summary,
.actions,
.binding {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
.binding,
.actions {
  margin-top: 12px;
}
.binding span {
  font-size: 13px;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}
.summary svg {
  color: #6142b8;
}
.proposal[data-phase="unknown"] {
  border-left-color: #995621;
}
</style>
<style scoped>
.task-text {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  max-height: 34vh;
  overflow: auto;
  flex-basis: 100%;
  user-select: text;
  unicode-bidi: plaintext;
}
</style>
