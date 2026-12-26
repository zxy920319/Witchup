<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
type Note = {
  key: number[];
  stage: string;
  items: { name: string; before: string; after: string }[];
};
type Draft = { key: number[]; items: [string, string][] };
type View = {
  original?: [string, string];
  draft: Draft | null;
  note: Note | null;
  history: Note[];
};
const original = ref<[string, string]>();
let timeout: number | undefined;
function diff(before: string, after: string) {
  const a = before.split("\n"),
    b = after.split("\n");
  let start = 0,
    end = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  while (
    end < Math.min(a.length, b.length) - start &&
    a[a.length - 1 - end] === b[b.length - 1 - end]
  )
    end++;
  return [
    a
      .slice(start, a.length - end)
      .map((line, i) => "− " + (start + i + 1) + " " + JSON.stringify(line))
      .join("\n"),
    b
      .slice(start, b.length - end)
      .map((line, i) => "+ " + (start + i + 1) + " " + JSON.stringify(line))
      .join("\n"),
  ];
}
const draft = ref<Draft>(),
  proof = ref<Note>(),
  history = ref<Note[]>([]),
  changes = ref<string[]>([]),
  busy = ref(false),
  error = ref("");
const labels: Record<string, string> = {
  applying: "写入中断，待核对",
  applied: "已写入",
  restoring: "恢复中断，待核对",
  restored: "已恢复",
  preview: "待确认",
};
let generation = 0;
function clear() {
  generation++;
  window.clearTimeout(timeout);
  original.value = undefined;
  draft.value = undefined;
  changes.value = [];
  proof.value = undefined;
  history.value = [];
  error.value = "";
  void invoke("close_editor").catch(() => {});
}
function hide() {
  if (document.hidden) clear();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", hide);
  clear();
});
function change(i: number, e: Event) {
  proof.value = undefined;
  const old = draft.value!.items[i][1];
  const value = (e.target as HTMLTextAreaElement).value;
  changes.value[i] =
    old.includes("\r\n") && !old.replaceAll("\r\n", "").includes("\n")
      ? value.replaceAll("\n", "\r\n")
      : value;
}
async function run(kind: string, key?: number[], index?: number) {
  if (busy.value) return;
  const g = ++generation;
  busy.value = true;
  error.value = "";
  window.clearTimeout(timeout);
  original.value = undefined;
  const action =
    kind === "original"
      ? { kind, key, index }
      : kind === "preview"
        ? { kind, key: draft.value?.key, changes: changes.value }
        : kind === "apply"
          ? {
              kind,
              key: proof.value?.key,
              after: proof.value?.items.map((i) => i.after),
            }
          : kind === "rollback"
            ? { kind, key }
            : { kind };
  if (kind !== "preview") {
    draft.value = undefined;
    proof.value = undefined;
    changes.value = [];
    history.value = [];
  }
  try {
    const result = await invoke<View>("local_edits", { action });
    if (g !== generation) return;
    if (result.original) {
      original.value = result.original;
      timeout = window.setTimeout(clear, 120000);
    }
    if (result.draft) {
      draft.value = result.draft;
      changes.value = result.draft.items.map((i) => i[1]);
    }
    proof.value = result.note ?? undefined;
    history.value = result.history;
    if (kind === "history" && !history.value.length)
      error.value = "暂无写入记录";
  } catch (e) {
    if (g === generation) {
      clear();
      error.value = String(e);
    }
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <main>
    <header>
      <div>
        <h1>{{ tr('本机文本编辑') }}</h1>
        <span>{{ tr('仅本机 · 同一目录最多 12 个 UTF-8 文件 · 预览有效期 15 分钟') }}</span>
      </div>
      <button data-inspect :disabled="busy" @click="run('inspect')">{{ tr(' 选择文本文件 ') }}</button>
      <button data-journals :disabled="busy" @click="run('history')">{{ tr(' 查看恢复记录 ') }}</button>
    </header>
    <p>{{ tr(' 仅选择需要修改的文件，每个文件最多 64 KiB。写入前会加密保存备份。批次中断后请核对记录，遇到外部改动时保留现场。 ') }}</p>
    <p role="status">{{ displayMessage(error) || (busy ? tr('正在核对…') : "") }}</p>
    <div class="batch">
      <article v-if="original">
        <h2>{{ tr('{0} · 写入前的原文', original[0]) }}</h2>
        <p>{{ tr('仅供核对，当前文件保持不变。两分钟后或离开页面时清空。') }}</p>
        <button data-close-original @click="clear">{{ tr('清空原文') }}</button>
        <pre>{{ original[1] }}</pre>
      </article>
      <div v-for="([name, text], i) in draft?.items" :key="name">
        <h2>{{ tr('{0} · {1} 行', name, text.split(/\r?\n/).length) }}</h2>
        <div class="pair">
          <label
            >{{ tr('原文 ') }}<pre>{{ text }}</pre>
          </label>
          <label
            >{{ tr('修改后') }}<textarea
              :value="changes[i]"
              :disabled="busy"
              spellcheck="false"
              @input="change(i, $event)"
            />
          </label>
        </div>
        <template v-if="proof?.stage === 'preview'">
          <pre
            v-for="(lines, j) in diff(text, changes[i])"
            :key="j"
            :class="j ? 'added' : 'removed'"
            >{{ lines }}</pre>
        </template>
      </div>
      <div v-for="card in proof ? [proof] : history" :key="card.key.join()">
        <h2>
          {{ displayMessage(labels[card.stage]) }} ·
          {{
            card.key
              .slice(0, 6)
              .map((n) => n.toString(16).padStart(2, "0"))
              .join("")
          }}
        </h2>
        <p v-for="(row, index) in card.items" :key="row.name">
          {{ row.name }} · {{ row.before.slice(0, 12) }} →
          {{ row.after.slice(0, 12) }}
          <button
            data-original
            v-if="['applied', 'applying', 'restoring'].includes(card.stage)"
            :disabled="busy"
            @click="run('original', card.key, index)"
          >{{ tr(' 只读查看备份 ') }}</button>
        </p>
        <button
          v-if="card.stage !== 'preview' && card.stage !== 'restored'"
          :disabled="busy"
          @click="run('rollback', card.key)"
        >{{ tr(' 核对并恢复此批次 ') }}</button>
      </div>
    </div>
    <div v-if="draft" class="tools">
      <button :disabled="busy" @click="clear">{{ tr('丢弃') }}</button>
      <button
        data-diff
        :disabled="busy || draft.items.some((x, i) => x[1] === changes[i])"
        @click="run('preview')"
      >{{ tr(' 核对差异 ') }}</button>
      <button
        v-if="proof?.stage === 'preview'"
        data-apply
        :disabled="busy"
        @click="run('apply')"
      >{{ tr(' 确认写入… ') }}</button>
    </div>
  </main>
</template>
<style scoped>
.batch {
  overflow: auto;
  min-height: 0;
  flex: 1;
}
.pair {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 16px;
}
pre,
textarea {
  width: 100%;
  overflow: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  max-height: 300px;
  user-select: text;
  font:
    14px/1.5 Consolas,
    monospace;
}
textarea {
  display: block;
  min-height: 180px;
}
.removed {
  color: #8e3026;
  background: #fff2ee;
}
.added {
  color: #155143;
  background: #ebfff5;
}
</style>
