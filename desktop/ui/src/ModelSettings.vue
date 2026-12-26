<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import ModelChange from "./ModelChange.vue";
const change = ref<InstanceType<typeof ModelChange>>();
import { invoke } from "@tauri-apps/api/core";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Info,
  KeyRound,
  LoaderCircle,
  RefreshCw,
  Save,
  ShieldCheck,
  Terminal,
  Trash2,
} from "@lucide/vue";
import {
  computed,
  nextTick,
  onMounted,
  onUnmounted,
  ref,
  useId,
} from "vue";

type EditableProtocol = "open_ai_compatible" | "ollama";
type ManagedProtocol = "codex" | "dsh" | "agy" | "grok" | "codebuddy";
type Protocol = EditableProtocol | ManagedProtocol;
type Preference = {
  protocol: Protocol;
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
type Purpose = "default" | "explain" | "ticket_review";
type Preset = {
  label: string;
  port: number;
  protocol: EditableProtocol;
  endpoint: string;
  meta: string;
};
type FeedbackKind = "info" | "success" | "error";

const props = defineProps<{ followers?: string; initialPurpose?: Purpose }>();
const emit = defineEmits<{ changed: []; "manage-tools": [] }>();

const instance = useId().replace(/[^a-zA-Z0-9_-]/g, "");
const id = (name: string) => `ms-${instance}-${name}`;
const ids = {
  preferences: id("preferences"),
  available: id("available"),
  purpose: id("purpose"),
  model: id("model"),
  modelPick: id("model-pick"),
  endpoint: id("endpoint"),
  protocol: id("protocol"),
  timeout: id("timeout"),
  credential: id("credential"),
  modelHint: id("model-hint"),
  modelError: id("model-error"),
  endpointHint: id("endpoint-hint"),
  endpointError: id("endpoint-error"),
  protocolError: id("protocol-error"),
  timeoutError: id("timeout-error"),
};

const purposes = [
  {
    value: "default",
    label: "默认模型",
    hint: "未单独指定的用途使用。",
  },
  {
    value: "explain",
    label: "本机分析",
    hint: "仅用于本机分析。",
  },
  {
    value: "ticket_review",
    label: "工单审核",
    hint: "仅用于工单审核。",
  },
] as const;

const presets: Preset[] = [
  {
    label: "Ollama",
    port: 11434,
    protocol: "ollama",
    endpoint: "http://127.0.0.1:11434",
    meta: "本机 · 11434",
  },
  {
    label: "llama.cpp",
    port: 8080,
    protocol: "open_ai_compatible",
    endpoint: "http://127.0.0.1:8080/v1",
    meta: "本机 · 8080",
  },
  {
    label: "LM Studio",
    port: 1234,
    protocol: "open_ai_compatible",
    endpoint: "http://127.0.0.1:1234/v1",
    meta: "本机 · 1234",
  },
];

const blank = (): Preference => ({
  protocol: "ollama",
  endpoint: "",
  model: "",
  timeout_seconds: 30,
  credential: "anonymous",
});

const purpose = ref<Purpose>("default");
const draft = ref<Preference>(blank());
const saved = ref<Saved>();
const expanded = ref(false);
const busy = ref(false);
const busyAction = ref<"read" | "save" | "clear" | null>(null);
const message = ref("");
const messageKind = ref<FeedbackKind>("info");
const available = ref<string[]>([]);
const probingPort = ref<number | null>(null);
const probeMessage = ref("");
const probeKind = ref<FeedbackKind>("info");
const submitAttempted = ref(false);
const root = ref<HTMLElement | null>(null);
const advancedOpen = ref(!props.initialPurpose);
let attempt = 0;
let probeAttempt = 0;
let initialFocusPending = false;

onMounted(() => {
  if (props.initialPurpose) {
    initialFocusPending = true;
    purpose.value = props.initialPurpose;
    toggle();
  }
});

onUnmounted(() => {
  ++attempt;
  ++probeAttempt;
});

const purposeMeta = computed(
  () => purposes.find((item) => item.value === purpose.value) ?? purposes[0],
);

const managed = computed(() => {
  const preference = saved.value?.preference;
  return preference && isManagedProtocol(preference.protocol) ? preference : null;
});

const managedProvider = computed(() => {
  switch (managed.value?.protocol) {
    case "codex":
      return "Codex（OpenAI）";
    case "dsh":
      return "DeepSeek Harness（DeepSeek）";
    case "agy":
      return "Antigravity（Google）";
    case "grok":
      return "Grok（xAI）";
    case "codebuddy":
      return "CodeBuddy（腾讯）";
    default:
      return "";
  }
});

const stateText = computed(() => {
  const current = saved.value;
  if (!current) return busy.value ? "正在核对配置" : "读取失败，请重试";
  if (current.invalid) return "原配置需要检查";
  if (current.preference) return "已保存 · 版本 " + current.revision;
  return purpose.value === "default" ? "尚无已确认配置" : "跟随默认模型";
});

const scopeNotice = computed(() => {
  const scope =
    purpose.value === "default"
      ? "保存会替换默认模型的配置；清除后需要重新选择默认 AI。"
      : `保存只会替换「${purposeMeta.value.label}」的单独配置；清除后，此用途跟随默认模型。`;
  return `配置只保存在这台电脑上。${scope} ${purpose.value === "default" && props.followers ? props.followers + "。" : ""}更改可能使未完成的结果失效。 请确认服务不会把内容转发到其他地方。`;
});

function isManagedProtocol(protocol: Protocol): protocol is ManagedProtocol {
  return ["codex", "dsh", "agy", "grok", "codebuddy"].includes(protocol);
}

function isPresetActive(port: number) {
  const item = presets.find((preset) => preset.port === port);
  return (
    !!item &&
    item.protocol === draft.value.protocol &&
    item.endpoint === draft.value.endpoint.trim()
  );
}

function invalidateProbe() {
  ++probeAttempt;
  probingPort.value = null;
  available.value = [];
  probeMessage.value = "";
}

function describeForInput(hintId: string, errorId: string, invalid: boolean) {
  return invalid ? `${hintId} ${errorId}` : hintId;
}

function validModel(value: string) {
  const model = value.trim();
  return (
    /^[a-z0-9._:/-]{1,160}$/i.test(model) && !/(^|[/:])sk-/i.test(model)
  );
}

function validProtocol(value: Protocol): value is EditableProtocol {
  return value === "ollama" || value === "open_ai_compatible";
}

function validTimeout(value: number) {
  return Number.isInteger(value) && value >= 1 && value <= 300;
}

const modelInvalid = computed(
  () => submitAttempted.value && !validModel(draft.value.model),
);
const endpointInvalid = computed(
  () =>
    submitAttempted.value && !supportedEndpoint(draft.value.endpoint),
);
const timeoutInvalid = computed(
  () =>
    submitAttempted.value &&
    !validTimeout(draft.value.timeout_seconds),
);
const protocolInvalid = computed(
  () => submitAttempted.value && !validProtocol(draft.value.protocol),
);
const showModelPicker = computed(
  () =>
    available.value.length > 1 ||
    (available.value.length === 1 &&
      draft.value.model !== available.value[0]),
);

function onEdit() {
  if (!submitAttempted.value) return;
  submitAttempted.value = false;
  if (messageKind.value === "error") message.value = "";
}

function onAdvancedToggle(event: Event) {
  advancedOpen.value = (event.currentTarget as HTMLDetailsElement).open;
}

async function changePurpose() {
  const hadFocus =
    document.activeElement ===
    root.value?.querySelector<HTMLElement>("[data-purpose]");
  await sync("read");
  if (!hadFocus) return;
  await nextTick();
  root.value
    ?.querySelector<HTMLElement>("[data-purpose]")
    ?.focus({ preventScroll: true });
}

async function preset(port: number) {
  if (busy.value) return;
  const item = presets.find((candidate) => candidate.port === port);
  if (!item) return;
  const own: Preference = {
    ...blank(),
    protocol: item.protocol,
    endpoint: item.endpoint,
  };
  const connection = own.protocol + "\n" + own.endpoint;
  const sequence = ++probeAttempt;
  submitAttempted.value = false;
  draft.value = own;
  const current = draft.value;
  available.value = [];
  probingPort.value = port;
  probeKind.value = "info";
  probeMessage.value = "正在检查本机模型…";
  try {
    const names = await invoke<string[]>("local_models", { port });
    if (
      sequence !== probeAttempt ||
      current.protocol + "\n" + current.endpoint !== connection
    )
      return;
    available.value = Array.isArray(names) ? names : [];
    if (available.value.length === 1 && !current.model) {
      current.model = available.value[0];
      probeMessage.value = "已发现并填入模型：" + available.value[0];
    } else if (available.value.length) {
      probeMessage.value =
        "已发现 " + available.value.length + " 个模型，可从下方列表选择。";
    } else {
      probeMessage.value =
        "服务已连接，未发现可用模型。可直接填写模型名。";
    }
    probeKind.value = available.value.length ? "success" : "info";
  } catch {
    if (sequence === probeAttempt) {
      probeKind.value = "error";
      probeMessage.value =
        "无法读取模型。请确认服务已启动，或手动填写地址和模型名。";
    }
  } finally {
    if (sequence === probeAttempt) probingPort.value = null;
  }
}

function pickModel(event: Event) {
  const select = event.target as HTMLSelectElement;
  if (select.value) draft.value.model = select.value;
}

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
    (!validModel(preference.model) ||
      !validProtocol(preference.protocol) ||
      !supportedEndpoint(preference.endpoint) ||
      !validTimeout(preference.timeout_seconds))
  ) {
    submitAttempted.value = true;
    if (!validTimeout(preference.timeout_seconds)) advancedOpen.value = true;
    messageKind.value = "error";
    message.value =
      "请检查模型、地址和超时。不要在地址或模型名中填写密钥。";
    await nextTick();
    const invalid = root.value?.querySelector<HTMLElement>(
      '[aria-invalid="true"]',
    );
    if (invalid) {
      const field = invalid.closest<HTMLElement>(".model-field") ?? invalid;
      field.scrollIntoView?.({ block: "nearest", inline: "nearest" });
      invalid.focus({ preventScroll: true });
    }
    return;
  }
  const token = ++attempt;
  busy.value = true;
  busyAction.value = action;
  message.value = "";
  messageKind.value = "info";
  if (action === "read") {
    invalidateProbe();
    submitAttempted.value = false;
    saved.value = undefined;
    draft.value = blank();
  } else if (action === "clear") {
    invalidateProbe();
  }
  let deadline = 0;
  let focusAfterSync = "";
  try {
    const scope = purpose.value === "default" ? props.followers : purposeMeta.value.label;
    const impact = (action === "clear" ? "清除配置" : "保存 " + preference.model) + " · " + (scope || "默认 AI");
    const decision = action === "read" ? "idle" : await change.value?.review(purpose.value, impact);
    if (!decision || decision === "cancelled" || token !== attempt) return;
    const request = (acknowledged = false) =>
      action === "read"
        ? invoke<Saved>("model_settings_read", { purpose: purpose.value })
        : invoke<Saved | null>("model_settings_update", {
            ...(acknowledged ? { acknowledged } : {}),
            purpose: purpose.value,
            expected,
            edit: action === "save" ? { action, preference } : { action },
          });
    const update = (confirmed = false) => Promise.race([
      request(confirmed),
      new Promise<never>((_, reject) => {
        deadline = window.setTimeout(reject, 6000);
      }),
    ]);
    let result = await update(decision === "confirmed");
    if (token !== attempt) return;
    if (result === null && action !== "read") {
      clearTimeout(deadline);
      if (!(await change.value?.confirm(impact))) return;
      if (token !== attempt) return;
      result = await update(true);
    }
    if (token !== attempt) return;
    if (!result) throw new Error("unconfirmed");
    saved.value = result;
    if (action !== "read") emit("changed");
    const editablePreference =
      result.preference && !isManagedProtocol(result.preference.protocol)
        ? result.preference
        : null;
    draft.value = editablePreference ? { ...editablePreference } : blank();
    advancedOpen.value =
      !props.initialPurpose ||
      editablePreference?.credential === "protected_slot";
    if (action !== "read") {
      submitAttempted.value = false;
      messageKind.value = "success";
      message.value =
        action === "save"
          ? "配置已保存在本机，尚未验证连接。"
          : "已清除本机配置。";
    } else if (initialFocusPending) {
      initialFocusPending = false;
      focusAfterSync = managed.value
        ? "[data-manage-tools]"
        : saved.value?.preference || saved.value?.invalid
          ? "[data-model]"
          : "[data-purpose]";
    }
  } catch {
    if (token === attempt) {
      invalidateProbe();
      available.value = [];
      saved.value = undefined;
      draft.value = blank();
      submitAttempted.value = false;
      if (action === "read" && initialFocusPending) {
        initialFocusPending = false;
        focusAfterSync = "[data-purpose]";
      }
      messageKind.value = "error";
      message.value =
        action === "read"
          ? "配置读取失败，请重试。"
          : "未确认更改。请重新读取后核对本机版本。";
    }
  } finally {
    clearTimeout(deadline);
    if (token === attempt) {
      busy.value = false;
      busyAction.value = null;
      if (focusAfterSync) {
        await nextTick();
        root.value
          ?.querySelector<HTMLElement>(focusAfterSync)
          ?.focus({ preventScroll: true });
      }
    }
  }
}
</script>

<template>
  <section
    ref="root"
    class="model-settings"
    :class="{ 'is-embedded': !!initialPurpose }"
    :aria-busy="busy || probingPort !== null ? 'true' : 'false'"
  >
    <button
      class="outline"
      type="button"
      v-if="!initialPurpose"
      data-model-settings
      :aria-expanded="expanded"
      :aria-controls="ids.preferences"
      @click="toggle"
    >{{ tr(' 模型连接设置 · {0}', expanded ? tr('收起') : tr('展开')) }}
    </button>
    <div v-if="expanded" :id="ids.preferences" class="model-preferences">
      <form class="model-form" novalidate @submit.prevent="sync('save')">
        <div class="model-scroll">
          <fieldset
            class="model-fieldset"
            :disabled="busy"
            @input="onEdit"
            @change="onEdit"
          >
            <legend class="model-visually-hidden">{{ tr('模型连接配置') }}</legend>
            <template v-if="!saved">
              <div class="model-load-context">
                <div class="model-field">
                  <label class="model-field-label" :for="ids.purpose"
                    >{{ tr('用途') }}</label
                  >
                  <select
                    :id="ids.purpose"
                    class="model-select"
                    data-purpose
                    v-model="purpose"
                    :disabled="busy"
                    @change="changePurpose"
                  >
                    <option
                      v-for="item in purposes"
                      :key="item.value"
                      :value="item.value"
                    >
                      {{ displayMessage(item.label) }}
                    </option>
                  </select>
                </div>
                <p class="model-state" :class="{ 'is-invalid': !busy }">
                  <LoaderCircle
                    v-if="busy"
                    class="model-spin"
                    aria-hidden="true"
                    :size="15"
                  />
                  <AlertTriangle
                    v-else
                    aria-hidden="true"
                    :size="15"
                  />
                  <span>{{ displayMessage(stateText) }}</span>
                </p>
              </div>
              <div class="model-loading" :class="{ 'is-busy': busy }">
                <LoaderCircle
                  v-if="busy"
                  class="model-spin"
                  aria-hidden="true"
                  :size="20"
                />
                <Info v-else aria-hidden="true" :size="20" />
                <span>{{ busy ? tr('正在核对本机配置…') : tr('暂时无法读取配置。请重新读取。') }}</span>
              </div>
            </template>
            <template v-else>
              <p v-if="!managed" class="model-notice">
                <ShieldCheck aria-hidden="true" :size="18" />
                <span>{{ displayMessage(scopeNotice) }}</span>
              </p>
              <p v-if="saved.invalid" class="model-alert" role="alert">
                <AlertTriangle aria-hidden="true" :size="17" />
                <span
                  ><b>{{ tr('原配置未通过检查') }}</b>{{ tr('，内容已隐藏。请清除或重新填写。') }}</span
                >
              </p>
              <div class="model-workbench">
                <div class="model-workbench-grid">
                  <div class="model-rail">
                    <div class="model-field">
                      <label class="model-field-label" :for="ids.purpose"
                        >{{ tr('用途') }}</label
                      >
                      <select
                        :id="ids.purpose"
                        class="model-select"
                        data-purpose
                        v-model="purpose"
                        :disabled="busy"
                        @change="changePurpose"
                      >
                        <option
                          v-for="item in purposes"
                          :key="item.value"
                          :value="item.value"
                        >
                          {{ displayMessage(item.label) }}
                        </option>
                      </select>
                      <p class="model-hint">{{ displayMessage(purposeMeta.hint) }}</p>
                    </div>
                    <p
                      class="model-state"
                      :class="{ 'is-invalid': saved.invalid }"
                    >
                      <AlertTriangle
                        v-if="saved.invalid"
                        aria-hidden="true"
                        :size="15"
                      />
                      <CheckCircle2
                        v-else-if="saved.preference"
                        aria-hidden="true"
                        :size="15"
                      />
                      <Info v-else aria-hidden="true" :size="15" />
                      <span>{{ displayMessage(stateText) }}</span>
                    </p>
                    <template v-if="!managed">
                      <hr class="model-rail-divider" />
                      <div>
                        <div class="model-section-head">
                          <h3>{{ tr('本机运行器') }}</h3>
                          <span>{{ tr('自动填入地址') }}</span>
                        </div>
                        <div class="model-presets">
                          <button
                            v-for="item in presets"
                            :key="item.port"
                            type="button"
                            class="model-preset"
                            :class="{
                              'is-active': isPresetActive(item.port),
                            }"
                            :data-preset="item.port"
                            :aria-busy="
                              probingPort === item.port ? 'true' : undefined
                            "
                            @click="preset(item.port)"
                          >
                            <span class="preset-copy">
                              <span class="preset-name">{{ displayMessage(item.label) }}</span>
                              <span class="preset-meta">{{ displayMessage(item.meta) }}</span>
                            </span>
                            <LoaderCircle
                              v-if="probingPort === item.port"
                              class="model-spin preset-icon"
                              aria-hidden="true"
                              :size="16"
                            />
                            <Check
                              v-else-if="isPresetActive(item.port)"
                              class="preset-icon"
                              aria-hidden="true"
                              :size="16"
                            />
                            <ChevronRight
                              v-else
                              class="preset-icon"
                              aria-hidden="true"
                              :size="16"
                            />
                          </button>
                        </div>
                        <p
                          v-if="probeMessage"
                          class="model-probe"
                          :class="'is-' + probeKind"
                          role="status"
                          aria-live="polite"
                        >
                          <LoaderCircle
                            v-if="probingPort !== null"
                            class="model-spin"
                            aria-hidden="true"
                            :size="14"
                          />
                          <AlertTriangle
                            v-else-if="probeKind === 'error'"
                            aria-hidden="true"
                            :size="14"
                          />
                          <CheckCircle2
                            v-else-if="probeKind === 'success'"
                            aria-hidden="true"
                            :size="14"
                          />
                          <Info v-else aria-hidden="true" :size="14" />
                          <span>{{ displayMessage(probeMessage) }}</span>
                        </p>
                      </div>
                    </template>
                    <p v-else class="model-rail-note">{{ tr(' 要改用本地或兼容服务，请先清除此用途配置。 ') }}</p>
                  </div>
                  <div class="model-main">
                    <template v-if="managed">
                      <div class="model-managed">
                        <div class="model-managed-title">
                          <Terminal aria-hidden="true" :size="18" />
                          <h3>{{ tr('由本机命令行工具管理') }}</h3>
                        </div>
                        <p class="model-managed-name">{{ managed.model }}</p>
                        <p>{{ tr('使用 {0}的本机登录与账号额度；内容会发送给该服务商，不经过这里的 HTTP 服务地址。', managedProvider) }}</p>
                        <p>{{ tr(' 登录、安装和用途分配都在命令行工具中管理。当前弹窗不会改写这类配置。 ') }}</p>
                      </div>
                    </template>
                    <template v-else>
                      <div class="model-field">
                        <label class="model-field-label" :for="ids.model"
                          >{{ tr('模型名') }}</label
                        >
                        <input
                          :id="ids.model"
                          class="model-input model-name-input"
                          data-model
                          :list="ids.available"
                          autocomplete="off"
                          maxlength="160"
                          spellcheck="false"
                          :placeholder="tr('例如 llama3.1:8b')"
                          v-model="draft.model"
                          :aria-invalid="modelInvalid ? 'true' : 'false'"
                          :aria-describedby="
                            describeForInput(
                              ids.modelHint,
                              ids.modelError,
                              modelInvalid,
                            )
                          "
                        />
                        <p class="model-hint" :id="ids.modelHint">{{ tr(' 填写服务提供的模型标识。 ') }}</p>
                        <p
                          v-if="modelInvalid"
                          class="model-error"
                          :id="ids.modelError"
                        >
                          <AlertTriangle aria-hidden="true" :size="14" />
                          <span
                            >{{ tr('请填写有效的模型标识，不要在任何字段里填写密钥。') }}</span
                          >
                        </p>
                      </div>
                      <datalist :id="ids.available">
                        <option
                          v-for="name in available"
                          :key="name"
                          :value="name"
                        />
                      </datalist>
                      <div v-if="showModelPicker" class="model-field">
                        <label class="model-field-label" :for="ids.modelPick"
                          >{{ tr('已发现的模型') }}</label
                        >
                        <select
                          :id="ids.modelPick"
                          class="model-select"
                          data-model-pick
                          :value="
                            available.includes(draft.model) ? draft.model : ''
                          "
                          @change="pickModel($event)"
                        >
                          <option value="" disabled>{{ tr(' 从 {0} 个本机模型中选择 ', available.length) }}</option>
                          <option
                            v-for="name in available"
                            :key="name"
                            :value="name"
                          >
                            {{ name }}
                          </option>
                        </select>
                      </div>
                      <div class="model-section-head">
                        <h3>{{ tr('服务连接') }}</h3>
                        <span>{{ tr('先核对地址与协议') }}</span>
                      </div>
                      <div class="model-connection-grid">
                        <div class="model-field">
                          <label class="model-field-label" :for="ids.endpoint"
                            >{{ tr('服务地址') }}</label
                          >
                          <input
                            :id="ids.endpoint"
                            class="model-input"
                            data-endpoint
                            autocomplete="off"
                            spellcheck="false"
                            maxlength="512"
                            placeholder="http://127.0.0.1:11434"
                            v-model="draft.endpoint"
                            @input="invalidateProbe"
                            :aria-invalid="
                              endpointInvalid ? 'true' : 'false'
                            "
                            :aria-describedby="
                              describeForInput(
                                ids.endpointHint,
                                ids.endpointError,
                                endpointInvalid,
                              )
                            "
                          />
                        </div>
                        <div class="model-field">
                          <label class="model-field-label" :for="ids.protocol"
                            >{{ tr('协议') }}</label
                          >
                          <select
                            :id="ids.protocol"
                            class="model-select"
                            data-protocol
                            v-model="draft.protocol"
                            @change="invalidateProbe"
                            :aria-invalid="
                              protocolInvalid ? 'true' : 'false'
                            "
                            :aria-describedby="
                              protocolInvalid ? ids.protocolError : undefined
                            "
                          >
                            <option value="ollama">{{ tr('Ollama 原生') }}</option>
                            <option value="open_ai_compatible"
                              >{{ tr('OpenAI 兼容') }}</option
                            >
                          </select>
                          <p
                            v-if="protocolInvalid"
                            class="model-error"
                            :id="ids.protocolError"
                          >
                            <AlertTriangle aria-hidden="true" :size="14" />
                            <span>{{ tr('请选择 Ollama 原生或 OpenAI 兼容协议。') }}</span>
                          </p>
                        </div>
                      </div>
                      <p class="model-hint" :id="ids.endpointHint">{{ tr(' 支持 HTTPS，或本机回环 HTTP；路径仅支持 /、/v1 或 /api。不要在这里填写密钥；回环地址仍可能代理外发。 ') }}</p>
                      <p
                        v-if="endpointInvalid"
                        class="model-error"
                        :id="ids.endpointError"
                      >
                        <AlertTriangle aria-hidden="true" :size="14" />
                        <span
                          >{{ tr('请填写受支持的完整地址，且不要在地址中包含凭据、查询参数或密钥。') }}</span
                        >
                      </p>
                      <details
                        class="model-advanced"
                        :open="advancedOpen"
                        @toggle="onAdvancedToggle"
                      >
                        <summary>
                          <span>{{ tr('超时与凭据') }}</span>
                          <span
                            v-if="timeoutInvalid"
                            class="model-advanced-error"
                            >{{ tr('请检查超时') }}</span
                          >
                          <ChevronDown
                            class="details-chevron"
                            aria-hidden="true"
                            :size="16"
                          />
                        </summary>
                        <div class="model-advanced-body">
                          <div class="model-field model-timeout">
                            <label class="model-field-label" :for="ids.timeout"
                              >{{ tr('超时（秒）') }}</label
                            >
                            <input
                              :id="ids.timeout"
                              class="model-input"
                              type="number"
                              data-timeout
                              min="1"
                              max="300"
                              v-model.number="draft.timeout_seconds"
                              :aria-invalid="
                                timeoutInvalid ? 'true' : 'false'
                              "
                              :aria-describedby="
                                timeoutInvalid ? ids.timeoutError : undefined
                              "
                            />
                            <p
                              v-if="timeoutInvalid"
                              class="model-error"
                              :id="ids.timeoutError"
                            >
                              <AlertTriangle aria-hidden="true" :size="14" />
                              <span>{{ tr('请输入 1 到 300 之间的整数。') }}</span>
                            </p>
                          </div>
                          <div class="model-field">
                            <label
                              class="model-field-label"
                              :for="ids.credential"
                              >{{ tr('凭据') }}</label
                            >
                            <select
                              :id="ids.credential"
                              class="model-select"
                              data-credential
                              v-model="draft.credential"
                            >
                              <option value="anonymous">{{ tr('不使用密钥') }}</option>
                              <option value="protected_slot">{{ tr(' 本用途受保护凭据槽 ') }}</option>
                            </select>
                          </div>
                          <p
                            v-if="draft.credential === 'protected_slot'"
                            class="model-advanced-note"
                          >
                            <KeyRound aria-hidden="true" :size="15" />
                            <span>{{ tr(' 保存后，在 Windows 凭据管理器添加普通凭据。用下方已保存的名称作为地址，将密钥填入密码栏。仅支持 HTTPS。更改配置后需重新绑定，旧凭据请在 Windows 中删除。 ') }}</span>
                          </p>
                          <p v-if="saved.slot" class="model-slot">
                            <span>{{ tr('已保存的凭据名称') }}</span>
                            <code>{{ saved.slot }}</code>
                          </p>
                        </div>
                      </details>
                    </template>
                  </div>
                </div>
              </div>
            </template>
          </fieldset>
        </div>
        <div class="model-actions">
          <div class="model-action-row">
            <button
              v-if="managed"
              type="button"
              class="ms-button ms-primary"
              data-manage-tools
              @click="emit('manage-tools')"
            >
              <Terminal aria-hidden="true" :size="16" />{{ tr(' 打开命令行工具设置 ') }}</button>
            <button
              v-else-if="saved"
              type="button"
              class="ms-button ms-primary"
              data-save-profile
              :disabled="busy"
              @click="sync('save')"
            >
              <LoaderCircle
                v-if="busyAction === 'save'"
                class="model-spin"
                aria-hidden="true"
                :size="16"
              />
              <Save v-else aria-hidden="true" :size="16" />
              {{ busyAction === "save" ? tr('正在保存…') : tr('保存本机配置') }}
            </button>
            <button
              type="button"
              class="ms-button ms-secondary"
              data-read-profile
              :disabled="busy"
              @click="sync('read')"
            >
              <LoaderCircle
                v-if="busyAction === 'read'"
                class="model-spin"
                aria-hidden="true"
                :size="16"
              />
              <RefreshCw v-else aria-hidden="true" :size="16" />
              {{ busyAction === "read" ? tr('正在读取…') : tr('重新读取') }}
            </button>
            <button
              v-if="saved && (saved.preference || saved.invalid)"
              type="button"
              class="ms-button ms-danger"
              data-clear-profile
              :disabled="busy"
              @click="sync('clear')"
            >
              <LoaderCircle
                v-if="busyAction === 'clear'"
                class="model-spin"
                aria-hidden="true"
                :size="16"
              />
              <Trash2 v-else aria-hidden="true" :size="16" />
              {{ busyAction === "clear" ? tr('正在清除…') : tr('清除此用途配置') }}
            </button>
          </div>
          <p
            v-if="busy || message"
            class="model-feedback"
            :class="'is-' + (busy ? 'info' : messageKind)"
            role="status"
            aria-live="polite"
          >
            <LoaderCircle
              v-if="busy"
              class="model-spin"
              aria-hidden="true"
              :size="15"
            />
            <AlertTriangle
              v-else-if="messageKind === 'error'"
              aria-hidden="true"
              :size="15"
            />
            <CheckCircle2
              v-else-if="messageKind === 'success'"
              aria-hidden="true"
              :size="15"
            />
            <Info v-else aria-hidden="true" :size="15" />
            <span>{{ busy ? tr('正在核对本机配置…') : displayMessage(message) }}</span>
          </p>
        </div>
      </form>
    </div>
    <ModelChange ref="change" />
  </section>
</template>

<style scoped>
.model-settings {
  --ms-accent: #6142b8;
  --ms-accent-strong: #4b2f9b;
  --ms-accent-soft: #f3effb;
  --ms-ink: #211a30;
  --ms-body: #443b54;
  --ms-muted: #686078;
  --ms-line: #e7e1f0;
  --ms-line-strong: #978daf;
  --ms-rail: #f7f4fb;
  --ms-danger: #a22b42;
  --ms-danger-soft: #fff4f5;
  --ms-danger-line: #edcdd3;
  --ms-success: #2e674e;
  min-width: 0;
  margin-top: 16px;
  color: var(--ms-ink);
  font: inherit;
}
:where(.model-settings) span {
  color: inherit;
  font-size: inherit;
}
.model-settings p,
.model-settings h3,
.model-settings span {
  overflow-wrap: anywhere;
}
:where(.model-settings) p {
  margin: 0;
}
.model-settings h3 {
  margin: 0;
  font-size: 13px;
  line-height: 1.4;
  font-weight: 700;
  letter-spacing: 0;
  color: var(--ms-ink);
}
.model-settings.is-embedded {
  display: flex;
  flex-direction: column;
  min-height: 0;
  margin-top: 0;
}
.model-preferences {
  margin-top: 12px;
}
.model-settings.is-embedded .model-preferences {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  min-height: 0;
  margin-top: 0;
}
.model-form {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  min-height: 0;
  min-width: 0;
}
.model-fieldset {
  display: block;
  min-width: 0;
  margin: 0;
  padding: 0;
  border: 0;
}
.model-scroll {
  padding: 16px 0;
}
.model-settings.is-embedded .model-scroll {
  flex: 1 1 auto;
  min-height: 0;
  padding: 18px 28px 16px;
  overflow-y: auto;
  overscroll-behavior: contain;
  scrollbar-gutter: stable;
  scrollbar-width: thin;
  scrollbar-color: #c9c0da transparent;
}
.model-load-context {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
  margin-bottom: 14px;
}
.model-load-context .model-field {
  flex: 1 1 200px;
  max-width: 260px;
}
.model-load-context .model-state {
  flex: 0 1 auto;
  margin: 0;
}
.model-visually-hidden {
  position: absolute;
  width: 1px;
  height: 1px;
  margin: -1px;
  padding: 0;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
  border: 0;
}
.model-notice {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: 9px;
  margin: 0 0 24px;
  padding: 10px 12px;
  align-items: start;
  border: 1px solid #e8e1f3;
  border-radius: 11px;
  background: var(--ms-accent-soft);
  color: #4e4363;
  font-size: 12.5px;
  line-height: 1.55;
}
.model-notice > svg,
.model-alert > svg {
  flex-shrink: 0;
  margin-top: 2px;
  color: var(--ms-accent);
}
.model-alert {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  margin: 0 0 14px;
  padding: 10px 12px;
  border: 1px solid var(--ms-danger-line);
  border-radius: 10px;
  background: var(--ms-danger-soft);
  color: #8a263c;
  font-size: 13px;
  line-height: 1.55;
}
.model-alert > svg {
  color: var(--ms-danger);
}
.model-alert b {
  font-weight: 650;
}
.model-workbench {
  min-width: 0;
  container-type: inline-size;
}
.model-workbench-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  align-items: start;
  gap: 16px;
}
@container (min-width: 580px) {
  .model-workbench-grid {
    grid-template-columns: minmax(176px, 200px) minmax(0, 1fr);
    gap: 22px;
  }
}
.model-rail {
  display: flex;
  flex-direction: column;
  gap: 13px;
  min-width: 0;
  padding: 16px;
  border: 1px solid #ebe5f4;
  border-radius: 14px;
  background: var(--ms-rail);
}
.model-field {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}
.model-settings .model-field-label {
  display: block;
  margin: 0;
  padding: 0;
  color: #3c334d;
  font-size: 13px;
  font-weight: 600;
  line-height: 1.4;
}
.model-hint {
  color: var(--ms-muted);
  font-size: 12px;
  line-height: 1.5;
}
.model-state {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  padding: 8px 10px;
  border: 1px solid #e6dfef;
  border-radius: 9px;
  background: #fff;
  color: var(--ms-body);
  font-size: 12.5px;
  line-height: 1.4;
}
.model-state > svg {
  flex-shrink: 0;
  color: #74678e;
}
.model-state.is-invalid {
  border-color: var(--ms-danger-line);
  background: var(--ms-danger-soft);
  color: #89263b;
}
.model-state.is-invalid > svg {
  color: var(--ms-danger);
}
.model-rail-divider {
  width: 100%;
  height: 0;
  margin: 0;
  border: 0;
  border-top: 1px solid #e5def0;
}
.model-section-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  min-width: 0;
}
.model-section-head > span {
  flex-shrink: 0;
  color: var(--ms-muted);
  font-size: 11.5px;
  font-weight: 500;
  line-height: 1.4;
}
.model-presets {
  display: grid;
  gap: 7px;
  margin-top: 9px;
}
.model-settings .model-preset {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  min-height: 40px;
  margin: 0;
  padding: 8px 10px;
  border: 1px solid #ded6eb;
  border-radius: 10px;
  background: #fff;
  color: var(--ms-ink);
  text-align: left;
  white-space: normal;
  cursor: pointer;
  transition:
    border-color 140ms ease,
    background-color 140ms ease,
    color 140ms ease;
}
.model-settings .model-preset:hover:not(:disabled) {
  border-color: #b3a5d1;
  background: #fdfcff;
}
.model-settings .model-preset.is-active {
  border-color: var(--ms-accent);
  background: #f5f0ff;
  color: #3d2a6c;
}
.model-settings .model-preset:disabled {
  cursor: not-allowed;
  opacity: 0.55;
}
.preset-copy {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 1px;
  min-width: 0;
}
.preset-name {
  font-size: 13px;
  font-weight: 650;
  line-height: 1.35;
}
.preset-meta {
  color: var(--ms-muted);
  font-size: 11.5px;
  font-weight: 500;
  line-height: 1.35;
  font-variant-numeric: tabular-nums;
}
.preset-icon {
  flex: 0 0 auto;
  color: #8c80a2;
}
.model-settings .model-preset.is-active .preset-icon {
  color: var(--ms-accent);
}
.model-probe {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  margin-top: 8px;
  color: var(--ms-muted);
  font-size: 12px;
  line-height: 1.45;
}
.model-probe > svg {
  flex: 0 0 auto;
  margin-top: 1px;
}
.model-probe.is-success {
  color: var(--ms-success);
}
.model-probe.is-error {
  color: var(--ms-danger);
}
.model-rail-note {
  color: var(--ms-muted);
  font-size: 12px;
  line-height: 1.5;
}
.model-main {
  display: flex;
  flex-direction: column;
  gap: 13px;
  min-width: 0;
}
.model-settings .model-input,
.model-settings .model-select {
  width: 100%;
  min-width: 0;
  height: 42px;
  min-height: 42px;
  margin: 0;
  padding: 0 12px;
  border: 1px solid var(--ms-line-strong);
  border-radius: 10px;
  background-color: #fff;
  color: var(--ms-ink);
  font: inherit;
  font-size: 14px;
  line-height: 1.4;
  box-shadow: none;
  transition:
    border-color 140ms ease,
    background-color 140ms ease;
}
.model-settings .model-name-input {
  height: 46px;
  font-size: 15px;
  font-weight: 500;
}
.model-settings .model-select {
  appearance: none;
  -webkit-appearance: none;
  padding-right: 34px;
  background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='16' height='16' viewBox='0 0 24 24' fill='none' stroke='%23685d7d' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='m6 9 6 6 6-6'/%3E%3C/svg%3E");
  background-position: right 10px center;
  background-repeat: no-repeat;
  background-size: 14px 14px;
  cursor: pointer;
}
.model-settings .model-input:hover:not(:disabled),
.model-settings .model-select:hover:not(:disabled) {
  border-color: #7b6f98;
}
.model-settings .model-input:focus-visible,
.model-settings .model-select:focus-visible {
  outline: 3px solid #6c4ab6;
  outline-offset: 2px;
  border-color: var(--ms-accent);
}
.model-settings .model-input::placeholder {
  color: #766d88;
  opacity: 1;
}
.model-settings .model-input:disabled,
.model-settings .model-select:disabled {
  border-color: #e3ddeb;
  background-color: #f7f5fb;
  color: #7c748c;
  cursor: not-allowed;
  opacity: 1;
}
.model-settings .model-input[aria-invalid="true"],
.model-settings .model-select[aria-invalid="true"] {
  border-color: #c1586c;
  background-color: #fffafb;
}
.model-error {
  display: flex;
  align-items: flex-start;
  gap: 5px;
  color: #9a273d;
  font-size: 12px;
  line-height: 1.45;
}
.model-error > svg {
  flex: 0 0 auto;
  margin-top: 1px;
}
.model-connection-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  align-items: start;
  gap: 12px;
}
@container (min-width: 590px) {
  .model-connection-grid {
    grid-template-columns: minmax(0, 1.45fr) minmax(0, 1fr);
  }
}
.model-advanced {
  margin: 0;
  border-top: 1px solid var(--ms-line);
}
.model-advanced > summary {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 10px 0 0;
  border-radius: 6px;
  color: #4d3e77;
  font-size: 13px;
  font-weight: 600;
  line-height: 1.4;
  list-style: none;
  cursor: pointer;
}
.model-advanced > summary::-webkit-details-marker {
  display: none;
}
.model-advanced > summary:hover {
  color: var(--ms-accent);
}
.model-advanced > summary > span:first-child {
  margin-right: auto;
}
.model-advanced-error {
  color: var(--ms-danger);
  font-size: 11.5px;
  font-weight: 500;
  line-height: 1.4;
  white-space: nowrap;
}
.model-advanced .details-chevron {
  flex: 0 0 auto;
  margin-left: 0;
  color: var(--ms-muted);
  transition: transform 160ms ease;
}
.model-advanced[open] .details-chevron {
  transform: rotate(180deg);
}
.model-advanced-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 12px 0 2px;
}
.model-timeout {
  max-width: 170px;
}
.model-advanced-note {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  color: var(--ms-muted);
  font-size: 12.5px;
  line-height: 1.55;
}
.model-advanced-note > svg {
  flex: 0 0 auto;
  margin-top: 2px;
  color: var(--ms-accent);
}
.model-slot {
  display: flex;
  flex-direction: column;
  gap: 5px;
  margin: 0;
  padding: 10px 12px;
  border: 1px solid #eae3f3;
  border-radius: 9px;
  background: var(--ms-rail);
  color: var(--ms-muted);
  font-size: 12px;
  line-height: 1.45;
}
.model-slot code {
  color: var(--ms-ink);
  font-family: "Cascadia Mono", "Cascadia Code", Consolas, monospace;
  font-size: 12px;
  line-height: 1.5;
  overflow-wrap: anywhere;
  user-select: all;
}
.model-managed {
  display: flex;
  flex-direction: column;
  gap: 9px;
  padding: 18px;
  border: 1px solid #e7e0f2;
  border-radius: 14px;
  background: var(--ms-rail);
}
.model-managed-title {
  display: flex;
  align-items: center;
  gap: 8px;
}
.model-managed-title > svg {
  flex: 0 0 auto;
  color: var(--ms-accent);
}
.model-managed-title > h3 {
  font-size: 15px;
  line-height: 1.4;
}
.model-managed .model-managed-name {
  margin-top: 2px;
  color: var(--ms-ink);
  font-size: 20px;
  font-weight: 650;
  line-height: 1.3;
  overflow-wrap: anywhere;
}
.model-managed > p {
  color: var(--ms-muted);
  font-size: 13px;
  line-height: 1.6;
}
.model-loading {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 9px;
  min-height: 240px;
  margin: 0;
  padding: 24px;
  border: 1px solid #ebe5f4;
  border-radius: 14px;
  background: var(--ms-rail);
  color: var(--ms-muted);
  font-size: 13px;
  line-height: 1.5;
  text-align: center;
}
.model-loading > svg {
  flex: 0 0 auto;
  color: #7a6c92;
}
.model-actions {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: 9px;
  padding: 12px 28px 13px;
  border-top: 1px solid #ebe5f2;
  background: #fcfbfe;
}
.model-settings:not(.is-embedded) .model-actions {
  padding: 12px 0 0;
  background: transparent;
}
.model-action-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  min-width: 0;
}
.model-settings .ms-button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 7px;
  min-height: 40px;
  margin: 0;
  padding: 8px 14px;
  border: 1px solid transparent;
  border-radius: 10px;
  font: inherit;
  font-size: 13px;
  font-weight: 600;
  line-height: 1.2;
  letter-spacing: 0;
  white-space: nowrap;
  cursor: pointer;
  transition:
    background-color 130ms ease,
    border-color 130ms ease,
    color 130ms ease;
}
.model-settings .ms-button > svg {
  flex: 0 0 auto;
  width: 16px;
  height: 16px;
}
.model-settings .ms-primary {
  border-color: var(--ms-accent);
  background: var(--ms-accent);
  color: #fff;
}
.model-settings .ms-primary:hover:not(:disabled) {
  border-color: var(--ms-accent-strong);
  background: var(--ms-accent-strong);
}
.model-settings .ms-secondary {
  border-color: #9488b0;
  background: #fff;
  color: #3d344e;
}
.model-settings .ms-secondary:hover:not(:disabled) {
  border-color: #b5a7d1;
  background: #f7f3fd;
}
.model-settings .ms-danger {
  margin-inline-start: auto;
  padding-inline: 10px;
  border-color: transparent;
  background: transparent;
  color: #8f2b40;
}
.model-settings .ms-danger:hover:not(:disabled) {
  background: #fdf1f3;
  color: #7e2035;
}
.model-settings .ms-button:disabled {
  cursor: not-allowed;
  opacity: 0.55;
}
.model-settings .ms-button:focus-visible,
.model-settings .model-preset:focus-visible,
.model-advanced > summary:focus-visible {
  outline: 3px solid #7452c5;
  outline-offset: 2px;
}
.model-feedback {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  color: var(--ms-muted);
  font-size: 12.5px;
  line-height: 1.5;
}
.model-feedback > svg {
  flex: 0 0 auto;
  margin-top: 2px;
}
.model-feedback.is-error {
  color: #91273f;
}
.model-feedback.is-success {
  color: var(--ms-success);
}
.model-spin {
  animation: ms-spin 900ms linear infinite;
}
@keyframes ms-spin {
  to {
    transform: rotate(360deg);
  }
}
@media (max-width: 560px) {
  .model-settings.is-embedded .model-scroll {
    padding: 14px 18px;
  }
  .model-actions {
    padding-inline: 18px;
  }
  .model-settings .ms-danger {
    flex-basis: 100%;
    margin-inline-start: 0;
    justify-content: flex-start;
  }
  .model-managed {
    padding: 14px;
  }
}
@media (prefers-reduced-motion: reduce) {
  .model-settings *,
  .model-settings *::before,
  .model-settings *::after {
    transition-duration: 0.01ms !important;
    animation-duration: 0.01ms !important;
    animation-iteration-count: 1 !important;
  }
}
@media (max-height: 620px) {
  .model-settings.is-embedded .model-scroll { padding: 12px 22px; }
  .model-settings.is-embedded .model-notice { margin-bottom: 12px; padding: 10px 12px; }
  .model-settings.is-embedded .model-actions { padding: 10px 22px; }
}
</style>
