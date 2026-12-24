<script setup lang="ts">
import { invoke } from "@tauri-apps/api/core";
import { onMounted, onUnmounted, ref } from "vue";
type Preference = {
  protocol: "open_ai_compatible" | "ollama" | "codex" | "dsh";
  endpoint: string;
  model: string;
  timeout_seconds: number;
  credential: "anonymous" | "protected_slot";
};
type Saved = {
  slot?: string | null;
  revision: number;
  preference: Preference | null;
  invalid: boolean;
};
const props = defineProps<{
  initialPurpose?: "default" | "explain" | "ticket_review";
}>();
const emit = defineEmits<{ changed: [] }>();
onMounted(() => {
  if (props.initialPurpose) {
    purpose.value = props.initialPurpose;
    toggle();
  }
});
const purpose = ref<"default" | "explain" | "ticket_review">("default");
const blank = (): Preference => ({
  protocol: "ollama",
  endpoint: "",
  model: "",
  timeout_seconds: 30,
  credential: "anonymous",
});
const draft = ref(blank());
const available = ref<string[]>([]);
async function preset(port: number) {
  draft.value = {
    ...blank(),
    protocol: port === 11434 ? "ollama" : "open_ai_compatible",
    endpoint: "http://127.0.0.1:" + port + (port === 11434 ? "" : "/v1"),
  };
  available.value = [];
  const own = draft.value;
  const endpoint = own.endpoint;
  message.value = "正在检查本机模型…";
  try {
    const names = await invoke<string[]>("local_models", { port });
    if (draft.value !== own || own.endpoint !== endpoint) return;
    available.value = names;
    if (names.length === 1 && !own.model) own.model = names[0];
    message.value = names.length
      ? "找到 " + names.length + " 个模型。核对后保存即可使用。"
      : "服务已连接，未找到可用模型。";
  } catch {
    if (draft.value === own)
      message.value =
        "无法读取模型，请检查服务是否已启动，或手动填写地址和模型名。";
  }
}
const saved = ref<Saved>();
const busy = ref(false);
const message = ref("");
const expanded = ref(false);
let attempt = 0;
onUnmounted(() => {
  ++attempt;
});
function toggle() {
  expanded.value = !expanded.value;
  if (expanded.value && !saved.value) void sync("read");
}
// Reject credentials and noncanonical routes before IPC. The native store
// independently enforces the same endpoint rules.
function supportedEndpoint(value: string) {
  if (!value || value.length > 512 || /[^\x21-\x7e]|[@?#\\%]/.test(value))
    return false;
  try {
    const url = new URL(value);
    const local =
      url.hostname === "localhost" ||
      url.hostname === "[::1]" ||
      /^127(?:\.\d{1,3}){3}$/.test(url.hostname);
    return (
      (url.protocol === "https:" || (url.protocol === "http:" && local)) &&
      url.port !== "0" &&
      (url.href === value || url.href === value + "/") &&
      ["/", "/v1", "/v1/", "/api", "/api/"].includes(url.pathname)
    );
  } catch {
    return false;
  }
}
async function sync(action: "read" | "save" | "clear") {
  if (busy.value) return;
  const expected = saved.value?.revision;
  if (action !== "read" && expected == null) return;
  const preference = {
    ...draft.value,
    model: draft.value.model.trim(),
    endpoint: draft.value.endpoint.trim(),
  };
  if (
    action === "save" &&
    (!/^[a-z0-9._:/-]{1,160}$/i.test(preference.model) ||
      /(^|[/:])sk-/i.test(preference.model) ||
      !supportedEndpoint(preference.endpoint) ||
      !Number.isInteger(preference.timeout_seconds) ||
      preference.timeout_seconds < 1 ||
      preference.timeout_seconds > 300)
  ) {
    message.value = "请检查模型、地址和超时。不要在地址或模型名中填写密钥。";
    return;
  }
  const token = ++attempt;
  busy.value = true;
  message.value = "";
  if (action === "read") {
    available.value = [];
    saved.value = undefined;
    draft.value = blank();
  }
  let deadline = 0;
  try {
    const request =
      action === "read"
        ? invoke<Saved>("model_settings_read", { purpose: purpose.value })
        : invoke<Saved>("model_settings_update", {
            purpose: purpose.value,
            expected,
            edit: action === "save" ? { action, preference } : { action },
          });
    const result = await Promise.race([
      request,
      new Promise<never>((_, reject) => {
        deadline = window.setTimeout(reject, 6000);
      }),
    ]);
    if (token !== attempt) return;
    saved.value = result;
    if (action !== "read") emit("changed");
    draft.value =
      result.preference &&
      result.preference.protocol !== "codex" &&
      result.preference.protocol !== "dsh"
        ? { ...result.preference }
        : blank();
    if (action !== "read")
      message.value =
        action === "save"
          ? "配置已保存在本机，尚未验证连接。"
          : "已清除本机配置。";
  } catch {
    if (token === attempt) {
      available.value = [];
      saved.value = undefined;
      draft.value = blank();
      message.value =
        action === "read"
          ? "配置读取失败，请重试。"
          : "未确认更改。请重新读取后核对本机版本。";
    }
  } finally {
    clearTimeout(deadline);
    if (token === attempt) busy.value = false;
  }
}
</script>
<template>
  <section class="model-settings">
    <button
      class="outline"
      type="button"
      v-if="!initialPurpose"
      data-model-settings
      :aria-expanded="expanded"
      aria-controls="model-preferences"
      @click="toggle"
    >
      模型连接设置 · {{ expanded ? "收起" : "展开" }}
    </button>
    <div v-if="expanded" id="model-preferences">
      <p>
        保存会替换所选用途的配置。清除单独配置即可跟随默认
        AI。请确认服务不会转发到其他地方。
      </p>
      <fieldset :disabled="busy">
        <label
          >用途<select data-purpose v-model="purpose" @change="sync('read')">
            <option value="default">默认模型</option>
            <option value="explain">本机解释</option>
            <option value="ticket_review">工单审核</option>
          </select></label
        >
        <span v-if="saved?.invalid" role="alert"
          >原配置未通过检查，内容已隐藏。请清除或重新填写。</span
        >
        <span v-else>{{
          saved?.preference
            ? "已保存 · 版本 " + saved.revision
            : purpose === "default"
              ? "尚无已确认配置"
              : "跟随默认模型"
        }}</span>
        <template v-if="saved">
          <div class="tools wide">
            <button type="button" class="outline" @click="preset(11434)">
              Ollama
            </button>
            <button type="button" class="outline" @click="preset(8080)">
              llama.cpp
            </button>
            <button type="button" class="outline" @click="preset(1234)">
              LM Studio
            </button>
          </div>
          <label
            >模型名<input
              data-model
              list="available-models"
              autocomplete="off"
              maxlength="160"
              spellcheck="false"
              v-model="draft.model"
              placeholder="填写模型标识"
          /></label>
          <datalist id="available-models">
            <option v-for="name in available" :key="name" :value="name" />
          </datalist>
          <details
            class="wide"
            :open="!initialPurpose || draft.credential === 'protected_slot'"
          >
            <summary>自定义服务地址、协议和凭据</summary>
            <label
              >协议<select data-protocol v-model="draft.protocol">
                <option value="ollama">Ollama 原生</option>
                <option value="open_ai_compatible">OpenAI 兼容</option>
              </select></label
            >
            <label
              >超时（秒）<input
                type="number"
                data-timeout
                min="1"
                max="300"
                v-model.number="draft.timeout_seconds"
            /></label>
            <label class="wide"
              >服务地址<input
                data-endpoint
                autocomplete="off"
                spellcheck="false"
                maxlength="512"
                v-model="draft.endpoint"
                placeholder="http://127.0.0.1:11434"
            /></label>
            <p class="wide">
              使用 HTTPS 或本机回环 HTTP。支持根地址、/v1 和
              /api。请勿填写密钥。回环地址仍可能代理外发。
            </p>
            <label
              >凭据<select data-credential v-model="draft.credential">
                <option value="anonymous">不使用密钥</option>
                <option value="protected_slot">本用途受保护凭据槽</option>
              </select></label
            >
            <p v-if="draft.credential === 'protected_slot'" class="wide">
              保存后，在 Windows
              凭据管理器添加普通凭据。用下方已保存的名称作为地址，将密钥填入密码栏。仅支持
              HTTPS。更改配置后需重新绑定，旧凭据请在 Windows 中删除。
            </p>
            <p v-if="saved.slot" class="wide">
              已保存的凭据名称
              <code style="overflow-wrap: anywhere; user-select: all">{{
                saved.slot
              }}</code>
            </p>
          </details>
        </template>
        <div class="tools wide">
          <button
            v-if="saved"
            class="primary"
            data-save-profile
            @click="sync('save')"
          >
            保存本机配置
          </button>
          <button class="outline" data-read-profile @click="sync('read')">
            重新读取
          </button>
          <button
            v-if="saved?.preference || saved?.invalid"
            data-clear-profile
            @click="sync('clear')"
          >
            清除此用途配置
          </button>
        </div>
      </fieldset>
      <p role="status" v-if="busy || message">
        {{ busy ? "正在核对本机配置…" : message }}
      </p>
    </div>
  </section>
</template>
<style scoped>
.model-settings {
  margin-top: 16px;
}
fieldset {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
  border: 0;
  padding: 8px 0;
  align-items: end;
  min-width: 0;
}
label {
  display: grid;
  gap: 4px;
  font-size: 14px;
}
input,
select {
  min-width: 0;
  width: 100%;
  height: 38px;
  font: inherit;
  border: 1px solid #baafc9;
  border-radius: 7px;
  background: white;
  color: #211a30;
  padding: 6px 8px;
}
.wide {
  grid-column: 1/-1;
}
.tools {
  flex-wrap: wrap;
}
p,
span {
  margin: 8px 0;
  color: #595168;
  font-size: 14px;
}
@media (max-width: 550px) {
  fieldset {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
