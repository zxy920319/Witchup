<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { ref, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{ generation: number }>();
const fields = {
  decision: "判断",
  evidence: "依据",
  limits: "局限",
  next: "建议",
};
type Answer = Record<keyof typeof fields, string>;
const errors: Record<string, string> = {
  settings: "请先在设备与权限中保存本机解释配置。",
  route:
    "请核对协议与路径。密钥只可用于 HTTPS，匿名 HTTP 仅支持 127.0.0.1 或 localhost。",
  samples: "请等到至少有 3 条有效 CPU 读数。",
  changed: "授权、配置或期限已变化，本次结果已丢弃。",
  login: "账号验证失败，请在所选命令行工具中重新登录。",
  offline: "无法连接模型服务，请检查网络后重试。",
  timeout: "模型响应超时，请稍后重试。",
  length: "输入超出命令行限制，请缩小分析范围。",
  credential: "请在 Windows 凭据管理器核对本用途和版本的普通凭据。",
  denied: "已取消，未发送数据。",
  busy: "已有模型请求进行中。",
  truncated: "模型回复被截断，请提高输出上限或更换模型。",
  fields: "模型回复缺少有效字段，或单项超过 500 字。",
  invalid: "返回内容不符合解释格式。",
  provider: "未取得结果，请核对服务、凭据和超时设置。",
};
const request = ref<number>();
const message = ref("");
const answer = ref<Answer>();
let timer: ReturnType<typeof setTimeout> | undefined;
function cancel() {
  clearTimeout(timer);
  const id = request.value;
  request.value = undefined;
  answer.value = undefined;
  if (id !== undefined)
    void invoke("cancel_cpu", {
      generation: props.generation,
      request: id,
    }).catch(() => {});
  message.value = "";
}
onUnmounted(cancel);
async function explain() {
  if (request.value !== undefined) return;
  cancel();
  const id = crypto.getRandomValues(new Uint32Array(1))[0];
  request.value = id;
  message.value = "等待本机确认或模型回复";
  try {
    const result = await invoke<Answer>("explain_cpu", {
      generation: props.generation,
      request: id,
    });
    if (request.value !== id) return;
    answer.value = result;
    message.value = "";
    timer = setTimeout(cancel, 600000);
  } catch (e) {
    if (request.value === id)
      message.value = errors[String(e)] ?? errors.provider;
  } finally {
    if (request.value === id) request.value = undefined;
  }
}
</script>
<template>
  <section>
    <button class="outline" v-if="request === undefined" @click="explain">{{ tr(' 解释本机 CPU 趋势 ') }}</button>
    <button v-if="answer || request !== undefined" @click="cancel">
      {{ answer ? tr('清除解释') : tr('取消等待') }}
    </button>
    <p class="meta">{{ tr(' 仅本次汇总最近最多 30 条 CPU 读数，发送前在本机确认。取消等待无法撤回已发送的数据。 ') }}</p>
    <p role="status" v-if="message">{{ displayMessage(message) }}</p>
    <dl v-if="answer">
      <template v-for="(label, key) in fields" :key="key"
        ><dt>{{ displayMessage(label) }}</dt>
        <dd>{{ answer[key] }}</dd></template
      >
    </dl>
  </section>
</template>
