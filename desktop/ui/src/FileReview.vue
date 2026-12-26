<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { ref, computed } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { preferences } from "./preferences";
const choice = ref("");
async function prefer() {
  if (!choice.value || pending.value) return;
  pending.value = true;
  message.value = "";
  try {
    const saved = await invoke<boolean>("file_preference", {
      id: props.id,
      entry: props.file.entry,
      choice: choice.value,
    });
    message.value = saved ? "已保存，可在清理规则中查看或撤销。" : "已取消。";
    if (saved) choice.value = "";
  } catch {
    message.value = "无法确认偏好，请核对文件、原扫描根目录和本机清理规则。";
  } finally {
    pending.value = false;
  }
}
const props = defineProps<{
  id: number;
  readonly?: boolean;
  file: {
    category: string;
    advice?: string | null;
    duplicate: boolean;
    entry: number;
    path: string;
  };
}>();

const pending = ref(false),
  message = ref("");
const advice = computed(() => {
  const f = props.file;
  if (f.advice === "protect" || f.category === "protected")
    return "受保护 · 命中保护目录、文件类型或链接规则，请通过所属软件管理。";
  if (f.advice === "download")
    return "核查下载 · 扫描时至少 14 天未修改，请确认下载队列与续传状态。";
  if (f.advice === "temporary")
    return "旧临时文件 · 缓存路径及扩展名匹配，扫描时至少 30 天未修改。请核对占用和调试用途。";
  if (f.category.startsWith("model"))
    return "模型候选 · 先核对模型目录、下载状态和应用引用。";
  return "待确认 · 仅有文件名和扫描信息，来源未知，建议保留。";
});
</script>
<template>
  <details>
    <summary>{{ tr('清理建议') }}</summary>
    <p>{{ id < 0 ? tr('合并结果') : tr('本机扫描 #{0}', id) }} · {{ file.path }}</p>
    <p>{{ displayMessage(advice) }}</p>
    <p>{{ tr('尚未确认创建程序或文件用途。清理前请核对是否仍在使用。') }}</p>
    <div
      v-if="
        !readonly &&
        file.advice &&
        file.advice !== 'protect' &&
        file.category !== 'protected'
      "
    >
      <select v-model="choice" :aria-label="tr('文件清理偏好')" :disabled="pending">
        <option value="" disabled>{{ tr('选择文件偏好') }}</option>
        <option v-for="(label, key) in preferences" :key="key" :value="key">
          {{ displayMessage(label) }}
        </option>
      </select>
      <button
        class="outline"
        data-prefer
        :disabled="pending || !choice"
        @click="prefer"
      >{{ tr(' 设置偏好 ') }}</button>
      <p>{{ tr('生效期间不列入清理预览。提醒到期后可在清理规则中查看。') }}</p>
    </div>
  </details>
  <p role="status" v-if="message">{{ displayMessage(message) }}</p>
</template>
<style scoped>
summary {
  cursor: pointer;
  color: #543794;
}
details {
  text-align: left;
  white-space: normal;
  width: 90px;
}
details[open] {
  width: 180px;
}
p {
  font-size: 13px;
  line-height: 1.55;
}
button {
  padding: 6px 10px;
}
</style>
