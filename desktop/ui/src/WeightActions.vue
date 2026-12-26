<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { computed, ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{
  id: number;
  files: { entry: number; path: string; category: string }[];
}>();
const entry = ref(0),
  mode = ref(""),
  content = ref(""),
  busy = ref(false),
  info = ref(""),
  done = ref(false);
const choices = computed(() =>
  props.files.filter(
    (f) =>
      ["model", "model_disabled"].includes(f.category) &&
      !/[\\/]/.test(f.path) &&
      /\.(gguf|safetensors|onnx)(\.(wumode-vault|witchup-vault|disksense)-disabled)?$/i.test(
        f.path,
      ),
  ),
);
const selected = computed(() =>
  choices.value.find((f) => f.entry === entry.value),
);
const disabled = computed(() => selected.value?.category === "model_disabled");
function reset() {
  mode.value = disabled.value ? "enable" : "register";
  content.value = "";
  info.value = "";
}
async function run() {
  if (!selected.value || done.value || busy.value) return;
  const kind = mode.value;
  if (
    (kind === "enable") !== disabled.value ||
    (!disabled.value && !content.value.trim())
  )
    return;
  if (
    kind === "register" &&
    (!content.value.startsWith("https://huggingface.co/") ||
      /[?#@]|hf_/i.test(content.value))
  ) {
    info.value = "请仅填写 Hugging Face 公开直链，不含密钥、查询参数或片段。";
    content.value = "";
    return;
  }
  const action =
    kind === "register"
      ? { kind, source: content.value }
      : kind === "enable"
        ? { kind }
        : { kind, workflow: content.value };
  busy.value = true;
  info.value = "";
  content.value = "";
  try {
    if (
      !(await invoke<boolean>("weight_action", {
        id: props.id,
        entry: entry.value,
        action,
      }))
    ) {
      info.value = "已取消。";
      return;
    }
    done.value = kind !== "register";
    info.value = done.value
      ? "已完成，请重新扫描。隔离项可在清理页恢复。"
      : "已核对摘要并在本机登记来源，尚未验证远端可用性。";
  } catch {
    info.value =
      "未确认操作。请检查扫描状态、占用、来源、工作流、同名冲突和隔离记录。";
  } finally {
    busy.value = false;
  }
}
function hide() {
  if (document.hidden) content.value = "";
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => document.removeEventListener("visibilitychange", hide));
</script>
<template>
  <p>{{ tr(' 先对独立模型目录启用内容检测。仅支持根目录下单个 GGUF、Safetensors 或 ONNX 权重。仓库、分片和组件请用原软件管理。 ') }}</p>
  <select
    :aria-label="tr('独立权重')"
    v-model="entry"
    @change="reset"
    :disabled="busy || done"
  >
    <option disabled :value="0">{{ tr('选择本页权重') }}</option>
    <option v-for="row in choices" :key="row.entry" :value="row.entry">
      {{ row.path }}
    </option>
  </select>
  <template v-if="selected && !done">
    <select
      v-if="!disabled"
      :aria-label="tr('模型操作')"
      v-model="mode"
      @change="
        content = '';
        info = '';
      "
      :disabled="busy"
    >
      <option value="register">{{ tr('登记公开来源') }}</option>
      <option value="disable">{{ tr('停用') }}</option>
      <option value="hold">{{ tr('隔离已登记模型') }}</option>
    </select>
    <input
      v-if="mode === 'register'"
      type="url"
      autocomplete="off"
      :aria-label="tr('公开模型直链')"
      maxlength="1024"
      :placeholder="tr('https://huggingface.co/组织/仓库/resolve/版本/文件')"
      :disabled="busy"
      v-model="content"
    />
    <template v-else-if="!disabled"
      ><p>{{ tr(' 目录中须只有该权重和一份 API 格式工作流。粘贴这份 JSON 原文，系统将核对摘要和引用。不会检查外部脚本。若还有其他引用，请勿继续。 ') }}</p>
      <textarea
        :aria-label="tr('独立模型工作流')"
        maxlength="1048576"
        :disabled="busy"
        v-model="content"
      />
    </template>
    <button
      class="outline"
      data-weight
      :disabled="busy || (!disabled && !content.trim())"
      @click="run"
    >
      {{ disabled ? tr('恢复文件名') : tr('选择原目录并核对') }}
    </button>
  </template>
  <p role="status" v-if="info || busy">{{ busy ? tr('正在核对…') : displayMessage(info) }}</p>
</template>
<style scoped>
select {
  margin-right: 8px;
  max-width: 100%;
}
input,
textarea {
  width: 100%;
  display: block;
  padding: 9px;
  margin: 10px 0;
  border-radius: 6px;
  border: 1px solid #c8c3d6;
}
textarea {
  min-height: 84px;
}
</style>
