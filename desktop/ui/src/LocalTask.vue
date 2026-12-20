<script setup lang="ts">
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
type Answer = {
  request: string;
  cursor: number[];
  tool: string;
  ticket: string;
  project: string;
};
const props = defineProps<{ answers?: Answer[] }>();
const source = ref<Answer>();
async function fill(request: string) {
  const row = props.answers?.find((a) => a.request === request);
  if (
    !row ||
    busy.value ||
    text.value ||
    id.value === undefined ||
    action.value === "remove"
  )
    return;
  const token = ++seq;
  busy.value = true;
  try {
    const saved = await invoke<Answer & { pending: boolean; answer: string }>(
      "selected_answer",
      { cursor: row.cursor },
    );
    if (token !== seq) return;
    if (
      saved.pending ||
      !saved.answer ||
      saved.request !== row.request ||
      saved.project !== row.project ||
      saved.ticket !== row.ticket ||
      saved.tool !== row.tool ||
      saved.cursor.join() !== row.cursor.join() ||
      new TextEncoder().encode(saved.answer).length > 65536
    )
      throw Error();
    text.value = saved.answer;
    source.value = row;
    status.value =
      "已载入原文，请检查内容并自行填写目标路径。修改文字后将作为手动草稿。";
  } catch {
    if (token === seq) status.value = "结果未确认或超过 64 KiB，未载入。";
  } finally {
    if (token === seq) busy.value = false;
  }
}
const id = ref<number>(),
  task = ref(false),
  busy = ref(false),
  action = ref("add"),
  name = ref(""),
  text = ref(""),
  location = ref(""),
  status = ref("");
let seq = 0,
  timer = 0;
function end(note = "授权已结束。工作树与分支保留。") {
  const active = busy.value || id.value !== undefined;
  ++seq;
  clearTimeout(timer);
  busy.value = false;
  id.value = undefined;
  source.value = undefined;
  name.value = text.value = location.value = "";
  task.value = false;
  action.value = "add";
  status.value = note;
  if (active)
    void invoke("end_local_task").catch(
      () => (status.value = "请关闭应用以确保授权结束。"),
    );
}
function hide() {
  if (document.hidden) end();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", hide);
  end();
});
async function run(review = false) {
  if (busy.value || document.hidden) return;
  const token = ++seq,
    starting = id.value === undefined;
  busy.value = true;
  status.value = "";
  const request = review
    ? { kind: "review_stale" }
    : starting
      ? { kind: "begin", task: task.value }
      : {
          kind: "edit",
          ...(source.value ? { source: source.value.cursor } : {}),
          id: id.value,
          name: name.value,
          action: action.value,
          text: action.value === "remove" ? "" : text.value,
        };
  try {
    const result = await invoke<{
      id: number;
      message: string;
      ended: boolean;
    }>("local_task", { request });
    if (token !== seq) return;
    if (result.ended) {
      end(result.message + "。单次授权已结束。");
      return;
    }
    if (starting) {
      id.value = result.id;
      location.value = result.message;
      timer = window.setTimeout(
        () => end("授权到期，请重新建立任务。"),
        900000,
      );
    } else {
      status.value = result.message;
      text.value = name.value = "";
      source.value = undefined;
      action.value = "add";
    }
  } catch {
    if (token === seq)
      end("未确认操作，授权已结束。请核对目录、Git 登记和备份。");
  } finally {
    if (token === seq) busy.value = false;
  }
}
</script>
<template>
  <details @toggle="!($event.target as HTMLDetailsElement).open && end()">
    <summary>本机任务工作树</summary>
    <p>
      从可信仓库的当前提交创建独立分支。仅供本机手动操作，不会派发给模型或提交到远端。
    </p>
    <fieldset :disabled="busy">
      <template v-if="id === undefined">
        <label
          >文件操作授权
          <select v-model="task">
            <option :value="false">仅一次</option>
            <option :value="true">本次任务期间允许，最长 15 分钟</option>
          </select></label
        >
        <button data-begin @click="run()">选择仓库与存放目录…</button>
        <button data-stale @click="run(true)">
          逐条核对超过七天的缺失工作树登记…
        </button>
      </template>
      <template v-else>
        <p>{{ location }}</p>
        <p>只支持现有目录内的小型文本文件。覆盖或撤下时原件保留在工作树外。</p>
        <select
          aria-label="文件操作"
          v-model="action"
          @change="
            text = '';
            source = undefined;
          "
        >
          <option value="add">新增</option>
          <option value="replace">覆盖</option>
          <option value="remove">撤下</option>
        </select>
        <input
          v-model="name"
          aria-label="任务文件相对路径"
          placeholder="src/demo.ts"
        />
        <label v-if="answers?.length && action !== 'remove' && !text"
          >引用已送达的任务回答
          <select
            data-source
            @change="fill(($event.target as HTMLSelectElement).value)"
          >
            <option value="">选择回答，仅载入文本…</option>
            <option
              v-for="row in answers"
              :key="row.request"
              :value="row.request"
            >
              {{ row.tool }} · {{ row.ticket }} · {{ row.request }}
            </option>
          </select>
        </label>
        <p v-if="source">来源 {{ source.tool }} · {{ source.request }}</p>
        <textarea
          @input="source = undefined"
          v-if="action !== 'remove'"
          v-model="text"
          spellcheck="false"
          maxlength="65536"
          rows="8"
          aria-label="完整新内容"
        />
        <button
          data-apply
          :disabled="!name || (!text && action !== 'remove')"
          @click="run()"
        >
          核对并确认本次变更…
        </button>
      </template>
    </fieldset>
    <button v-if="busy || id !== undefined" data-end @click="end()">
      取消并结束授权
    </button>
    <p role="status">{{ busy ? "等待本机核对…" : status }}</p>
  </details>
</template>
<style scoped>
fieldset {
  border: 0;
  display: grid;
  gap: 10px;
  min-width: 0;
}
details {
  overflow-wrap: anywhere;
  margin: 12px 0;
}
textarea {
  width: 100%;
  font-family: monospace;
}
</style>
