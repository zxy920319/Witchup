<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import Activity from "./Activity.vue";
import Publishers from "./Publishers.vue";
import WeightActions from "./WeightActions.vue";
import { ref, watch, onBeforeUnmount } from "vue";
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
  document?: number;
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
watch(() => props.id, reset, { flush: "sync" });
async function workflows(id: number) {
  const inputs = content.value.split(/^[ \t]*---[ \t]*\r?$/m, 9);
  if (
    inputs.length > 8 ||
    new TextEncoder().encode(content.value).length > 1048576
  ) {
    info.value = "最多 8 份工作流，总计不超过 1 MiB。";
    return;
  }
  const combined: Link[] = [];
  const failed: number[] = [];
  const empty: number[] = [];
  for (const [index, input] of inputs.entries()) {
    if (turn !== id) return;
    try {
      if (!input.trim()) throw new Error();
      const rows = await invoke<Link[]>("model_review", {
        id: props.id,
        request: { kind: "workflow", input: input.trim() },
      });
      if (turn !== id) return;
      if (rows.length === 0) empty.push(index + 1);
      if (combined.length + rows.length > 1024) {
        info.value = "依赖超过 1024 条，请分批核对。";
        return;
      }
      for (const row of rows) combined.push({ ...row, document: index + 1 });
    } catch {
      if (turn !== id) return;
      failed.push(index + 1);
    }
  }
  links.value = combined;
  if (!failed.length) content.value = "";
  info.value = [
    failed.length
      ? "未能核对第 " + failed.join("、") + " 份，请检查格式和扫描状态。"
      : "",
    empty.length ? "第 " + empty.join("、") + " 份未识别到模型依赖。" : "",
  ].join("");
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
    if (action === "workflow") return await workflows(id);
    const result = await invoke<boolean | Detail>("model_review", {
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
    <summary>{{ tr('模型依赖、建议和实测') }}</summary>
    <p>{{ tr('仅在本机处理。请勿粘贴密钥或私人提示词。') }}</p>
    <select
      :aria-label="tr('分析方式')"
      v-model="kind"
      @change="reset()"
      :disabled="busy"
    >
      <option value="workflow">{{ tr('核对工作流依赖') }}</option>
      <option value="catalog">{{ tr('替换本机建议目录') }}</option>
      <option value="activity">{{ tr('文件占用历史') }}</option>
      <option value="publishers">{{ tr('公开发布者目录') }}</option>
      <option value="weight">{{ tr('独立模型管理') }}</option>
      <option value="read">{{ tr('查看建议与记录实测') }}</option>
    </select>
    <Activity v-if="kind === 'activity'" :files="files" :id="id" />
    <Publishers v-else-if="kind === 'publishers'" />
    <WeightActions v-else-if="kind === 'weight'" :id="id" :files="files" />
    <template v-else-if="kind === 'read'">
      <select
        data-model
        :aria-label="tr('本页模型')"
        v-model="entry"
        :disabled="busy"
        @change="entry && run('read')"
      >
        <option disabled :value="0">{{ tr('选择本页的完整模型候选') }}</option>
        <option
          v-for="file in files.filter((f) => f.category === 'model')"
          :value="file.entry"
          :key="file.entry"
        >
          {{ file.path }}
        </option>
      </select>
      <template v-if="detail">
        <p>{{ tr('文件名标注精度 {0} · 未验证权重', detail.precision || tr('未知')) }}</p>
        <p v-if="detail.candidate">{{ tr(' 按文件名匹配，仅供参考 · {0} · {1} · {2}', displayMessage(detail.candidate.alternative), displayMessage(detail.candidate.note), detail.candidate.source) }}
        </p>
        <p v-else>{{ tr('本机建议目录无同名候选') }}</p>
        <label
          >{{ tr('实测记录 · 仅在本机加密保存，留空保存可清除 ') }}<textarea
            :aria-label="tr('实测记录')"
            v-model="note"
            :disabled="busy"
            maxlength="1024"
            :placeholder="tr('同一工作流的显存峰值、用时、效果和兼容性')"
          />
        </label>
        <button class="outline" data-note :disabled="busy" @click="run('note')">
          {{ note.trim() ? tr('保存实测') : tr('清除实测') }}
        </button>
      </template>
    </template>
    <template v-else>
      <p v-if="kind === 'workflow'">{{ tr(' 粘贴工作流 JSON，每两份之间用单独一行 --- 分隔。最多 8 份，共 1 MiB。只核对当前扫描候选，不会执行或保存工作流。 ') }}</p>
      <p v-else>{{ tr(' 粘贴 JSON，最多 120000 字节。以文件名为键，每条填写 alternative、note 和 Hugging Face 公开页面 source。确认后替换整个本机目录。 ') }}</p>
      <textarea
        v-model="content"
        :aria-label="tr('粘贴 JSON')"
        :disabled="busy"
        :placeholder="tr('粘贴 JSON')"
        maxlength="1048576"
      />
      <button
        class="outline"
        data-analyze
        :disabled="busy || !content.trim()"
        @click="run(kind)"
      >
        {{ kind === "workflow" ? tr('核对依赖') : tr('检查并替换') }}
      </button>
    </template>
    <p role="status" v-if="busy || info">{{ busy ? tr('正在核对…') : displayMessage(info) }}</p>
    <ul v-if="links.length">
      <li v-for="(row, i) in links" :key="i">{{ tr(' 第 {0} 份 · 图 {1} · 节点 {2} · {3} {4} · 下游 {5}', row.document, row.graph, row.node, row.matches.length > 1 ? tr('同名多路径，待确认') : row.matches.length ? tr('文件名候选') : tr('缺少模型'), row.matches.join("、"), row.downstream.join("、") || tr('无')) }}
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
