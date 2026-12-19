<script setup lang="ts">
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { ShieldCheck, Square } from "@lucide/vue";
const messages = {
  checking: "核对本机组件与设备授权…",
  waiting: "等待 Hub 发送受托任务",
  review: "请核对本次请求",
  starting: "正在复核授权并启动",
  running: "正在运行",
  change_review: "提案已核验，请确认是否写入",
  applying: "正在复核工作树并应用修改",
  applied: "已核对文件改动，尚待测试和验收",
  stopping: "正在停止，等待确认进程退出",
  reconciling: "正在核对 Hub 回执",
  declined: "已拒绝本次任务",
  withdrawn: "已停止等待，租约已撤回",
  stopped_pending: "本机进程已退出，Hub 停止回执待同步。",
  stopped: "已确认进程退出，停止回执已送达",
  proposed: "单轮提案已送达，未应用更改",
  unknown: "结果待核对。请保留本机记录，勿重复派发。",
};
export type Proposal = {
  codex?: boolean;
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
};
const props = defineProps<{
  card: Proposal;
  paused: boolean;
  batch?: boolean;
}>();
const name = computed(() => {
  const c = props.card;
  if (!c.native) return c.codex ? "Codex" : "DSH";
  return c.codex
    ? "Codex 0.175.0"
    : c.agy
      ? "Antigravity CLI 1.5.26"
      : "DSH 0.3.0-rc.2";
});
const emit = defineEmits<{ refresh: [] }>();
const pending = ref(false),
  failed = ref(false);
async function decide(
  action:
    "approve_proposal" | "apply_filter_change" | "stop_proposal" | "sync_stop",
) {
  if (pending.value) return;
  pending.value = true;
  failed.value = false;
  try {
    const result = props.batch
      ? await invoke("batch_action", { action, request: props.card.request })
      : await invoke(action, {
          request: props.card.request,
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
  <section class="proposal" aria-label="本次受托任务" :data-phase="card.phase">
    <div class="summary">
      <ShieldCheck /><strong
        >受托任务 · {{ card.ticket ? name : "核对中" }}</strong
      ><span role="status">{{
        card.native && card.phase === "proposed"
          ? "已向 Hub 发送完成回执"
          : messages[card.phase]
      }}</span>
    </div>
    <div v-if="card.ticket" class="binding">
      <span>项目 {{ card.project }}</span
      ><span>工单 {{ card.ticket }} · 版本 {{ card.revision }}</span
      ><span>请求 {{ card.request }}</span>
    </div>
    <p v-if="card.phase === 'review' && card.native">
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
    <p v-else-if="card.phase === 'review' && card.codex">
      使用本机 Codex 已有登录，向模型发送一次固定的 Rust
      过滤条件编程题。只读运行，不发送项目文件。写入独立工作树前需再次确认。
    </p>
    <p v-else-if="card.phase === 'review'">
      仅运行一次本机验证，使用临时目录、合成身份和本机模型。不会修改项目文件。Hub
      只接收执行状态与回执。
    </p>
    <pre v-if="card.prompt && card.phase === 'review'" class="task-text">{{
      card.prompt
    }}</pre>
    <pre
      v-if="(card.text_task || card.prompt) && card.phase === 'proposed'"
      class="task-text"
      >{{ card.answer }}</pre>
    <p
      v-else-if="
        card.native && card.phase === 'proposed' && card.answer != null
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
        v-if="card.codex && card.phase === 'change_review'"
        data-apply
        :disabled="paused || pending"
        @click="decide('apply_filter_change')"
      >
        应用这一处修改
      </button>
      <button
        v-if="card.phase === 'review'"
        data-approve
        class="primary"
        :disabled="paused || pending"
        @click="decide('approve_proposal')"
      >
        {{
          card.dsh_api
            ? "授权本次 DSH API 调用"
            : card.codex && !card.native
              ? "允许本次只读运行"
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
      :disabled="pending"
      @click="decide('sync_stop')"
    >
      核对停止回执
    </button>
    <p v-if="failed" role="alert">
      操作未确认，请核对最新状态。也可以从托盘停止任务。
    </p>
  </section>
</template>
<style scoped>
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
