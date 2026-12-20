<script setup lang="ts">
import Activity from "./Activity.vue";
import Publishers from "./Publishers.vue";
import WeightActions from "./WeightActions.vue";
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{
  id: number;
  files: { entry: number; path: string; category: string }[];
}>();
type Card = { alternative: string; note: string; source: string };
type Detail = {
  precision: string | null;
  note: string | null;
  candidate: Card | null;
};
type Link = {
  graph: number;
  node: number;
  matches: string[];
  downstream: number[];
};
const kind = ref("workflow"),
  info = ref(""),
  content = ref(""),
  note = ref(""),
  entry = ref(0),
  detail = ref<Detail>(),
  links = ref<Link[]>([]),
  busy = ref(false);
let turn = 0;
function reset() {
  ++turn;
  busy.value = false;
  content.value = "";
  note.value = "";
  entry.value = 0;
  detail.value = undefined;
  links.value = [];
  info.value = "";
}
async function run(action: string) {
  if (busy.value) return;
  const id = ++turn;
  const request =
    action === "read"
      ? { kind: action, entry: entry.value }
      : action === "note"
        ? { kind: action, entry: entry.value, input: note.value }
        : { kind: action, input: content.value };
  busy.value = true;
  info.value = "";
  links.value = [];
  if (action === "read") {
    detail.value = undefined;
    note.value = "";
  }
  try {
    const result = await invoke<boolean | Detail | Link[]>("model_review", {
      id: props.id,
      request,
    });
    if (turn !== id) return;
    if (typeof result === "boolean") {
      if (!result) {
        info.value = "已取消";
        return;
      }
      info.value =
        action === "catalog" ? "建议目录已替换" : "本机实测记录已更新";
      content.value = "";
    } else if (Array.isArray(result)) {
      links.value = result;
      content.value = "";
      if (!result.length) info.value = "未识别到模型依赖";
    } else {
      detail.value = result;
      note.value = result.note ?? "";
    }
  } catch {
    if (turn === id)
      info.value = "未能确认结果，请核对输入格式、大小和扫描状态。";
  } finally {
    if (turn === id) busy.value = false;
  }
}
function hide() {
  if (document.hidden) reset();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  reset();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <details @toggle="!($event.target as HTMLDetailsElement).open && reset()">
    <summary>模型依赖、建议和实测</summary>
    <p>仅在本机处理。请勿粘贴密钥或私人提示词。</p>
    <select
      aria-label="分析方式"
      v-model="kind"
      @change="reset()"
      :disabled="busy"
    >
      <option value="workflow">核对工作流依赖</option>
      <option value="catalog">替换本机建议目录</option>
      <option value="activity">文件占用历史</option>
      <option value="publishers">公开发布者目录</option>
      <option value="weight">独立模型管理</option>
      <option value="read">查看建议与记录实测</option>
    </select>
    <Activity v-if="kind === 'activity'" :files="files" :id="id" />
    <Publishers v-else-if="kind === 'publishers'" />
    <WeightActions v-else-if="kind === 'weight'" :id="id" :files="files" />
    <template v-else-if="kind === 'read'">
      <select
        data-model
        aria-label="本页模型"
        v-model="entry"
        :disabled="busy"
        @change="entry && run('read')"
      >
        <option disabled :value="0">选择本页的完整模型候选</option>
        <option
          v-for="file in files.filter((f) => f.category === 'model')"
          :value="file.entry"
          :key="file.entry"
        >
          {{ file.path }}
        </option>
      </select>
      <template v-if="detail">
        <p>文件名标注精度 {{ detail.precision || "未知" }} · 未验证权重</p>
        <p v-if="detail.candidate">
          按文件名匹配，仅供参考 · {{ detail.candidate.alternative }} ·
          {{ detail.candidate.note }} · {{ detail.candidate.source }}
        </p>
        <p v-else>本机建议目录无同名候选</p>
        <label
          >实测记录 · 仅在本机加密保存，留空保存可清除
          <textarea
            aria-label="实测记录"
            v-model="note"
            :disabled="busy"
            maxlength="1024"
            placeholder="同一工作流的显存峰值、用时、效果和兼容性"
          />
        </label>
        <button class="outline" data-note :disabled="busy" @click="run('note')">
          {{ note.trim() ? "保存实测" : "清除实测" }}
        </button>
      </template>
    </template>
    <template v-else>
      <p v-if="kind === 'workflow'">
        粘贴工作流 JSON，最多 1 MiB。只核对当前扫描候选，不会执行或保存工作流。
      </p>
      <p v-else>
        粘贴 JSON，最多 120000 字节。以文件名为键，每条填写 alternative、note 和
        Hugging Face 公开页面 source。确认后替换整个本机目录。
      </p>
      <textarea
        v-model="content"
        aria-label="粘贴 JSON"
        :disabled="busy"
        placeholder="粘贴 JSON"
        maxlength="1048576"
      />
      <button
        class="outline"
        data-analyze
        :disabled="busy || !content.trim()"
        @click="run(kind)"
      >
        {{ kind === "workflow" ? "核对依赖" : "检查并替换" }}
      </button>
    </template>
    <p role="status" v-if="busy || info">{{ busy ? "正在核对…" : info }}</p>
    <ul v-if="links.length">
      <li v-for="(row, i) in links" :key="i">
        图 {{ row.graph }} · 节点 {{ row.node }} ·
        {{
          row.matches.length > 1
            ? "同名多路径，待确认"
            : row.matches.length
              ? "文件名候选"
              : "缺少模型"
        }}
        {{ row.matches.join("、") }} · 下游
        {{ row.downstream.join("、") || "无" }}
      </li>
    </ul>
  </details>
</template>
<style scoped>
details {
  padding: 12px;
  background: #f7f6fb;
  border-radius: 8px;
  overflow-wrap: anywhere;
}
summary {
  cursor: pointer;
  font-weight: 600;
}
select {
  max-width: 100%;
  margin: 12px 8px 0 0;
}
textarea {
  display: block;
  width: 100%;
  min-height: 84px;
  resize: vertical;
  margin: 10px 0;
  padding: 8px;
  border: 1px solid #c8c3d6;
  border-radius: 6px;
}
ul {
  max-height: 300px;
  overflow: auto;
}
</style>
