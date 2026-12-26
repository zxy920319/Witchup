<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import AskIcon from "./AskIcon.vue";
import FolderButton from "./FolderButton.vue";

import { nextTick, ref, onMounted, onBeforeUnmount, computed } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
import Cleanup from "./Cleanup.vue";
import type { Preview } from "./space";
import FileReview from "./FileReview.vue";
const props = defineProps<{
  id: number;
  path: string;
  label?: string;
  folder: boolean;
  bytes: number;
  size: (n: number | null) => string;
  ask: boolean;
}>();
const emit = defineEmits<{ close: []; settings: []; scope: [] }>();
const store = useInventory();
const dialog = ref<HTMLDialogElement>();
const item = ref<(typeof store.files)[number]>();
const pending = ref(false),
  previewing = ref(false),
  note = ref(""),
  failure = ref(""),
  fileError = ref("");
type Analysis = {
  answer: Record<string, string>;
  model: string;
  generated: number;
  stale: boolean;
};
type Choice = { id: string; label: string };
const answer = ref<Analysis>();
const choices = ref<Choice[]>([]);
const choice = ref("");
const loading = ref(false);
const preferenceKey = "space-map.model";
function remember() {
  try {
    localStorage.setItem(preferenceKey, choice.value);
  } catch {
    /* Storage may be disabled. */
  }
}
async function loadPanel() {
  loading.value = true;
  failure.value = "";
  try {
    const panel = await invoke<{ choices: Choice[]; cached: Analysis | null }>(
      "space_panel",
      args,
    );
    if (!live) return;
    choices.value = panel.choices;
    answer.value = panel.cached ?? undefined;
    let last = "";
    try {
      last = localStorage.getItem(preferenceKey) ?? "";
    } catch {
      /* Use configured default. */
    }
    choice.value =
      choices.value.find((c) => c.id === last)?.id ??
      choices.value[0]?.id ??
      "";
  } catch {
    failure.value = "load";
  } finally {
    loading.value = false;
    if (props.ask && live && !answer.value && choice.value && !failure.value) {
      await nextTick();
      if (live) await ask();
    }
  }
}
const list = ref<Preview>();
const candidates = computed(() => list.value?.rows);
const reviewing = ref(false);
function discard(value = list.value) {
  if (value)
    void invoke("cleanup_discard", { number: value.number }).catch(() => {});
  list.value = undefined;
}
const args = { id: props.id, path: props.path, folder: props.folder };
const restricted = computed(() =>
  props.path.startsWith(":")
    ? "分类"
    : store.archived
      ? "历史快照"
      : store.last?.quick
        ? "扫描"
        : (store.last?.ranges?.length ?? 0) > 1
          ? "多目录盘点"
          : "",
);
const labels = {
  decision: "这是什么，有什么作用",
  evidence: "判断依据",
  limits: "清理影响与不确定性",
  next: "建议怎么做",
};
const errors: Record<string, string> = {
  load: "无法读取上次分析和模型列表。",
  cache: "本次分析未能保存，请稍后重试。",
  settings: "模型配置已变化，请刷新模型列表。",
  route: "请检查模型地址、协议及连接方式。",
  busy: "模型正在处理其他请求，请稍后重试。",
  denied: "已取消，未发送数据。",
  changed: "扫描、授权或模型配置已变化，请重新选择。",
  truncated: "模型回复被截断，请提高输出上限或更换模型。",
  fields: "模型回复缺少有效字段，或单项超过 500 字。",
  invalid: "无法解析模型返回的 JSON，请重试或更换模型。",
  login: "账号验证失败，请在所选命令行工具中重新登录。",
  offline: "无法连接模型服务，请检查网络后重试。",
  timeout: "模型响应超时，请稍后重试。",
  length: "输入超出命令行限制，请缩小分析范围。",
  credential: "无法读取已保存的模型凭据。",
  provider: "模型未响应，请检查连接和超时设置。",
};
let live = true;
onMounted(async () => {
  dialog.value?.showModal();
  if (!store.archived) void loadPanel();
  if (!props.folder && !restricted.value) {
    try {
      item.value = await invoke("map_file", { id: props.id, path: props.path });
    } catch {
      fileError.value = "文件索引不可用，请返回最新扫描。";
    }
  }
});
onBeforeUnmount(() => {
  live = false;
  if (!reviewing.value) discard();
  if (pending.value) void invoke("close_explanation").catch(() => {});
  dialog.value?.close();
});
async function ask() {
  if (pending.value || !choice.value || loading.value) return;
  pending.value = true;
  failure.value = "";
  try {
    const a = await invoke<Analysis>("explain_space", {
      ...args,
      choice: choice.value,
    });
    if (live) answer.value = a;
  } catch (e) {
    failure.value = String(e);
  } finally {
    pending.value = false;
  }
}
async function preview() {
  if (previewing.value) return;
  previewing.value = true;
  note.value = "";
  discard();
  try {
    const result = await invoke<Preview | null>("space_preview", args);
    if (result && !live) discard(result);
    else if (result) list.value = result;
    else note.value = "已取消预览。";
  } catch (e) {
    note.value =
      e === "busy"
        ? "正在处理其他操作，请稍后重试。"
        : "无法核对原范围，请重新选择目录。";
  } finally {
    previewing.value = false;
  }
}
</script>
<template>
  <dialog
    ref="dialog"
    aria-labelledby="space-title"
    @cancel.prevent="emit('close')"
  >
    <header>
      <h2 id="space-title">
        {{ tr('{0}详情 ', label ? tr('对象') : folder ? tr('目录') : tr('文件')) }}</h2>
      <button class="outline" @click="emit('close')">{{ tr('关闭') }}</button>
    </header>
    <b>{{ displayMessage(label) || path }}</b>
    <Cleanup v-if="reviewing && list" :map-preview="list" />
    <template v-else>
      <p v-if="!label">
        {{ id < 0 ? tr('合并结果') : tr('扫描 #{0}', id) }} ·
        {{ folder && (store.filter || store.modelsOnly) ? tr('筛选后') : "" }}{{ tr('逻辑大小 ') }}{{ size(bytes)
        }}<span v-if="item">{{ tr(' · 分配空间 {0}', size(item.allocated)) }}</span>
      </p>
      <p v-if="store.last?.status === 'partial'">{{ tr(' 仅统计已读取的文件，可能不完整。 ') }}</p>
      <div class="tools">
        <template v-if="!store.archived">
          <span v-if="loading" role="status">{{ tr('正在读取本地分析…') }}</span>
          <template v-else-if="choices.length">
            <select
              :aria-label="tr('分析模型')"
              v-model="choice"
              :disabled="pending"
              @change="remember"
            >
              <option v-for="c in choices" :key="c.id" :value="c.id">
                {{ displayMessage(c.label) }}
              </option>
            </select>
            <AskIcon v-if="!pending && !answer && !failure" @click="ask" />
            <button v-else :disabled="pending" @click="ask">
              {{ pending ? tr('等待确认或回复…') : answer ? tr('重新分析') : tr('重试分析') }}
            </button>
          </template>
          <button v-else-if="!failure" @click="emit('settings')">{{ tr(' 配置分析模型 ') }}</button>
        </template>
        <FolderButton v-if="!label" :id="id" :path="path" :folder="folder" />
        <button
          v-if="!restricted"
          class="outline"
          :disabled="previewing"
          @click="preview"
        >
          {{ previewing ? tr('正在核对…') : tr('清理预览') }}
        </button>
      </div>
      <small v-if="!store.archived"
        >{{ tr('{0}发送前请核对预览，不含文件正文。', label ? tr('仅分析所选对象的元数据，不保存本次回复。') : tr('分析结果保存在本机。仅发送名称、常见技术目录名和索引统计。')) }}</small
      >
      <p role="status" v-if="failure">
        {{ displayMessage(errors[failure] ?? errors.provider) }}
        <button
          v-if="failure === 'settings' || failure === 'load'"
          @click="loadPanel"
        >{{ tr(' 刷新模型列表 ') }}</button>
      </p>
      <template v-if="answer">
        <small
          >{{ tr('上次分析 · {0} · {1}', new Date(answer.generated * 1000).toLocaleString(language()), answer.model) }}</small
        >
        <p v-if="answer.stale" role="status">{{ tr('扫描信息已变化，建议重新分析。') }}</p>
        <dl>
          <template v-for="(label, key) in labels" :key="key"
            ><dt>{{ displayMessage(label) }}</dt>
            <dd>{{ answer.answer[key] }}</dd></template
          >
        </dl>
      </template>
      <FileReview v-if="item" :id="id" :file="item" />
      <p v-if="fileError">{{ displayMessage(fileError) }}</p>
      <p v-if="!restricted" class="meta">{{ tr(' 预览只核对{0}，不会删除文件。 ', folder ? tr('该目录及其子目录（不受列表筛选限制）') : tr('该文件')) }}</p>
      <p role="status" v-if="note">{{ displayMessage(note) }}</p>
      <section v-if="candidates">
        <h3>{{ tr('只读预览 · {0} 个候选', candidates.length) }}</h3>
        <p v-if="!candidates.length">{{ tr(' 无符合条件的文件。未核对内容、受保护或已变化的项目会跳过。 ') }}</p>
        <template v-else
          ><p>{{ tr(' 候选逻辑大小 {0}，实际可释放空间未核实。最多核对 200 项，进入清理后逐项勾选。 ', size(candidates.reduce((n, r) => n + r.bytes, 0))) }}</p>
          <button data-review :disabled="pending" @click="reviewing = true">{{ tr(' 在清理中复核 ') }}</button>
          <p v-for="c in candidates.slice(0, 50)" :key="c.relative">
            {{ displayMessage(c.relative) }} · {{ size(c.bytes) }}
          </p>
          <small v-if="candidates.length > 50">{{ tr('仅列出前 50 项') }}</small></template
        >
      </section>
    </template>
  </dialog>
</template>
<style scoped>
select {
  min-width: 0;
  max-width: min(100%, 340px);
  text-overflow: ellipsis;
}
dialog {
  width: min(720px, 90vw);
  max-height: 82vh;
  border: none;
  border-radius: 16px;
  padding: 24px;
  color: inherit;
  overflow-wrap: anywhere;
}
dialog::backdrop {
  background: #21183e66;
}
header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 16px;
}
dt {
  font-weight: 650;
  margin-top: 12px;
}
dd {
  margin: 4px 0;
  white-space: pre-wrap;
  line-height: 1.6;
}
small {
  display: block;
  color: #685f77;
  line-height: 1.6;
  margin-top: 10px;
}
</style>
