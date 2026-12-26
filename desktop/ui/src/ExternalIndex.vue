<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { ref, onBeforeUnmount } from "vue";

// Isolated, one-window preview of a user-supplied, redacted index.
// No host bridge, filesystem, task objects, persistent storage or provider access.
type Link = {
  tool: string;
  project: string;
  tree: string;
  ticket: string;
  session: string;
  updated: number;
};
const source = ref("Codex"),
  project = ref(""),
  raw = ref(""),
  rows = ref<Link[]>([]),
  note = ref(""),
  active = ref(false);
let timer: number | undefined,
  deadline = 0;
function revoke(message = "已清除本次索引。") {
  clearTimeout(timer);
  deadline = 0;
  active.value = false;
  project.value = "";
  raw.value = "";
  rows.value = [];
  note.value = message;
}
function visible() {
  if (document.hidden || (deadline && performance.now() >= deadline)) revoke();
}
document.addEventListener("visibilitychange", visible);
window.addEventListener("pagehide", visibleExit);
function visibleExit() {
  revoke();
}
onBeforeUnmount(() => {
  revoke();
  document.removeEventListener("visibilitychange", visible);
  window.removeEventListener("pagehide", visibleExit);
});
const alias = /^[1-9][0-9]{0,8}$/;
function grant() {
  if (
    document.hidden ||
    active.value ||
    !alias.test(project.value) ||
    !["Codex", "DSH"].includes(source.value)
  )
    return;
  active.value = true;
  note.value = "";
  deadline = performance.now() + 120000;
  timer = window.setTimeout(
    () => revoke("两分钟授权已到期，索引已清除。"),
    120000,
  );
}
function preview() {
  if (
    !active.value ||
    document.hidden ||
    performance.now() >= deadline ||
    rows.value.length
  )
    return revoke();
  const links = new Map<string, Link>();
  const lines = raw.value.trim().split(/\r?\n/);
  raw.value = "";
  if (lines.length > 100) return revoke("一次最多核对 100 行。");
  for (const line of lines) {
    const fields = line.split(",");
    const [tool, scope, tree, ticket, session, stamp] = fields;
    if (
      fields.length !== 6 ||
      tool !== source.value ||
      scope !== project.value ||
      ![tree, ticket, session].every((v) => alias.test(v)) ||
      !/^\d{10}$/.test(stamp) ||
      Number(stamp) > Math.floor(Date.now() / 1000)
    ) {
      return revoke("范围或格式不符，已丢弃整份索引。");
    }
    const prior = links.get(session);
    if (prior && (tree !== prior.tree || ticket !== prior.ticket))
      return revoke("同一会话对应多条不同关联，请先核对来源。");
    links.set(session, {
      tool,
      project: scope,
      tree,
      ticket,
      session,
      updated: Math.max(Number(stamp), prior?.updated ?? 0),
    });
  }
  rows.value = [...links.values()].sort((a, b) => b.updated - a.updated);
}
</script>
<template>
  <details @toggle="!($event.target as HTMLDetailsElement).open && revoke('')">
    <summary>{{ tr('核对外部会话索引') }}</summary>
    <p>{{ tr(' 只核对你提供的脱敏清单。不会查找会话、读取正文、上传或接管任务。切走页面、收起或到期会清除本次数据。 ') }}</p>
    <label
      >{{ tr('来源 ') }}<select v-model="source" :disabled="active">
        <option>Codex</option>
        <option>DSH</option>
      </select></label
    >
    <label
      >{{ tr('项目代号 ') }}<input
        v-model="project"
        autocomplete="off"
        inputmode="numeric"
        maxlength="9"
        :disabled="active"
        :placeholder="tr('例如 11')"
    /></label>
    <button v-if="!active" :disabled="!alias.test(project)" @click="grant">{{ tr(' 仅授权本窗口核对两分钟 ') }}</button>
    <template v-else>
      <button @click="revoke()">{{ tr('撤销并清除') }}</button>
      <template v-if="!rows.length">
        <p>{{ tr(' 每行按顺序填写来源、项目、工作树、任务、会话和更新时间（Unix 秒），用英文逗号分隔。四个代号请使用各自唯一的 1 至 9 位正整数，勿粘贴真实路径、密钥或对话。 ') }}</p>
        <textarea
          v-model="raw"
          maxlength="8192"
          autocomplete="off"
          spellcheck="false"
          :aria-label="tr('脱敏会话索引')"
          :placeholder="[source, project, 31, 41, 101, 1700000000].join(',')"
        />
        <button :disabled="!raw.trim()" @click="preview">{{ tr('核对关联') }}</button>
      </template>
      <template v-else>
        <p>{{ tr('来自手动清单，未经受托执行账本验证。代号仅在本次核对中有效。') }}</p>
        <table>
          <thead>
            <tr>
              <th>{{ tr('工作树') }}</th>
              <th>{{ tr('任务') }}</th>
              <th>{{ tr('会话') }}</th>
              <th>{{ tr('更新时间') }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="row in rows" :key="row.session">
              <td>{{ row.tree }}</td>
              <td>{{ row.ticket }}</td>
              <td>{{ row.session }}</td>
              <td>{{ new Date(row.updated * 1000).toLocaleString(language()) }}</td>
            </tr>
          </tbody>
        </table>
      </template>
    </template>
    <p role="status">{{ displayMessage(note) }}</p>
  </details>
</template>
<style scoped>
details {
  padding: 12px 16px;
  border: 1px solid #d5dad9;
  border-radius: 10px;
  margin: 12px 0;
}
summary {
  cursor: pointer;
  font-weight: 600;
}
label {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin: 4px 10px 4px 0;
}
textarea,
table {
  display: block;
  width: 100%;
  margin: 10px 0;
  overflow: auto;
}
textarea {
  box-sizing: border-box;
  min-height: 84px;
}
td,
th {
  padding: 6px 12px;
  text-align: left;
}
</style>
