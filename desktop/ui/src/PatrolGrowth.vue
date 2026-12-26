<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { computed } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { ref } from "vue";
import ScanChanges from "./ScanChanges.vue";
import type { Scan } from "./inventory";
const props = defineProps<{
  alert: {
    scan: number;
    previous: number;
    elapsed: number;
    bytes: number;
    level: number;
  };
  history: Scan[];
  size: (bytes: number) => string;
}>();
defineEmits<{ cleanup: [] }>();
const files = ref<[string, number][]>();
const loading = ref(false);
const error = ref("");
async function action(folder = false) {
  if (loading.value) return;
  loading.value = true;
  error.value = "";
  try {
    if (folder)
      await invoke("patrol", {
        action: { kind: "folder", scan: props.alert.scan },
        period: "day",
      });
    else
      files.value = await invoke<[string, number][]>("patrol_files", {
        scan: props.alert.scan,
      });
  } catch (e) {
    error.value = String(e);
  } finally {
    loading.value = false;
  }
}
const record = computed(() =>
  props.history.find((s) => s.id === props.alert.scan),
);
const duration = computed(() => {
  const seconds = props.alert.elapsed;
  const minutes = Math.floor(seconds / 60);
  if (!minutes) return "不到 1 分钟";
  const hours = Math.floor(minutes / 60);
  return [hours && hours + " 小时", minutes % 60 && (minutes % 60) + " 分钟"]
    .filter(Boolean)
    .join(" ");
});
</script>
<template>
  <section class="notice patrol-growth">
    <strong role="alert"
      >{{ tr('{0} · {1}内增加 {2}', displayMessage(["", "值得关注", "明显增长", "严重增长"][alert.level]), displayMessage(duration), size(alert.bytes)) }}</strong
    >
    <p>{{ tr('扫描 #{0} 至 #{1} · 按文件逻辑大小计算', alert.previous, alert.scan) }}</p>
    <ScanChanges
      v-if="record?.available && record.change"
      :key="record.id"
      :scan="record"
      :label="record.ranges?.join('、') || tr('巡检目录')"
      :size="size"
    />
    <p v-else>{{ tr('本次对比明细暂不可用，请查看扫描历史。') }}</p>
    <div class="actions">
      <button :disabled="loading" @click="action()">{{ tr('查看增长文件') }}</button>
      <button :disabled="loading" @click="action(true)">{{ tr('打开巡检目录') }}</button>
      <button @click="$emit('cleanup')">{{ tr('进入清理预览') }}</button>
    </div>
    <p v-if="error" role="alert">{{ displayMessage(error) }}</p>
    <p v-if="loading">{{ tr('正在读取…') }}</p>
    <template v-if="files">
      <p>{{ tr('按增长量排序，最多列出 50 个文件。移动或重命名也可能显示为新增。') }}</p>
      <div v-for="[path, bytes] in files" :key="path" class="file">
        <span>{{ path }}</span
        ><b>+{{ size(bytes) }}</b>
      </div>
    </template>
  </section>
</template>
<style scoped>
.actions,
.file {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  margin-top: 8px;
}
.file {
  justify-content: space-between;
  border-top: 1px solid #879a9b50;
  padding-top: 6px;
}
.file span {
  flex: 1;
  min-width: 0;
}
.patrol-growth {
  display: block;
  overflow-wrap: anywhere;
}
.patrol-growth p {
  margin: 6px 0;
}
</style>
