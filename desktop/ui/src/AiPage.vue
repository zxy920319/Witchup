<script setup lang="ts">
import { ref, onMounted, computed, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { Terminal, Monitor, ListChecks, Layers, X } from "@lucide/vue";
import DeviceArt from "./DeviceArt.vue";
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
  };
  revision: number;
  invalid: boolean;
};
const saved = ref<Partial<Record<Use, Profile>>>({});
const rows = [
  { id: "explain", label: "本机分析", icon: Monitor },
  { id: "ticket_review", label: "工单审核", icon: ListChecks },
] as const;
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
function describe(m: Model) {
  return m.protocol === "codex"
    ? "本机命令行 · 使用 Codex 登录，内容发送给 OpenAI"
    : m.protocol === "dsh"
      ? "本机命令行 · 使用 DeepSeek Harness 登录，内容发送给 DeepSeek"
      : m.protocol === "agy"
        ? "本机命令行 · 使用 Antigravity 登录，内容发送给 Google"
        : m.protocol === "grok"
          ? "本机命令行 · 使用 Grok 登录，内容发送给 xAI"
          : m.protocol === "codebuddy"
            ? "本机命令行 · 使用 CodeBuddy 登录，内容发送给腾讯"
            : m.endpoint;
}
function same(a?: Model | null, b?: Model | null) {
  return a?.protocol === "codex" ||
    a?.protocol === "dsh" ||
    a?.protocol === "agy" ||
    a?.protocol === "grok" ||
    a?.protocol === "codebuddy"
    ? a.protocol === b?.protocol
    : JSON.stringify(a) === JSON.stringify(b);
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
async function remove(m: Model) {
  if (active(m)) return;
  try {
    await invoke("ai_catalog", { remove: m });
    await read();
  } catch {
    message.value = "无法移除模型。";
  }
}
const dialog = ref<HTMLDialogElement>(),
  mode = ref(""),
  purpose = ref<Use>("default"),
  message = ref(""),
  busy = ref(false);
let generation = 0;
async function read() {
  const id = ++generation;
  try {
    const profiles = await Promise.all(
      uses.map((purpose) =>
        invoke<Profile>("model_settings_read", { purpose }),
      ),
    );
    const catalog = await invoke<Model[]>("ai_catalog", { remove: null });
    if (id === generation)
      library.value = Array.isArray(catalog) ? catalog : [];
    if (id === generation)
      saved.value = Object.fromEntries(uses.map((p, i) => [p, profiles[i]]));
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
    ? "配置需要检查"
    : s?.preference?.model || (p === "default" ? "尚未选择 AI" : "跟随默认");
}
async function open(view: string, p: Use = "default") {
  mode.value = view;
  purpose.value = p;
  await nextTick();
  if (!dialog.value?.open) dialog.value?.showModal();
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
  if (!profile || busy.value) return;
  busy.value = true;
  try {
    const preference =
      source === "codex"
        ? codex
        : source === "dsh"
          ? dsh
          : source === "agy"
            ? agy
            : source === "grok"
              ? grok
              : source === "codebuddy"
                ? codebuddy
                : models.value[Number(source)];
    if (preference?.protocol === "codex" && !codexReady.value) return;
    if (preference?.protocol === "dsh" && !dshReady.value) return;
    if (preference?.protocol === "agy" && !agyReady.value) return;
    if (preference?.protocol === "grok" && !grokReady.value) return;
    if (preference?.protocol === "codebuddy" && !codebuddyReady.value) return;
    if (
      source !== "-1" &&
      (!preference || preference.credential !== "anonymous")
    )
      return;
    await invoke("model_settings_update", {
      purpose: p,
      expected: profile.revision,
      edit:
        source !== "-1" ? { action: "save", preference } : { action: "clear" },
    });
    message.value = "已保存。后续任务使用新设置。";
    if (mode.value === "tool") dialog.value?.close();
  } catch {
    message.value = "未确认更改，请重新核对。";
  } finally {
    await read();
    busy.value = false;
  }
}
</script>
<template>
  <div class="wu-lead">
    <DeviceArt :ok="!!saved.default?.preference" />
    <div class="wu-grow">
      <span class="wu-kicker">默认 AI</span>
      <h2>{{ name("default") }}</h2>
      <p>
        {{
          saved.default?.preference
            ? describe(saved.default.preference)
            : "选择用于分析和审核的模型"
        }}
        · 更改只影响之后的任务。
      </p>
    </div>
    <div>
      <select
        v-if="models.length"
        aria-label="默认 AI"
        :disabled="busy"
        :value="selected('default')"
        @change="assign('default', $event)"
      >
        <option disabled value="-1">选择默认 AI</option>
        <option
          v-for="(m, i) in models"
          :key="i"
          :value="i"
          :disabled="
            m.credential !== 'anonymous' ||
            (m.protocol === 'codex' && !codexReady) ||
            (m.protocol === 'dsh' && !dshReady) ||
            (m.protocol === 'agy' && !agyReady) ||
            (m.protocol === 'grok' && !grokReady) ||
            (m.protocol === 'codebuddy' && !codebuddyReady)
          "
        >
          {{ m.model }} ·
          {{
            m.protocol === "codex" || m.protocol === "dsh" || m.protocol === "agy" || m.protocol === "grok" || m.protocol === "codebuddy"
              ? "本机命令行"
              : m.endpoint
          }}
        </option></select
      ><button
        class="outline"
        data-model-settings
        :aria-expanded="mode === 'model'"
        @click="open('model')"
      >
        {{ models.length ? "配置模型" : "切换默认 AI" }}
      </button>
    </div>
  </div>
  <p role="status" v-if="message">{{ message }}</p>
  <h2 class="wu-title">按用途选择</h2>
  <div class="wu-panel">
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>开发任务</b>
        <p>
          本机工作树任务可选择 Codex、DeepSeek Harness、Antigravity、Grok 或 CodeBuddy。Hub
          受托任务沿用手机上选择的工具。
        </p>
      </div>
      <button class="wu-link" @click="open('tool')">
        管理本机工具
      </button>
    </div>
    <div class="wu-row" v-for="r in rows" :key="r.id">
      <component :is="r.icon" />
      <div class="wu-grow">
        <b>{{ r.label }}</b>
        <p>
          {{
            r.id === "explain"
              ? "解释 CPU 采样和空间地图中的文件、目录"
              : "使用 Codex 时，Hub 会在发送前提示确认"
          }}
        </p>
      </div>
      <select
        :aria-label="r.label"
        :disabled="busy"
        :value="selected(r.id)"
        @change="assign(r.id, $event)"
      >
        <option value="-1">跟随默认 · {{ name("default") }}</option>
        <option
          v-for="(m, i) in models"
          :key="i"
          :value="i"
          :disabled="
            m.credential !== 'anonymous' ||
            (m.protocol === 'codex' && !codexReady) ||
            (m.protocol === 'dsh' && !dshReady) ||
            (m.protocol === 'agy' && !agyReady) ||
            (m.protocol === 'grok' && !grokReady) ||
            (m.protocol === 'codebuddy' && !codebuddyReady)
          "
        >
          {{ m.model }} ·
          {{
            m.protocol === "codex" || m.protocol === "dsh" || m.protocol === "agy" || m.protocol === "grok" || m.protocol === "codebuddy"
              ? "本机命令行"
              : m.endpoint
          }}
        </option>
        <option value="edit">单独配置…</option>
      </select>
    </div>
  </div>
  <h2 class="wu-title">
    我的 AI<button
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
    >
      重新检查
    </button>
  </h2>
  <div class="wu-panel">
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>Codex</b>
        <p>
          {{ describe(codex) }}。{{
            chosen.length
              ? chosen
                  .map(
                    (k) =>
                      ({
                        default: "默认 AI",
                        explain: "本机分析",
                        ticket_review: "工单审核",
                      })[k],
                  )
                  .join("、")
              : "开发、分析与审核"
          }}
        </p>
      </div>
      <span :class="codexReady ? 'wu-ok' : 'wu-muted'">{{
        checking ? "检查中" : codexReady ? "可用" : "需检查安装或登录"
      }}</span>
      <label v-if="codexReady" class="wu-default"
        ><input
          type="checkbox"
          aria-label="将本机 Codex 设为默认 AI"
          :checked="chosen.includes('default')"
          :disabled="busy || !saved.default || chosen.includes('default')"
          @change="choose('default', 'codex')"
        />设为默认</label
      >
      <button class="wu-link" @click="open('tool')">管理</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>DeepSeek Harness</b>
        <p>
          {{ describe(dsh) }}。{{
            chosenDsh.length
              ? chosenDsh
                  .map(
                    (k) =>
                      ({
                        default: "默认 AI",
                        explain: "本机分析",
                        ticket_review: "工单审核",
                      })[k],
                  )
                  .join("、")
              : "分析与审核"
          }}
        </p>
      </div>
      <span :class="dshReady ? 'wu-ok' : 'wu-muted'">{{
        dshChecking
          ? "检查中"
          : dshReady
            ? "已安装"
            : "需检查安装"
      }}</span>
      <label v-if="dshReady" class="wu-default"
        ><input
          type="checkbox"
          aria-label="将本机 DeepSeek Harness 设为默认 AI"
          :checked="chosenDsh.includes('default')"
          :disabled="busy || !saved.default || chosenDsh.includes('default')"
          @change="choose('default', 'dsh')"
        />设为默认</label
      >
      <button class="wu-link" @click="open('tool')">管理</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>Antigravity</b>
        <p>
          {{ describe(agy) }}。{{
            chosenAgy.length
              ? chosenAgy
                  .map(
                    (k) =>
                      ({
                        default: "默认 AI",
                        explain: "本机分析",
                        ticket_review: "工单审核",
                      })[k],
                  )
                  .join("、")
              : "开发、分析与审核"
          }}
        </p>
      </div>
      <span :class="agyReady ? 'wu-ok' : 'wu-muted'">{{
        agyChecking
          ? "检查中"
          : agyReady
            ? "已安装"
            : "需检查安装"
      }}</span>
      <label v-if="agyReady" class="wu-default"
        ><input
          type="checkbox"
          aria-label="将本机 Antigravity 设为默认 AI"
          :checked="chosenAgy.includes('default')"
          :disabled="busy || !saved.default || chosenAgy.includes('default')"
          @change="choose('default', 'agy')"
        />设为默认</label
      >
      <button class="wu-link" @click="open('tool')">管理</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>Grok</b>
        <p>
          {{ describe(grok) }}。{{
            chosenGrok.length
              ? chosenGrok
                  .map(
                    (k) =>
                      ({
                        default: "默认 AI",
                        explain: "本机分析",
                        ticket_review: "工单审核",
                      })[k],
                  )
                  .join("、")
              : "开发、分析与审核"
          }}
        </p>
      </div>
      <span :class="grokReady ? 'wu-ok' : 'wu-muted'">{{
        grokChecking
          ? "检查中"
          : grokReady
            ? "已安装"
            : "需检查安装"
      }}</span>
      <label v-if="grokReady" class="wu-default"
        ><input
          type="checkbox"
          aria-label="将本机 Grok 设为默认 AI"
          :checked="chosenGrok.includes('default')"
          :disabled="busy || !saved.default || chosenGrok.includes('default')"
          @change="choose('default', 'grok')"
        />设为默认</label
      >
      <button class="wu-link" @click="open('tool')">管理</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>CodeBuddy</b>
        <p>
          {{ describe(codebuddy) }}。{{
            chosenCodebuddy.length
              ? chosenCodebuddy
                  .map(
                    (k) =>
                      ({
                        default: "默认 AI",
                        explain: "本机分析",
                        ticket_review: "工单审核",
                      })[k],
                  )
                  .join("、")
              : "开发、分析与审核"
          }}
        </p>
      </div>
      <span :class="codebuddyReady ? 'wu-ok' : 'wu-muted'">{{
        codebuddyChecking
          ? "检查中"
          : codebuddyReady
            ? "已安装"
            : "需检查安装"
      }}</span>
      <label v-if="codebuddyReady" class="wu-default"
        ><input
          type="checkbox"
          aria-label="将本机 CodeBuddy 设为默认 AI"
          :checked="chosenCodebuddy.includes('default')"
          :disabled="busy || !saved.default || chosenCodebuddy.includes('default')"
          @change="choose('default', 'codebuddy')"
        />设为默认</label
      >
      <button class="wu-link" @click="open('tool')">管理</button>
    </div>
    <div
      class="wu-row"
      v-for="(m, i) in models.filter(
        (x) =>
          x.protocol !== 'codex' &&
          x.protocol !== 'dsh' &&
          x.protocol !== 'agy' &&
          x.protocol !== 'grok' &&
          x.protocol !== 'codebuddy',
      )"
      :key="i"
    >
      <Layers />
      <div class="wu-grow">
        <b>{{ m.model }}</b>
        <p>{{ m.endpoint }} · 分析与审核</p>
      </div>
      <span class="wu-muted">{{ active(m) ? "已配置" : "已保存" }}</span>
      <button
        v-if="active(m)"
        class="wu-link"
        @click="open('model', active(m))"
      >
        管理
      </button>
      <button v-else class="wu-link" @click="remove(m)">移除</button>
    </div>
    <div class="wu-row">
      <Terminal />
      <div class="wu-grow">
        <b>本机工具检查</b>
        <p>DSH、AGY 等 · 检查安装或选择其他程序</p>
      </div>
      <button class="wu-link" @click="open('tool')">管理</button>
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
          {{
            mode === "tool"
              ? "命令行工具"
              : mode === "model"
                ? "配置模型"
                : "添加 AI"
          }}
        </h2>
        <p v-if="mode === 'model'">选择用于分析与审核的服务和模型。</p>
      </div>
      <button
        class="wu-dialog-close"
        type="button"
        aria-label="关闭"
        @click="dialog?.close()"
      >
        <X aria-hidden="true" />
      </button>
    </header>
    <template v-if="mode === 'add'">
      <div class="wu-row">
        <Terminal />
        <div>
          命令行工具
          <p>Codex、DSH、Antigravity、Grok、CodeBuddy 等开发工具</p>
        </div>
        <button class="outline" @click="open('tool')">选择工具</button>
      </div>
      <div class="wu-row">
        <Layers />
        <div>
          本机模型或兼容服务
          <p>Ollama、llama.cpp、OpenAI 兼容接口</p>
        </div>
        <button class="primary" @click="open('model')">配置模型</button>
      </div></template
    >
    <template v-if="mode === 'tool'">
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>本机 Codex</b>
          <p>
            {{
              checking
                ? "正在检查…"
                : codexReady
                  ? "已核验安装和登录状态"
                  : "请检查受支持的 Codex 版本，并在本机登录。"
            }}
          </p>
        </div>
        <button class="outline" @click="checkCodex" :disabled="checking">
          重新检查
        </button>
      </div>
      <p>
        使用 Codex 时，所选用途的内容会通过本机命令行发送给
        OpenAI，可能消耗账号额度。跟随默认的用途也会一起切换。
      </p>
      <label class="wu-row" v-for="k in uses" :key="k">
        <input
          type="checkbox"
          :aria-label="
            'Codex · ' +
            {
              default: '默认 AI',
              explain: '本机分析',
              ticket_review: '工单审核',
            }[k]
          "
          :checked="chosen.includes(k)"
          :disabled="
            busy ||
            !saved[k] ||
            (!codexReady && !chosen.includes(k)) ||
            (k === 'default' && chosen.includes(k))
          "
          @change="choose(k, chosen.includes(k) ? '-1' : 'codex')"
        />
        <span class="wu-grow">{{
          {
            default: "设为默认 AI",
            explain: "单独用于本机分析",
            ticket_review: "单独用于工单审核",
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>本机 DeepSeek Harness</b>
          <p>
            {{
              dshChecking
                ? "正在检查…"
                : dshReady
                  ? "已核验安装 · 使用本机 DeepSeek Harness 已登录的账号"
                  : "请检查受支持的 DeepSeek Harness 版本。"
            }}
          </p>
        </div>
        <button class="outline" @click="checkDsh" :disabled="dshChecking">
          重新检查
        </button>
      </div>
      <p>
        使用 DeepSeek Harness 时，所选用途的内容会通过本机命令行发送给
        DeepSeek，可能消耗账号额度。跟随默认的用途也会一起切换。
      </p>
      <label class="wu-row" v-for="k in uses" :key="'dsh-' + k">
        <input
          type="checkbox"
          :aria-label="
            'DeepSeek Harness · ' +
            {
              default: '默认 AI',
              explain: '本机分析',
              ticket_review: '工单审核',
            }[k]
          "
          :checked="chosenDsh.includes(k)"
          :disabled="
            busy ||
            !saved[k] ||
            (!dshReady && !chosenDsh.includes(k)) ||
            (k === 'default' && chosenDsh.includes(k))
          "
          @change="choose(k, chosenDsh.includes(k) ? '-1' : 'dsh')"
        />
        <span class="wu-grow">{{
          {
            default: "设为默认 AI",
            explain: "单独用于本机分析",
            ticket_review: "单独用于工单审核",
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>本机 Antigravity</b>
          <p>
            {{
              agyChecking
                ? "正在检查…"
                : agyReady
                  ? "已核验安装 · 使用本机 Antigravity 已登录的账号"
                  : "请检查受支持的 Antigravity 版本。"
            }}
          </p>
        </div>
        <button class="outline" @click="checkAgy" :disabled="agyChecking">
          重新检查
        </button>
      </div>
      <p>
        使用 Antigravity 时，所选用途的内容会通过本机命令行发送给
        Google，可能消耗账号额度。跟随默认的用途也会一起切换。
      </p>
      <label class="wu-row" v-for="k in uses" :key="'agy-' + k">
        <input
          type="checkbox"
          :aria-label="
            'Antigravity · ' +
            {
              default: '默认 AI',
              explain: '本机分析',
              ticket_review: '工单审核',
            }[k]
          "
          :checked="chosenAgy.includes(k)"
          :disabled="
            busy ||
            !saved[k] ||
            (!agyReady && !chosenAgy.includes(k)) ||
            (k === 'default' && chosenAgy.includes(k))
          "
          @change="choose(k, chosenAgy.includes(k) ? '-1' : 'agy')"
        />
        <span class="wu-grow">{{
          {
            default: "设为默认 AI",
            explain: "单独用于本机分析",
            ticket_review: "单独用于工单审核",
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>本机 Grok</b>
          <p>
            {{
              grokChecking
                ? "正在检查…"
                : grokReady
                  ? "已核验安装 · 使用本机 Grok 已登录的账号"
                  : "请检查受支持的 Grok 版本。"
            }}
          </p>
        </div>
        <button class="outline" @click="checkGrok" :disabled="grokChecking">
          重新检查
        </button>
      </div>
      <p>
        使用 Grok 时，所选用途的内容会通过本机命令行发送给
        xAI，可能消耗账号额度。跟随默认的用途也会一起切换。
      </p>
      <label class="wu-row" v-for="k in uses" :key="'grok-' + k">
        <input
          type="checkbox"
          :aria-label="
            'Grok · ' +
            {
              default: '默认 AI',
              explain: '本机分析',
              ticket_review: '工单审核',
            }[k]
          "
          :checked="chosenGrok.includes(k)"
          :disabled="
            busy ||
            !saved[k] ||
            (!grokReady && !chosenGrok.includes(k)) ||
            (k === 'default' && chosenGrok.includes(k))
          "
          @change="choose(k, chosenGrok.includes(k) ? '-1' : 'grok')"
        />
        <span class="wu-grow">{{
          {
            default: "设为默认 AI",
            explain: "单独用于本机分析",
            ticket_review: "单独用于工单审核",
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <div class="wu-row">
        <Terminal />
        <div class="wu-grow">
          <b>本机 CodeBuddy</b>
          <p>
            {{
              codebuddyChecking
                ? "正在检查…"
                : codebuddyReady
                  ? "已核验 PATH 上的 CodeBuddy · 使用本机已登录的账号"
                  : "请检查 CodeBuddy 命令行是否安装并登录。"
            }}
          </p>
        </div>
        <button class="outline" @click="checkCodebuddy" :disabled="codebuddyChecking">
          重新检查
        </button>
      </div>
      <p>
        使用 CodeBuddy 时，所选用途的内容会通过本机命令行发送给
        腾讯，可能消耗账号额度。跟随默认的用途也会一起切换。
      </p>
      <label class="wu-row" v-for="k in uses" :key="'codebuddy-' + k">
        <input
          type="checkbox"
          :aria-label="
            'CodeBuddy · ' +
            {
              default: '默认 AI',
              explain: '本机分析',
              ticket_review: '工单审核',
            }[k]
          "
          :checked="chosenCodebuddy.includes(k)"
          :disabled="
            busy ||
            !saved[k] ||
            (!codebuddyReady && !chosenCodebuddy.includes(k)) ||
            (k === 'default' && chosenCodebuddy.includes(k))
          "
          @change="choose(k, chosenCodebuddy.includes(k) ? '-1' : 'codebuddy')"
        />
        <span class="wu-grow">{{
          {
            default: "设为默认 AI",
            explain: "单独用于本机分析",
            ticket_review: "单独用于工单审核",
          }[k]
        }}</span><small>{{ name(k) }}</small>
      </label>
      <p v-if="message" role="status">{{ message }}</p>
      <InstallCheck
    /></template>
    <ModelSettings
      v-if="mode === 'model'"
      :initial-purpose="purpose"
      @changed="read"
      @manage-tools="open('tool')"
    />
  </dialog>
</template>
