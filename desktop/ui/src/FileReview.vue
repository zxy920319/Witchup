<script setup lang="ts">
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
  file: {
    category: string;
    advice?: string | null;
    duplicate: boolean;
    entry: number;
    path: string;
  };
}>();
const privateRoots = ref(false);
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
  if (f.duplicate)
    return "内容重复 · 同一扫描内摘要相同，仍需核对应用引用及备份。";
  return "待确认 · 仅有文件名和扫描信息，来源未知，建议保留。";
});
async function locate() {
  if (pending.value) return;
  pending.value = true;
  message.value = "";
  try {
    if (
      await invoke<boolean>("locate", {
        id: props.id,
        entry: props.file.entry,
        ...(privateRoots.value ? { excludePrivate: true } : {}),
      })
    )
      message.value = "已请求资源管理器选中该项。";
  } catch {
    message.value = "无法定位，请核对扫描根目录、排除目录和文件是否变化。";
  } finally {
    pending.value = false;
  }
}
</script>
<template>
  <details>
    <summary>清理建议</summary>
    <p>依据为本机扫描 #{{ id }} · {{ file.path }}</p>
    <p>{{ advice }}</p>
    <label
      ><input
        v-model="privateRoots"
        type="checkbox"
        :disabled="pending"
      />重新选择原扫描排除的私密目录</label
    >
    <p>尚未确认创建程序或文件用途。清理前请核对是否仍在使用。</p>
    <button class="outline" :disabled="pending" @click="locate">
      定位文件
    </button>
    <div
      v-if="
        file.advice &&
        file.advice !== 'protect' &&
        file.category !== 'protected'
      "
    >
      <select v-model="choice" aria-label="文件清理偏好" :disabled="pending">
        <option value="" disabled>选择文件偏好</option>
        <option v-for="(label, key) in preferences" :key="key" :value="key">
          {{ label }}
        </option>
      </select>
      <button
        class="outline"
        data-prefer
        :disabled="pending || !choice"
        @click="prefer"
      >
        设置偏好
      </button>
      <p>生效期间不列入清理预览。提醒到期后可在清理规则中查看。</p>
    </div>
    <p role="status" v-if="message">{{ message }}</p>
  </details>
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
