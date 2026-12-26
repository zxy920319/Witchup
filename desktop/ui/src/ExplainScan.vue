<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{
  id?: number;
  started?: number;
  status?: string;
  review?: boolean;
}>();
type Endpoint = { protocol: "ollama" | "compatible"; port: number };
type Config = { name: string; timeout: number; endpoint: Endpoint };
type Menu = { names: string[]; generation: number };
type Stats = {
  generation: number;
  facts: {
    Inventory: {
      files: number;
      bytes: number;
      allocated: number | null;
      errors: number;
      links: number;
      excluded: number;
      offline: number;
    };
  };
};
type Reply = {
  decision: string;
  evidence: string;
  limits: string;
  next: string;
};
const endpoints: Endpoint[] = [
  { protocol: "ollama", port: 11434 },
  ...[1234, 11434, 8080].map((port) => ({
    protocol: "compatible" as const,
    port,
  })),
];
const server = ref(0),
  timeout = ref(60),
  index = ref(-1),
  question = ref(""),
  error = ref(""),
  busy = ref(false);
const chosen = ref<Config | null>(null),
  menu = ref<Menu>(),
  sample = ref<Stats>(),
  turns = ref<{ question: string; answer: Reply }[]>([]);
let turn = 0,
  timer = 0,
  opened = false;
function clear() {
  ++turn;
  clearTimeout(timer);
  busy.value = false;
  menu.value = undefined;
  index.value = -1;
  sample.value = undefined;
  question.value = "";
  error.value = "";
  turns.value = [];
  if (opened) void Promise.resolve(invoke("close_explanation")).catch(() => {});
}
function set(config: Config | null) {
  chosen.value = config;
  if (config) {
    timeout.value = config.timeout;
    server.value = Math.max(
      0,
      endpoints.findIndex(
        (e) =>
          e.port === config.endpoint.port &&
          e.protocol === config.endpoint.protocol,
      ),
    );
  }
}
async function load(kind: string, id?: number, started?: number) {
  if (busy.value) return;
  const token = ++turn;
  if (kind === "models") {
    menu.value = undefined;
    index.value = -1;
  }
  const prompt = question.value.trim();
  busy.value = true;
  error.value = "";
  try {
    const request =
      kind === "config"
        ? { kind }
        : kind === "models"
          ? { kind, endpoint: endpoints[server.value] }
          : kind === "save"
            ? {
                kind,
                generation: menu.value?.generation,
                index: index.value,
                timeout: timeout.value,
              }
            : kind === "select"
              ? { kind, id }
              : {
                  kind,
                  generation: sample.value?.generation,
                  question: prompt,
                };
    const result = await invoke<Config | Menu | Stats | Reply | null>(
      "explain_local",
      { request: props.review ? { ...request, purpose: "review" } : request },
    );
    if (turn !== token) return;
    if (result === null && kind !== "config") {
      error.value = "已取消。";
      return;
    }
    if (kind === "config" || kind === "save") {
      set(result as Config | null);
      menu.value = undefined;
      index.value = -1;
    } else if (kind === "models") {
      menu.value = result as Menu;
      index.value = -1;
      if (!menu.value.names.length)
        error.value = "没有可用本地模型。不会下载模型或转到云端。";
    } else if (kind === "select") {
      sample.value = result as Stats;
      timer = window.setTimeout(
        () => {
          clear();
          error.value = "统计已过期，请重新扫描。";
        },
        Math.max(0, ((started ?? 0) + 600) * 1000 - Date.now()),
      );
    } else {
      turns.value = [
        ...turns.value,
        { question: prompt, answer: result as Reply },
      ].slice(-3);
      question.value = "";
    }
  } catch {
    if (token === turn && kind === "save") {
      menu.value = undefined;
      index.value = -1;
    }
    if (token === turn)
      error.value =
        kind === "select"
          ? "需要十分钟内的最新完整扫描和已保存的模型。"
          : kind === "ask"
            ? "未取得有效回答。请核对快照、模型和服务后重试，或清空后重新选择。"
            : "无法确认设置或读取本机服务。请检查端口、模型及是否要求认证。不会借用其他工具的密钥。";
  } finally {
    if (token === turn) busy.value = false;
  }
}
function toggle(e: Event) {
  const open = (e.currentTarget as HTMLDetailsElement).open;
  if (open) {
    opened = true;
    void load("config");
  } else {
    clear();
    opened = false;
  }
}
function hide() {
  if (document.hidden) clear();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  clear();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <details data-explain @toggle="toggle">
    <summary>{{ review ? tr('本机审核模型设置') : tr('解释这次盘点') }}</summary>
    <p v-if="review">{{ tr(' 单独选择工单审核用的本机模型。查询列表不会发送工单。每次审核前仍需确认，不能沿用盘点解释的授权。 ') }}</p>
    <p v-else>{{ tr(' 仅连接本机回环服务，不借用登录凭据。只发送汇总数字、问题和最近三轮问答。不会发送文件名或文件原文。GPU 状态未知，不据此判断能否推理。 ') }}</p>
    <p v-if="chosen">{{ tr(' 当前{0}模型 · {1} · 127.0.0.1 端口 {2} · {3} 秒 ', review ? tr('审核') : tr('解释'), chosen.name, chosen.endpoint.port, chosen.timeout) }}</p>
    <template v-if="!sample">
      <div class="fields">
        <select
          v-model="server"
          :aria-label="review ? tr('本机审核服务') : tr('本机解释服务')"
          @change="clear"
          :disabled="busy"
        >
          <option v-for="(e, i) in endpoints" :key="i" :value="i">
            {{ e.protocol === "ollama" ? "Ollama" : tr('OpenAI 兼容') }} ·
            {{ e.port }}
          </option>
        </select>
        <button
          class="outline"
          data-models
          :disabled="busy"
          @click="load('models')"
        >{{ tr(' 刷新{0}模型 ', review ? tr('审核') : tr('解释')) }}</button>
      </div>
      <div class="fields" v-if="menu?.names.length">
        <select
          v-model="index"
          :aria-label="review ? tr('审核模型') : tr('解释模型')"
          :disabled="busy"
        >
          <option :value="-1" disabled>{{ tr('选择本机模型') }}</option>
          <option v-for="(name, i) in menu.names" :key="i" :value="i">
            {{ name }}
          </option>
        </select>
        <label
          >{{ tr('超时秒数 ') }}<input
            type="number"
            min="5"
            max="120"
            v-model.number="timeout"
            :disabled="busy"
        /></label>
        <button
          class="outline"
          data-save-provider
          :disabled="
            busy ||
            index < 0 ||
            !Number.isInteger(timeout) ||
            timeout < 5 ||
            timeout > 120
          "
          @click="load('save')"
        >{{ tr(' 保存{0}设置 ', review ? tr('审核') : tr('解释')) }}</button>
        <button
          class="outline"
          :disabled="busy"
          @click="
            clear();
            set(chosen);
          "
        >{{ tr(' 取消 ') }}</button>
      </div>
      <button
        v-if="
          !review &&
          chosen &&
          !menu &&
          chosen.endpoint.port === endpoints[server]?.port &&
          chosen.endpoint.protocol === endpoints[server]?.protocol
        "
        data-select-facts
        :disabled="busy || status !== 'complete'"
        @click="load('select', id, started)"
      >{{ tr(' 核对这次盘点的统计 ') }}</button>
    </template>
    <template v-else>
      <p>{{ tr(' 文件 {0} · 逻辑字节 {1} · 分配字节 {2} · 排除 {3} · 链接 {4} · 离线 {5} · 错误 {6}', sample.facts.Inventory.files, sample.facts.Inventory.bytes, sample.facts.Inventory.allocated ?? tr('未知'), sample.facts.Inventory.excluded, sample.facts.Inventory.links, sample.facts.Inventory.offline, sample.facts.Inventory.errors) }}
      </p>
      <article v-for="(turn, i) in turns" :key="i">
        <strong>{{ turn.question }}</strong>
        <p>{{ tr('是否需要处理 · {0}', displayMessage(turn.answer.decision)) }}</p>
        <p>{{ tr('依据 · {0}', turn.answer.evidence) }}</p>
        <p>{{ tr('未知项 · {0}', turn.answer.limits) }}</p>
        <p>{{ tr('下一步 · {0}', turn.answer.next) }}</p>
      </article>
      <textarea
        v-model="question"
        maxlength="600"
        :disabled="busy"
        :aria-label="tr('盘点问题')"
        :placeholder="tr('例如，哪些统计会影响结果的完整性？请勿填写密钥或私人内容。')"
      />
      <button
        data-ask
        :disabled="busy || !question.trim() || question.length > 600"
        @click="load('ask')"
      >
        {{ turns.length ? tr('追问') : tr('请求解释') }}
      </button>
      <button class="outline" data-clear-answer @click="clear">{{ tr(' 清空并结束 ') }}</button>
    </template>
    <p v-if="busy || error" role="status">
      {{ busy ? tr('等待确认或本机服务响应…') : displayMessage(error) }}
    </p>
  </details>
</template>
<style scoped>
details {
  padding: 14px;
  background: #f7f6fb;
  border-radius: 10px;
  margin: 12px 0;
  overflow-wrap: anywhere;
}
summary {
  font-weight: 600;
  cursor: pointer;
}
.fields {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-bottom: 12px;
}
select {
  max-width: 100%;
}
input {
  width: 80px;
}
textarea {
  width: 100%;
  display: block;
  min-height: 70px;
  margin: 10px 0;
  padding: 10px;
  border: 1px solid #c8c3d6;
  border-radius: 6px;
}
article {
  border-left: 3px solid #8a73b5;
  background: white;
  padding: 10px;
  margin: 8px 0;
}
</style>
