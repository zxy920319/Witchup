<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import Feedback from "./Feedback.vue";
import { ref, onMounted, computed, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { Terminal, Monitor, ListChecks, Layers, X } from "@lucide/vue";
import { Bot } from "@lucide/vue";
import ModelChange from "./ModelChange.vue";
const change = ref<InstanceType<typeof ModelChange>>();
import ModelSettings from "./ModelSettings.vue";
import InstallCheck from "./InstallCheck.vue";
const uses = ["default", "explain", "ticket_review"] as const;
type Use = (typeof uses)[number];
type Profile = {
  preference: null | {
    model: string;
    endpoint: string;
    credential: string;
    protocol: string;
    timeout_seconds?: number;
  };
  revision: number;
  invalid: boolean;
  last_call?: {
    protocol: string;
    revision: number;
    version: string;
    model: string | null;
    recorded_at: number;
    outcome: string;
  } | null;
};
const saved = ref<Partial<Record<Use, Profile>>>({});
const rows = [
  { id: "explain", label: "本机分析", icon: Monitor },
  { id: "ticket_review", label: "工单审核", icon: ListChecks },
] as const;
const followers = computed(() => {
  if (rows.some(r => !saved.value[r.id] || changes.value[r.id] === "unknown")) return "跟随默认的用途尚未核对";
  const names = rows.filter(r => !saved.value[r.id]?.preference && !saved.value[r.id]?.invalid).map(r => displayMessage(r.label));
  return names.length ? tr('跟随默认的用途：{0}', names.join(language() === 'en-US' ? ', ' : '、')) : tr('各用途已单独配置');
});
const codex = {
  protocol: "codex",
  endpoint: "codex://local",
  model: "Codex (OpenAI)",
  credential: "anonymous",
  timeout_seconds: 90,
};
const codexReady = ref<boolean>(),
  checking = ref(false);
const dsh = {
  protocol: "dsh",
  endpoint: "dsh://local",
  model: "DeepSeek Harness (DeepSeek)",
  credential: "anonymous",
  timeout_seconds: 90,
};
const dshReady = ref<boolean>(),
  dshChecking = ref(false);
const agy = {
  protocol: "agy",
  endpoint: "agy://local",
  model: "Antigravity (Google)",
  credential: "anonymous",
  timeout_seconds: 90,
};
const agyReady = ref<boolean>(),
  agyChecking = ref(false);
const grok = {
  protocol: "grok",
  endpoint: "grok://local",
  model: "Grok (xAI)",
  credential: "anonymous",
  timeout_seconds: 90,
};
const grokReady = ref<boolean>(),
  grokChecking = ref(false);
const codebuddy = {
  protocol: "codebuddy",
  endpoint: "codebuddy://local",
  model: "CodeBuddy (Tencent)",
  credential: "anonymous",
  timeout_seconds: 90,
};
const codebuddyReady = ref<boolean>(),
  codebuddyChecking = ref(false);
const chosen = computed(() =>
  uses.filter((k) => saved.value[k]?.preference?.protocol === "codex"),
);
const included = computed(() => codexReady.value || chosen.value.length > 0);
const chosenDsh = computed(() =>
  uses.filter((k) => saved.value[k]?.preference?.protocol === "dsh"),
);
const dshIncluded = computed(
  () => dshReady.value || chosenDsh.value.length > 0,
);
const chosenAgy = computed(() =>
  uses.filter((k) => saved.value[k]?.preference?.protocol === "agy"),
);
const agyIncluded = computed(
  () => agyReady.value || chosenAgy.value.length > 0,
);
const chosenGrok = computed(() =>
  uses.filter((k) => saved.value[k]?.preference?.protocol === "grok"),
);
const grokIncluded = computed(
  () => grokReady.value || chosenGrok.value.length > 0,
);
const chosenCodebuddy = computed(() =>
  uses.filter((k) => saved.value[k]?.preference?.protocol === "codebuddy"),
);
const codebuddyIncluded = computed(
  () => codebuddyReady.value || chosenCodebuddy.value.length > 0,
);
async function checkCodex() {
  if (checking.value) return;
  checking.value = true;
  try {
    codexReady.value = (await invoke("codex_available")) === true;
  } catch {
    codexReady.value = false;
  } finally {
    checking.value = false;
  }
}
async function checkDsh() {
  if (dshChecking.value) return;
  dshChecking.value = true;
  try {
    dshReady.value = (await invoke("dsh_available")) === true;
  } catch {
    dshReady.value = false;
  } finally {
    dshChecking.value = false;
  }
}
async function checkAgy() {
  if (agyChecking.value) return;
  agyChecking.value = true;
  try {
    agyReady.value = (await invoke("agy_available")) === true;
  } catch {
    agyReady.value = false;
  } finally {
    agyChecking.value = false;
  }
}
async function checkGrok() {
  if (grokChecking.value) return;
  grokChecking.value = true;
  try {
    grokReady.value = (await invoke("grok_available")) === true;
  } catch {
    grokReady.value = false;
  } finally {
    grokChecking.value = false;
  }
}
async function checkCodebuddy() {
  if (codebuddyChecking.value) return;
  codebuddyChecking.value = true;
  try {
    codebuddyReady.value = (await invoke("codebuddy_available")) === true;
  } catch {
    codebuddyReady.value = false;
  } finally {
    codebuddyChecking.value = false;
  }
}
const native = new Map([
  ["codex", { model: codex, ready: codexReady, service: "OpenAI" }],
  ["dsh", { model: dsh, ready: dshReady, service: "DeepSeek" }],
  ["agy", { model: agy, ready: agyReady, service: "Google" }],
  ["grok", { model: grok, ready: grokReady, service: "xAI" }],
  ["codebuddy", { model: codebuddy, ready: codebuddyReady, service: "腾讯" }],
]);
function selectable(m: Model) {
  const cli = native.get(m.protocol);
  return m.credential === "anonymous" && (!cli || cli.ready.value === true);
}
function describe(m: Model) {
  const cli = native.get(m.protocol);
  if (!cli) return m.endpoint;
  const route =
    m.protocol === "dsh"
      ? "本机账号 · deepseek-flash · 不自动切换 API Key"
      : "本机登录 · 命令行默认模型";
  return tr('{0} · 发送给 {1}，可能消耗额度', tr(route), displayMessage(cli.service));
}
function supportsReview(m: Model) {
  return (
    native.has(m.protocol) ||
    (m.credential === "anonymous" &&
      /^http:\/\/(127\.0\.0\.1|localhost)([:/]|$)/.test(m.endpoint))
  );
}
function effective(p: Use) {
  const own = saved.value[p];
  return own?.invalid || own?.preference ? own : saved.value.default;
}
const connection = computed(() => {
  const profile = saved.value.default;
  if (!profile?.preference) return "";
  const cli = native.get(profile.preference.protocol);
  if (cli?.ready.value === false) return "命令行不可用，请检查安装和登录";
  const recent = rows.filter(r => effective(r.id) === profile && callHistory(r.id))
    .map(r => saved.value[r.id]!.last_call!).sort((a,b) => b.recorded_at - a.recorded_at)[0];
  return recent ? callResults[recent.outcome] || callResults.unconfirmed : "连接未验证";
});
const callResults: Record<string, string> = {
  success: "上次调用成功",
  login: "上次登录验证失败，请重新登录",
  offline: "上次未能连接模型服务，请检查网络",
  timeout: "上次响应超时，请稍后重试",
  length: "上次输入超限，请精简内容",
  format: "上次回复格式异常，请重试",
  interrupted: "上次调用中断，请核对授权和连接",
  delivery: "上次报告未确认送达，请到 Hub 核对",
  failed: "上次调用失败，请检查服务",
  unconfirmed: "最近一次调用尚未确认完成",
};
function callHistory(p: Use) {
  const call = saved.value[p]?.last_call;
  const profile = effective(p);
  if (
    !call ||
    !profile?.preference ||
    call.protocol !== profile.preference.protocol ||
    call.revision !== profile.revision ||
    !native.get(call.protocol)?.ready.value
  )
    return "";
  const time = new Date(call.recorded_at * 1000).toLocaleString(language());
  return [
    displayMessage(callResults[call.outcome] || callResults.unconfirmed),
    time,
    "CLI " + call.version,
    call.model ?? tr('命令行默认模型（具体型号未上报）'),
  ].join(" · ");
}
function purposeInfo(p: Use) {
  const profile = effective(p);
  if (profile?.invalid) return "配置无效，请重新选择。";
  const model = profile?.preference;
  if (!model) return "尚未选择模型";
  const cli = native.get(model.protocol);
  if (cli) {
    if (cli.ready.value === undefined) return "正在检查本机命令行…";
    if (!cli.ready.value)
      return "命令行检查未通过，请检查安装和登录。不会自动切换模型。";
    const consent =
      p === "ticket_review" ? "在 Hub 确认后发送" : "核对摘要后发送";
    return tr('{0}。{1}，实际调用时验证权限。', describe(model), tr(consent));
  }
  if (p === "ticket_review" && !supportsReview(model))
    return "此接口不能用于 Hub 审核。请选择本机命令行或免密的本机 HTTP 模型。";
  return p === "ticket_review"
    ? "本机 HTTP 服务 · 连接后检查模型列表"
    : "核对服务地址与摘要后发送";
}
function same(a?: Model | null, b?: Model | null) {
  return a && native.has(a.protocol)
    ? a.protocol === b?.protocol
    : a?.protocol === b?.protocol && a?.model === b?.model &&
      a?.endpoint === b?.endpoint && a?.credential === b?.credential &&
      a?.timeout_seconds === b?.timeout_seconds;
}
type Model = NonNullable<Profile["preference"]>;
const library = ref<Model[]>([]);
const models = computed(() => {
  const list: Model[] = [];
  for (const m of [
    ...uses.map((p) => saved.value[p]?.preference),
    ...library.value,
    ...(included.value ? [codex] : []),
    ...(dshIncluded.value ? [dsh] : []),
    ...(agyIncluded.value ? [agy] : []),
    ...(grokIncluded.value ? [grok] : []),
    ...(codebuddyIncluded.value ? [codebuddy] : []),
  ]) {
    if (m && !list.some((item) => same(m, item))) list.push(m);
  }
  return list;
});
function active(m: Model) {
  return uses.find((p) => same(saved.value[p]?.preference, m));
}
function selected(p: Use) {
  return models.value.findIndex((m) => same(m, saved.value[p]?.preference));
}
const removing = ref<Model>();
const removalFailed = ref<Model>();
async function remove(m: Model) {
  if (active(m) || removing.value || busy.value || removalFailed.value) return;
  removing.value = m;
  busy.value = true;
  ++generation;
  try {
    const updated = await bounded(invoke<Model[]>("ai_catalog", { remove: m }));
    if (!Array.isArray(updated) || updated.some(item => same(item, m)))
      throw new Error("unconfirmed");
    library.value = updated;
  } catch {
    removalFailed.value = m;
  } finally {
    removing.value = undefined;
    busy.value = false;
  }
  if (!removalFailed.value) await read();
}
const dialog = ref<HTMLDialogElement>(),
  mode = ref(""),
  purpose = ref<Use>("default"),
  message = ref(""),
  busy = ref(false);
const useNames = { default: "默认 AI", explain: "本机分析", ticket_review: "工单审核" };
type SaveState = "pending" | "saved" | "unknown" | "checked" | "reading";
const changes = ref<Partial<Record<Use, SaveState>>>({});
const toolUse = ref<Use>();
function feedback(p: Use) {
  const state = changes.value[p];
  const label = useNames[p];
  const current = p !== "default" && !saved.value[p]?.preference && !saved.value[p]?.invalid
    ? "跟随默认 · " + name("default") : name(p);
  switch (state) {
    case "pending": return { tone: "info", title: "正在保存" + label + "设置…" } as const;
    case "reading": return { tone: "info", title: "正在读取" + label + "设置…" } as const;
    case "saved": return { tone: "success", title: label + "已保存在本机 · " + current, detail: "尚未验证连接。" } as const;
    case "checked": return { tone: "info", title: label + "当前设置 · " + current, detail: "已重新读取本机配置，尚未验证连接。" } as const;
    default: return { tone: "warning", title: label + "的模型更改尚未确认", detail: "请重新读取本机配置，核对当前生效的选项。" } as const;
  }
}
async function bounded<T>(request: Promise<T>) {
  let timer = 0;
  try {
    return await Promise.race([request, new Promise<never>((_, reject) => {
      timer = window.setTimeout(() => reject(new Error("timeout")), 6000);
    })]);
  } finally {
    clearTimeout(timer);
  }
}
async function checkUse(p: Use) {
  if (busy.value) return;
  busy.value = true;
  ++generation;
  changes.value[p] = "reading";
  try {
    const profile = await bounded(invoke<Profile>("model_settings_read", { purpose: p }));
    if (!profile || !Number.isInteger(profile.revision)) throw new Error("unconfirmed");
    saved.value[p] = profile;
    changes.value[p] = "checked";
  } catch {
    changes.value[p] = "unknown";
  } finally {
    busy.value = false;
  }
}
let generation = 0;
async function read() {
  if (busy.value) return;
  const id = ++generation;
  try {
    const profiles = await bounded(Promise.all(
      uses.map((purpose) =>
        invoke<Profile>("model_settings_read", { purpose }),
      ),
    ));
    const catalog = await bounded(invoke<Model[]>("ai_catalog", { remove: null }));
    if (!Array.isArray(catalog)) throw new Error("unconfirmed");
    if (id === generation) {
      library.value = catalog;
      removalFailed.value = undefined;
      saved.value = Object.fromEntries(uses.map((p, i) => [p, profiles[i]]));
      if (message.value === "无法读取 AI 设置，请重新检查。") message.value = "";
      for (const p of uses) {
        if (changes.value[p] === "saved" || changes.value[p] === "checked") delete changes.value[p];
      }
    }
  } catch {
    if (id === generation) message.value = "无法读取 AI 设置，请重新检查。";
  }
}
onMounted(() => {
  void read();
  void checkCodex();
  void checkDsh();
  void checkAgy();
  void checkGrok();
  void checkCodebuddy();
});
function name(p: Use) {
  const s = saved.value[p];
  return s?.invalid
    ? tr("配置需要检查")
    : s?.preference?.model || (p === "default" ? tr("尚未选择 AI") : tr("跟随默认"));
}
async function open(view: string, p: Use = "default") {
  if (view === "tool") toolUse.value = uses.find((k) => changes.value[k] === "unknown");
  mode.value = view;
  purpose.value = p;
  await nextTick();
  if (!dialog.value?.open) dialog.value?.showModal();
  else {
    dialog.value.scrollTop = 0;
    dialog.value.querySelector<HTMLButtonElement>(".wu-dialog-close")?.focus({ preventScroll: true });
  }
}
function add() {
  open("add");
}
defineExpose({ add });
async function assign(p: Use, event: Event) {
  const select = event.target as HTMLSelectElement;
  const source = select.value;
  select.value = String(selected(p));
  if (source === "edit") {
    open("model", p);
    return;
  }
  await choose(p, source);
}
async function choose(p: Use, source: string) {
  const profile = saved.value[p];
  if (!profile || busy.value || changes.value[p] === "unknown") return;
  busy.value = true;
  try {
    const preference =
      native.get(source)?.model ?? models.value[Number(source)];
    if (
      source !== "-1" &&
      (!preference ||
        !selectable(preference) ||
        (p === "ticket_review" && !supportsReview(preference)))
    )
      return;
    if (!profile.invalid && same(profile.preference, preference) && source !== "-1") return;
    ++generation;
    const target = source === "-1" ? tr('跟随默认') : preference.model;
    const scope = tr('{0}将改为「{1}」。{2}', displayMessage(useNames[p]), target, p === "default" ? displayMessage(followers.value) : "");
    const decision = await change.value?.review(p,scope);
    if (!decision || decision === "cancelled" || !change.value) return;
    changes.value[p] = "pending";
    if (mode.value === "tool") toolUse.value = p;
    const update = (acknowledged = false) => bounded(invoke<Profile | null>("model_settings_update", {
      ...(acknowledged ? { acknowledged } : {}),
      purpose: p,
      expected: profile.revision,
      edit:
        source !== "-1" ? { action: "save", preference } : { action: "clear" },
    }));
    let updated = await update(decision === "confirmed");
    if (updated === null) {
      if (!(await change.value?.confirm(scope))) {
        delete changes.value[p];
        return;
      }
      updated = await update(true);
    }
    if (!updated || updated.invalid || updated.revision !== profile.revision + 1) throw new Error("unconfirmed");
    saved.value[p] = updated;
    changes.value[p] = "saved";
    if (mode.value === "tool") dialog.value?.close();
  } catch {
    changes.value[p] = "unknown";
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <div class="wu-lead model-lead">
    <Bot class="model-icon" :size="48" aria-hidden="true" />
    <div class="wu-grow">
      <h2>{{ tr('默认 AI · {0}', name("default")) }}</h2>
      <p>
        {{ saved.default?.preference ? displayMessage(describe(saved.default.preference)) : tr('选择用于分析和审核的模型') }}
      </p>
      <p v-if="saved.default?.preference && !saved.default.invalid && changes.default !== 'unknown'">{{ tr('已保存 · {0}', displayMessage(connection)) }}</p>
      <p>{{ tr('{0}。更改配置可能使未完成的结果失效。 ', displayMessage(followers)) }}</p>
    </div>
    <div class="default-controls">
      <select
        v-if="models.length"
        :aria-label="tr('默认 AI')"
        :disabled="busy || !saved.default || changes.default === 'unknown'"
        :value="selected('default')"
        @change="assign('default', $event)"
      >
        <option disabled value="-1">{{ tr('选择默认 AI') }}</option>
        <option
          v-for="(m, i) in models"
          :key="i"
          :value="i"
          :disabled="!selectable(m)"
        >
          {{ m.model }} ·
          {{ native.has(m.protocol) ? tr('本机命令行') : m.endpoint }}
        </option></select
      ><button
        class="outline"
        data-model-settings
        :aria-expanded="mode === 'model'"
        @click="open('model')"
      >
        {{ models.length ? tr('配置模型') : tr('切换默认 AI') }}
      </button>
    </div>
  </div>
  <Feedback v-if="changes.default && mode !== 'tool'" v-bind="feedback('default')" reveal class="use-feedback">
    <button v-if="changes.default === 'unknown'" :disabled="busy" @click="checkUse('default')">{{ tr('重新读取') }}</button>
  </Feedback>
  <Feedback v-if="message && !mode" class="use-feedback" tone="warning" :title="displayMessage(message)" reveal>
    <button :disabled="busy" @click="read()">{{ tr('重新读取') }}</button>
  </Feedback>
  <h2 class="wu-title">{{ tr('按用途选择') }}</h2>
  <div class="wu-panel">
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>{{ tr('开发任务') }}</b>
        <p>{{ tr(' 本机工作树任务可选择 Codex、DeepSeek Harness、Antigravity、Grok 或 CodeBuddy。Hub 受托任务沿用手机上选择的工具。 ') }}</p>
      </div>
      <button class="wu-link" @click="open('tool')">{{ tr('管理本机工具') }}</button>
    </div>
    <template v-for="r in rows" :key="r.id">
    <div class="wu-row">
      <component :is="r.icon" />
      <div class="wu-grow">
        <b>{{ displayMessage(r.label) }}</b>
        <p v-if="r.id === 'explain'">{{ tr('解释 CPU 采样和空间地图中的文件、目录') }}</p>
        <p :data-purpose="r.id">{{ displayMessage(purposeInfo(r.id)) }}</p>
        <p v-if="callHistory(r.id)" class="wu-muted" :data-last-call="r.id">
          {{ displayMessage(callHistory(r.id)) }}
        </p>
      </div>
      <select
        :aria-label="displayMessage(r.label)"
        :disabled="busy || !saved[r.id] || changes[r.id] === 'unknown'"
        :value="selected(r.id)"
        @change="assign(r.id, $event)"
      >
        <option value="-1">{{ tr('跟随默认 · {0}', name("default")) }}</option>
        <option
          v-for="(m, i) in models"
          :key="i"
          :value="i"
          :disabled="
            !selectable(m) || (r.id === 'ticket_review' && !supportsReview(m))
          "
        >
          {{ m.model }} ·
          {{ native.has(m.protocol) ? tr('本机命令行') : m.endpoint }}
        </option>
        <option value="edit">{{ tr('单独配置…') }}</option>
      </select>
    </div>
    <Feedback v-if="changes[r.id] && mode !== 'tool'" :data-purpose-feedback="r.id"
      v-bind="feedback(r.id)" reveal class="use-feedback">
      <button v-if="changes[r.id] === 'unknown'" :disabled="busy" @click="checkUse(r.id)">{{ tr('重新读取') }}</button>
    </Feedback>
    </template>
  </div>
  <h2 class="wu-title">{{ tr(' 我的 AI') }}<button
      class="wu-link"
      @click="
        message = '';
        read();
        checkCodex();
        checkDsh();
        checkAgy();
        checkGrok();
        checkCodebuddy();
      "
    >{{ tr(' 重新检查 ') }}</button>
  </h2>
  <div class="wu-panel">
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>Codex</b>
        <p>
          {{ displayMessage(describe(codex)) }}{{ language() === 'en-US' ? '. ' : '。' }}{{ chosen.length ? chosen
                  .map(
                    (k) =>
                      ({
                        default: tr('默认 AI'),
                        explain: tr('本机分析'),
                        ticket_review: tr('工单审核'),
                      })[k],
                  )
                  .join("、") : tr('开发、分析与审核') }}
        </p>
      </div>
      <span :class="codexReady ? 'wu-ok' : 'wu-muted'">{{ checking ? tr('检查中') : codexReady ? tr('可用') : tr('需检查安装或登录') }}</span>
      <label v-if="codexReady" class="wu-default"
        ><input
          type="checkbox"
          :aria-label="tr('将本机 Codex 设为默认 AI')"
          :checked="chosen.includes('default')"
          :disabled="busy || !saved.default || changes.default === 'unknown' || chosen.includes('default')"
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose('default', 'codex')"
        />{{ tr('设为默认') }}</label
      >
      <button class="wu-link" @click="open('tool')">{{ tr('管理') }}</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>DeepSeek Harness</b>
        <p>
          {{ displayMessage(describe(dsh)) }}{{ language() === 'en-US' ? '. ' : '。' }}{{ chosenDsh.length ? chosenDsh
                  .map(
                    (k) =>
                      ({
                        default: tr('默认 AI'),
                        explain: tr('本机分析'),
                        ticket_review: tr('工单审核'),
                      })[k],
                  )
                  .join("、") : tr('分析与审核') }}
        </p>
      </div>
      <span :class="dshReady ? 'wu-ok' : 'wu-muted'">{{ dshChecking ? tr('检查中') : dshReady ? tr('已安装') : tr('需检查安装') }}</span>
      <label v-if="dshReady" class="wu-default"
        ><input
          type="checkbox"
          :aria-label="tr('将本机 DeepSeek Harness 设为默认 AI')"
          :checked="chosenDsh.includes('default')"
          :disabled="busy || !saved.default || changes.default === 'unknown' || chosenDsh.includes('default')"
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose('default', 'dsh')"
        />{{ tr('设为默认') }}</label
      >
      <button class="wu-link" @click="open('tool')">{{ tr('管理') }}</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>Antigravity</b>
        <p>
          {{ displayMessage(describe(agy)) }}{{ language() === 'en-US' ? '. ' : '。' }}{{ chosenAgy.length ? chosenAgy
                  .map(
                    (k) =>
                      ({
                        default: tr('默认 AI'),
                        explain: tr('本机分析'),
                        ticket_review: tr('工单审核'),
                      })[k],
                  )
                  .join("、") : tr('开发、分析与审核') }}
        </p>
      </div>
      <span :class="agyReady ? 'wu-ok' : 'wu-muted'">{{ agyChecking ? tr('检查中') : agyReady ? tr('已安装') : tr('需检查安装') }}</span>
      <label v-if="agyReady" class="wu-default"
        ><input
          type="checkbox"
          :aria-label="tr('将本机 Antigravity 设为默认 AI')"
          :checked="chosenAgy.includes('default')"
          :disabled="busy || !saved.default || changes.default === 'unknown' || chosenAgy.includes('default')"
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose('default', 'agy')"
        />{{ tr('设为默认') }}</label
      >
      <button class="wu-link" @click="open('tool')">{{ tr('管理') }}</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>Grok</b>
        <p>
          {{ displayMessage(describe(grok)) }}{{ language() === 'en-US' ? '. ' : '。' }}{{ chosenGrok.length ? chosenGrok
                  .map(
                    (k) =>
                      ({
                        default: tr('默认 AI'),
                        explain: tr('本机分析'),
                        ticket_review: tr('工单审核'),
                      })[k],
                  )
                  .join("、") : tr('开发、分析与审核') }}
        </p>
      </div>
      <span :class="grokReady ? 'wu-ok' : 'wu-muted'">{{ grokChecking ? tr('检查中') : grokReady ? tr('已安装') : tr('需检查安装') }}</span>
      <label v-if="grokReady" class="wu-default"
        ><input
          type="checkbox"
          :aria-label="tr('将本机 Grok 设为默认 AI')"
          :checked="chosenGrok.includes('default')"
          :disabled="busy || !saved.default || changes.default === 'unknown' || chosenGrok.includes('default')"
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose('default', 'grok')"
        />{{ tr('设为默认') }}</label
      >
      <button class="wu-link" @click="open('tool')">{{ tr('管理') }}</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>CodeBuddy</b>
        <p>
          {{ displayMessage(describe(codebuddy)) }}{{ language() === 'en-US' ? '. ' : '。' }}{{ chosenCodebuddy.length ? chosenCodebuddy
                  .map(
                    (k) =>
                      ({
                        default: tr('默认 AI'),
                        explain: tr('本机分析'),
                        ticket_review: tr('工单审核'),
                      })[k],
                  )
                  .join("、") : tr('开发、分析与审核') }}
        </p>
      </div>
      <span :class="codebuddyReady ? 'wu-ok' : 'wu-muted'">{{ codebuddyChecking ? tr('检查中') : codebuddyReady ? tr('已安装') : tr('需检查安装') }}</span>
      <label v-if="codebuddyReady" class="wu-default"
        ><input
          type="checkbox"
          :aria-label="tr('将本机 CodeBuddy 设为默认 AI')"
          :checked="chosenCodebuddy.includes('default')"
          :disabled="busy || !saved.default || changes.default === 'unknown' || chosenCodebuddy.includes('default')"
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose('default', 'codebuddy')"
        />{{ tr('设为默认') }}</label
      >
      <button class="wu-link" @click="open('tool')">{{ tr('管理') }}</button>
    </div>
    <div
      class="wu-row"
      v-for="(m, i) in models.filter((x) => !native.has(x.protocol))"
      :key="i"
    >
      <Layers />
      <div class="wu-grow">
        <b>{{ m.model }}</b>
        <p>
          {{ m.endpoint }} · {{ supportsReview(m) ? tr('分析与审核') : tr('仅分析') }}
        </p>
      </div>
      <span class="wu-muted">{{ active(m) ? tr('已配置') : tr('已保存') }}</span>
      <button
        v-if="active(m)"
        class="wu-link"
        @click="open('model', active(m))"
      >{{ tr(' 管理 ') }}</button>
      <button v-else class="wu-link" :disabled="busy || !!removing || !!removalFailed" @click="remove(m)">
        {{ removing && same(removing, m) ? tr('正在移除…') : tr('移除') }}
      </button>
      <Feedback v-if="removalFailed && same(removalFailed, m)" class="removal-error"
        tone="warning" :title="tr('移除结果尚未确认，请重新读取模型列表。')" reveal>
        <button :disabled="busy" @click="read()">{{ tr('重新读取') }}</button>
      </Feedback>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>{{ tr('本机工具检查') }}</b>
        <p>{{ tr('DSH、AGY 等 · 检查安装或选择其他程序') }}</p>
      </div>
      <button class="wu-link" @click="open('tool')">{{ tr('管理') }}</button>
    </div>
  </div>
  <dialog
    class="wu-dialog"
    :class="{ 'wu-dialog--model': mode === 'model' }"
    ref="dialog"
    aria-labelledby="ai-dialog-title"
    @close="mode = ''"
  >
    <header>
      <div class="wu-dialog-heading">
        <h2 id="ai-dialog-title">
          {{ mode === "tool" ? tr('命令行工具') : mode === "model" ? tr('配置模型') : tr('添加 AI') }}
        </h2>
        <p v-if="mode === 'model'">{{ tr('选择用于分析与审核的服务和模型。') }}</p>
      </div>
      <button
        class="wu-dialog-close"
        type="button"
        :aria-label="tr('关闭')"
        @click="dialog?.close()"
      >
        <X aria-hidden="true" />
      </button>
    </header>
    <template v-if="mode === 'add'">
      <div class="wu-row">
        <Terminal />
        <div>{{ tr(' 命令行工具 ') }}<p>{{ tr('Codex、DSH、Antigravity、Grok、CodeBuddy 等开发工具') }}</p>
        </div>
        <button class="outline" @click="open('tool')">{{ tr('选择工具') }}</button>
      </div>
      <div class="wu-row">
        <Layers />
        <div>{{ tr(' 本机模型或兼容服务 ') }}<p>{{ tr('Ollama、llama.cpp、OpenAI 兼容接口') }}</p>
        </div>
        <button class="primary" @click="open('model')">{{ tr('配置模型') }}</button>
      </div></template
    >
    <template v-if="mode === 'tool'">
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>{{ tr('本机 Codex') }}</b>
          <p>
            {{ checking ? tr('正在检查…') : codexReady ? tr('已核验安装和登录状态') : tr('请检查受支持的 Codex 版本，并在本机登录。') }}
          </p>
        </div>
        <button class="outline" @click="checkCodex" :disabled="checking">{{ tr(' 重新检查 ') }}</button>
      </div>
      <p>{{ tr(' 使用 Codex 时，所选用途的内容会通过本机命令行发送给 OpenAI，可能消耗账号额度。跟随默认的用途也会一起切换。 ') }}</p>
      <label class="wu-row" v-for="k in uses" :key="k">
        <input
          type="checkbox"
          :aria-label="'Codex · ' + {
              default: tr('默认 AI'),
              explain: tr('本机分析'),
              ticket_review: tr('工单审核'),
            }[k]"
          :checked="chosen.includes(k)"
          :disabled="
            busy ||
            !saved[k] || changes[k] === 'unknown' ||
            (!codexReady && !chosen.includes(k)) ||
            (k === 'default' && chosen.includes(k))
          "
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose(k, chosen.includes(k) ? '-1' : 'codex')"
        />
        <span class="wu-grow">{{
          {
            default: tr('设为默认 AI'),
            explain: tr('单独用于本机分析'),
            ticket_review: tr('单独用于工单审核'),
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>{{ tr('本机 DeepSeek Harness') }}</b>
          <p>
            {{ dshChecking ? tr('正在检查…') : dshReady ? tr('已核验安装 · 首次调用时验证账号') : tr('请检查受支持的 DeepSeek Harness 版本。') }}
          </p>
        </div>
        <button class="outline" @click="checkDsh" :disabled="dshChecking">{{ tr(' 重新检查 ') }}</button>
      </div>
      <p>{{ tr(' 使用本机登录账号调用 deepseek-flash，内容会发送给 DeepSeek，可能消耗额度。登录失效时需重新登录，不会自动切换 API Key。 ') }}</p>
      <label class="wu-row" v-for="k in uses" :key="'dsh-' + k">
        <input
          type="checkbox"
          :aria-label="'DeepSeek Harness · ' + {
              default: tr('默认 AI'),
              explain: tr('本机分析'),
              ticket_review: tr('工单审核'),
            }[k]"
          :checked="chosenDsh.includes(k)"
          :disabled="
            busy ||
            !saved[k] || changes[k] === 'unknown' ||
            (!dshReady && !chosenDsh.includes(k)) ||
            (k === 'default' && chosenDsh.includes(k))
          "
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose(k, chosenDsh.includes(k) ? '-1' : 'dsh')"
        />
        <span class="wu-grow">{{
          {
            default: tr('设为默认 AI'),
            explain: tr('单独用于本机分析'),
            ticket_review: tr('单独用于工单审核'),
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>{{ tr('本机 Antigravity') }}</b>
          <p>
            {{ agyChecking ? tr('正在检查…') : agyReady ? tr('已核验安装 · 首次调用时验证账号') : tr('请检查受支持的 Antigravity 版本。') }}
          </p>
        </div>
        <button class="outline" @click="checkAgy" :disabled="agyChecking">{{ tr(' 重新检查 ') }}</button>
      </div>
      <p>{{ tr(' 使用本机登录账号和 Antigravity 命令行默认模型，内容会发送给 Google，可能消耗额度。 ') }}</p>
      <label class="wu-row" v-for="k in uses" :key="'agy-' + k">
        <input
          type="checkbox"
          :aria-label="'Antigravity · ' + {
              default: tr('默认 AI'),
              explain: tr('本机分析'),
              ticket_review: tr('工单审核'),
            }[k]"
          :checked="chosenAgy.includes(k)"
          :disabled="
            busy ||
            !saved[k] || changes[k] === 'unknown' ||
            (!agyReady && !chosenAgy.includes(k)) ||
            (k === 'default' && chosenAgy.includes(k))
          "
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose(k, chosenAgy.includes(k) ? '-1' : 'agy')"
        />
        <span class="wu-grow">{{
          {
            default: tr('设为默认 AI'),
            explain: tr('单独用于本机分析'),
            ticket_review: tr('单独用于工单审核'),
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>{{ tr('本机 Grok') }}</b>
          <p>
            {{ grokChecking ? tr('正在检查…') : grokReady ? tr('已核验安装 · 首次调用时验证账号') : tr('请检查受支持的 Grok 版本。') }}
          </p>
        </div>
        <button class="outline" @click="checkGrok" :disabled="grokChecking">{{ tr(' 重新检查 ') }}</button>
      </div>
      <p>{{ tr(' 使用 Grok 时，所选用途的内容会通过本机命令行发送给 xAI，可能消耗账号额度。跟随默认的用途也会一起切换。 ') }}</p>
      <label class="wu-row" v-for="k in uses" :key="'grok-' + k">
        <input
          type="checkbox"
          :aria-label="'Grok · ' + {
              default: tr('默认 AI'),
              explain: tr('本机分析'),
              ticket_review: tr('工单审核'),
            }[k]"
          :checked="chosenGrok.includes(k)"
          :disabled="
            busy ||
            !saved[k] || changes[k] === 'unknown' ||
            (!grokReady && !chosenGrok.includes(k)) ||
            (k === 'default' && chosenGrok.includes(k))
          "
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose(k, chosenGrok.includes(k) ? '-1' : 'grok')"
        />
        <span class="wu-grow">{{
          {
            default: tr('设为默认 AI'),
            explain: tr('单独用于本机分析'),
            ticket_review: tr('单独用于工单审核'),
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>{{ tr('本机 CodeBuddy') }}</b>
          <p>
            {{ codebuddyChecking ? tr('正在检查…') : codebuddyReady ? tr('已核验安装 · 首次调用时验证账号') : tr('请检查 CodeBuddy 命令行是否安装并登录。') }}
          </p>
        </div>
        <button
          class="outline"
          @click="checkCodebuddy"
          :disabled="codebuddyChecking"
        >{{ tr(' 重新检查 ') }}</button>
      </div>
      <p>{{ tr(' 使用 CodeBuddy 时，所选用途的内容会通过本机命令行发送给 腾讯，可能消耗账号额度。跟随默认的用途也会一起切换。 ') }}</p>
      <label class="wu-row" v-for="k in uses" :key="'codebuddy-' + k">
        <input
          type="checkbox"
          :aria-label="'CodeBuddy · ' + {
              default: tr('默认 AI'),
              explain: tr('本机分析'),
              ticket_review: tr('工单审核'),
            }[k]"
          :checked="chosenCodebuddy.includes(k)"
          :disabled="
            busy ||
            !saved[k] || changes[k] === 'unknown' ||
            (!codebuddyReady && !chosenCodebuddy.includes(k)) ||
            (k === 'default' && chosenCodebuddy.includes(k))
          "
          @change="($event.target as HTMLInputElement).checked = !($event.target as HTMLInputElement).checked; choose(k, chosenCodebuddy.includes(k) ? '-1' : 'codebuddy')"
        />
        <span class="wu-grow">{{
          {
            default: tr('设为默认 AI'),
            explain: tr('单独用于本机分析'),
            ticket_review: tr('单独用于工单审核'),
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <p v-if="message" role="status">{{ displayMessage(message) }}</p>
      <Feedback v-if="toolUse && changes[toolUse]" v-bind="feedback(toolUse)" class="tool-feedback" reveal>
        <button v-if="changes[toolUse] === 'unknown'" :disabled="busy" @click="checkUse(toolUse)">{{ tr('重新读取') }}</button>
      </Feedback>
      <InstallCheck
    /></template>
    <ModelSettings
      :followers="followers"
      v-if="mode === 'model'"
      :initial-purpose="purpose"
      @changed="read"
      @manage-tools="open('tool')"
    />
  </dialog>
  <ModelChange ref="change" />
</template>

<style scoped>
.model-lead .model-icon { flex-shrink:0; width:48px; height:48px; padding:10px; background:#f0ebff; border-radius:14px; color:#6545b9; margin:0 4px; }
.use-feedback { margin-block: 10px; }
.removal-error { flex-basis: 100%; }
.wu-panel .use-feedback { margin: 0 14px 14px; }
.tool-feedback { position: sticky; bottom: 0; z-index: 1; }
.model-lead .default-controls {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}
.model-lead .default-controls select { margin: 0; text-overflow: ellipsis; }
.model-lead h2 { font-size: 20px; }
@media (max-width: 980px) {
  .wu-lead.model-lead > .default-controls { flex-basis: 100%; max-width: 100%; padding-left: 88px; }
}
.wu-dialog:not(.wu-dialog--model) {
  padding: 0 22px 18px;
  scroll-padding: 80px 0 100px;
}
.wu-dialog:not(.wu-dialog--model) > header {
  position: sticky;
  top: 0;
  z-index: 2;
  background: white;
  padding: 14px 0;
  margin: 0;
  border-bottom: 1px solid var(--wu-divider);
}
.wu-dialog > label.wu-row { margin: 0; padding: 10px 14px; }
.wu-dialog > label:has(input:enabled):hover { background: #faf8fe; }
.wu-dialog > label > small { padding: 0; margin: 0; color: var(--wu-muted); }
.wu-dialog > p { font-size: 14px; line-height: 1.65; color: var(--wu-muted); margin: 6px 12px 12px; }
.wu-dialog > div.wu-row { padding: 16px 12px 10px; }
</style>
