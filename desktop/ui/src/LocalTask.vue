<script setup lang="ts">
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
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
        <select aria-label="文件操作" v-model="action" @change="text = ''">
          <option value="add">新增</option>
          <option value="replace">覆盖</option>
          <option value="remove">撤下</option>
        </select>
        <input
          v-model="name"
          aria-label="任务文件相对路径"
          placeholder="src/demo.ts"
        />
        <textarea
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
