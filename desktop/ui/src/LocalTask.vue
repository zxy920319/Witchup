<script setup lang="ts">
import { tr, displayMessage } from "./messages";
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
const prompt = ref("");
const promptLength = () => new TextEncoder().encode(prompt.value).length;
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
  agent = ref<"codex" | "dsh" | "agy" | "grok" | "codebuddy">("codex"),
  agentName = () =>
    agent.value === "dsh"
      ? "DeepSeek Harness"
      : agent.value === "agy"
        ? "Antigravity"
        : agent.value === "grok"
          ? "Grok"
          : agent.value === "codebuddy"
            ? "CodeBuddy"
            : "Codex",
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
  prompt.value = "";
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
async function run(
  review = false,
  operation?: "install" | "remove_tree" | "codex" | "dsh" | "agy" | "grok" | "codebuddy" | "latest_codex",
) {
  if (busy.value || document.hidden) return;
  const token = ++seq,
    starting = id.value === undefined;
  busy.value = true;
  status.value = "";
  const request =
    operation === "latest_codex"
      ? { kind: operation }
      : operation === "codex" || operation === "dsh" || operation === "agy" || operation === "grok" || operation === "codebuddy"
        ? { kind: operation, id: id.value, prompt: prompt.value }
        : operation
          ? { kind: operation, id: id.value }
          : review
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
    if (operation === "latest_codex") {
      status.value = result.message;
      return;
    }
    if (result.ended) {
      end(
        result.message +
          (operation === "remove_tree"
            ? "。授权已结束。"
            : "。单次授权已结束。"),
      );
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
      if (operation) return;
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
    <summary>{{ tr('本机任务工作树') }}</summary>
    <p>{{ tr(' 从可信仓库的当前提交创建独立分支。可手动编辑，或另行授权 Codex、 DeepSeek Harness、Antigravity、Grok 或 CodeBuddy 在新工作树中执行一次任务。 ') }}</p>
    <fieldset :disabled="busy">
      <template v-if="id === undefined">
        <label
          >{{ tr('文件操作授权 ') }}<select v-model="task">
            <option :value="false">{{ tr('仅一次') }}</option>
            <option :value="true">{{ tr('本次任务期间允许，最长 15 分钟') }}</option>
          </select></label
        >
        <p>{{ tr(' 选择主仓库下已有的 ') }}<code>.wumode/worktrees</code>{{ tr(' 目录可建立受托工作树。此操作仅建树，不授权删除。 ') }}</p>
        <button data-begin @click="run()">{{ tr('选择仓库与存放目录…') }}</button>
        <button data-latest-codex @click="run(false, 'latest_codex')">{{ tr(' 查看上次工作树回答 ') }}</button>
        <button data-stale @click="run(true)">{{ tr(' 逐条核对超过七天的缺失工作树登记… ') }}</button>
      </template>
      <template v-else>
        <p>{{ location }}</p>
        <label
          >{{ tr('执行工具') }}<select v-model="agent" :aria-label="tr('工作树执行工具')">
            <option value="codex">Codex</option>
            <option value="dsh">DeepSeek Harness</option>
            <option value="agy">Antigravity</option>
            <option value="grok">Grok</option>
            <option value="codebuddy">CodeBuddy</option>
          </select></label
        >
        <label
          >{{ tr('交给 ') }}{{ displayMessage(agentName()) }}{{ tr(' 的任务') }}<textarea
            data-codex-task
            v-model="prompt"
            rows="3"
            maxlength="1500"
            :placeholder="tr('描述要修改的内容和验收要求')"
          />
        </label>
        <small>{{ tr('{0} / 1500 字节', promptLength()) }}</small>
        <button
          data-run-codex
          :disabled="!prompt.trim() || promptLength() > 1500"
          @click="run(false, agent)"
        >{{ tr(' 核对任务并运行 {0}… ', displayMessage(agentName())) }}</button>
        <button data-install-deps @click="run(false, 'install')">{{ tr(' 根据锁文件安装依赖… ') }}</button>
        <button data-remove-tree @click="run(false, 'remove_tree')">{{ tr(' 移除本次工作树，保留分支… ') }}</button>
        <p>{{ tr('只支持现有目录内的小型文本文件。覆盖或撤下时原件保留在工作树外。') }}</p>
        <select
          :aria-label="tr('文件操作')"
          v-model="action"
          @change="
            text = '';
            source = undefined;
          "
        >
          <option value="add">{{ tr('新增') }}</option>
          <option value="replace">{{ tr('覆盖') }}</option>
          <option value="remove">{{ tr('撤下') }}</option>
        </select>
        <input
          v-model="name"
          :aria-label="tr('任务文件相对路径')"
          placeholder="src/demo.ts"
        />
        <label v-if="answers?.length && action !== 'remove' && !text"
          >{{ tr('引用已送达的任务回答 ') }}<select
            data-source
            @change="fill(($event.target as HTMLSelectElement).value)"
          >
            <option value="">{{ tr('选择回答，仅载入文本…') }}</option>
            <option
              v-for="row in answers"
              :key="row.request"
              :value="row.request"
            >
              {{ row.tool }} · {{ row.ticket }} · {{ row.request }}
            </option>
          </select>
        </label>
        <p v-if="source">{{ tr('来源 {0} · {1}', source.tool, source.request) }}</p>
        <textarea
          @input="source = undefined"
          v-if="action !== 'remove'"
          v-model="text"
          spellcheck="false"
          maxlength="65536"
          rows="8"
          :aria-label="tr('完整新内容')"
        />
        <button
          data-apply
          :disabled="!name || (!text && action !== 'remove')"
          @click="run()"
        >{{ tr(' 核对并确认本次变更… ') }}</button>
      </template>
    </fieldset>
    <button v-if="busy || id !== undefined" data-end @click="end()">{{ tr(' 取消并结束授权 ') }}</button>
    <p role="status" style="white-space: pre-wrap">
      {{ busy ? tr('正在核对或执行，可取消…') : displayMessage(status) }}
    </p>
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
