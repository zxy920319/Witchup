<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed, ref, watch, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import DuplicateCheck from "./DuplicateCheck.vue";
const props = defineProps<{
  scan: number | null;
  partial?: boolean;
  content?: boolean;
  scanning?: boolean;
}>();
const emit = defineEmits<{ refresh: []; added: [] }>();
const hasRoot = computed(
  () =>
    !!data.value?.choices.some(
      (c) => c.label && c.id.join() === root.value?.join(),
    ),
);
type Revision = { id: number[]; version: number };
type Project = Revision & { name: string; root: number[]; archived: boolean };
type Page = {
  files: { path: string; bytes: number; duplicate: boolean }[];
  folders: { name: string; files: number; bytes: number }[];
  device: string;
  change: { added: number; removed: number; delta: number } | null;
  more: boolean;
};
type View = {
  items: Project[];
  choices: { label: string | null; id: number[] }[];
  page: Page | null;
};
const data = ref<View>(),
  busy = ref(false),
  error = ref(""),
  root = ref<number[] | null>(null),
  name = ref(""),
  rev = ref<Revision | null>(null),
  filter = ref(""),
  offset = ref(0),
  mode = ref("files");
const unchanged = computed(
  () =>
    !!data.value?.items.some(
      (p) =>
        !p.archived &&
        p.id.join() === rev.value?.id.join() &&
        p.version === rev.value?.version &&
        p.root.join() === root.value?.join() &&
        p.name === name.value,
    ),
);
let generation = 0;
defineExpose({
  editing: computed(() => !!rev.value),
  updateChoices(choices: View["choices"]) {
    if (!data.value) return;
    data.value.choices = choices;
    if (!hasRoot.value) reset();
  },
});
watch(
  () => props.scan,
  () => {
    generation++;
    reset();
    error.value = "";
  },
);
function clear() {
  generation++;
  data.value = undefined;
  error.value = "";
  select();
}
function select(item?: Project) {
  mode.value = "files";
  rev.value = item ? { id: item.id, version: item.version } : null;
  root.value = item?.root ?? null;
  name.value = item?.name ?? "";
  filter.value = "";
  reset();
}
function reset() {
  offset.value = 0;
  if (data.value) data.value.page = null;
}
async function scanProject(id: number[]) {
  if (
    await invoke<boolean>("scan_choice", { id, hash: false, reconcile: false })
  )
    emit("refresh");
}
async function run(kind: string, start = 0, scanAfter = false) {
  if (busy.value || (["archive", "search"].includes(kind) && !unchanged.value))
    return;
  const seq = ++generation;
  busy.value = true;
  error.value = "";
  reset();
  const action =
    kind === "save"
      ? { kind, name: name.value, root: root.value, rev: rev.value }
      : kind === "archive"
        ? { kind, rev: rev.value }
        : kind === "search"
          ? {
              kind,
              query: {
                rev: rev.value,
                scan: props.scan,
                filter: filter.value,
                offset: start,
                folders: mode.value === "folders",
                duplicates: mode.value === "duplicates" && !!props.content,
              },
            }
          : { kind };
  try {
    if (kind === "add" && data.value) {
      const ids = data.value.choices.map((c) => c.id.join());
      const choices = await invoke<View["choices"]>("scan_choices", {
        action: { kind: "add" },
      });
      if (seq !== generation || !data.value) return;
      data.value.choices = choices;
      emit("added");
      root.value =
        choices.find((c) => !ids.includes(c.id.join()))?.id ?? root.value;
      return;
    }
    if (kind === "scan" && root.value) {
      await scanProject(root.value);
      return;
    }
    const result = await invoke<View>("project_index", { action });
    if (seq !== generation) return;
    data.value = result;
    offset.value = start;
    if (kind === "save") {
      const saved = result.items.find(
        (p) =>
          !p.archived &&
          p.root.join() === root.value?.join() &&
          p.name === name.value &&
          (!rev.value || p.id.join() === rev.value.id.join()),
      );
      select(saved);
      if (scanAfter && saved) await scanProject(saved.root);
    } else if (kind !== "search") select();
  } catch (e) {
    if (seq === generation) {
      error.value =
        String(e) +
        (kind === "search" || kind === "scan"
          ? "。请单独扫描项目目录。若目录已移动或被替换，请改绑或归档。"
          : "");
    }
  } finally {
    busy.value = false;
  }
}
function toggle(e: Event) {
  clear();
  if ((e.target as HTMLDetailsElement).open) void run("list");
}
function hide() {
  if (document.hidden) clear();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  clear();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <details data-projects @toggle="toggle">
    <summary>{{ tr('本机项目与索引') }}</summary>
    <p>{{ tr(' 从已保存目录登记项目。归档保留实际文件。查询只读取与此项目匹配的最新快照。 ') }}</p>
    <button :disabled="busy" @click="run('list')">{{ tr('刷新登记') }}</button>
    <p v-if="error" role="alert">{{ displayMessage(error) }}</p>
    <fieldset v-if="data" :disabled="busy">
      <div class="tools">
        <button @click="select()">{{ tr('新建') }}</button>
        <button
          v-for="p in data.items"
          :key="p.id.join()"
          :disabled="p.archived"
          @click="select(p)"
        >
          {{ p.name }} ·
          {{
            p.id
              .slice(0, 4)
              .map((n) => n.toString(16).padStart(2, "0"))
              .join("")
          }}
          · v{{ p.version }}{{ p.archived ? tr(' 已归档') : "" }}
        </button>
      </div>
      <div class="tools">
        <input
          v-model="name"
          maxlength="100"
          :placeholder="tr('项目名称')"
          @input="reset"
        />
        <button @click="run('add')">{{ tr('添加目录') }}</button>
        <select v-model="root" @change="reset">
          <option :value="null">{{ tr('选择已保存目录') }}</option>
          <option
            v-for="c in data.choices"
            :key="c.id.join()"
            :value="c.id"
            :disabled="!c.label"
          >
            {{ displayMessage(c.label) || tr('不可读') }}
          </option>
        </select>
        <button :disabled="!hasRoot || !name.trim()" @click="run('save')">
          {{ rev ? tr('更新登记') : tr('保存登记') }}
        </button>
        <button
          :disabled="scanning || !hasRoot || !name.trim()"
          @click="run('save', 0, true)"
        >{{ tr(' 保存并扫描 ') }}</button>
        <button v-if="rev" :disabled="!unchanged" @click="run('archive')">{{ tr(' 归档 ') }}</button>
      </div>
      <p v-if="rev && !unchanged">{{ tr('请先保存登记，或重新选择原项目后查询。') }}</p>
      <p v-if="rev && !hasRoot" role="alert">{{ tr(' 登记目录已失效，请选择其他目录改绑并保存，或归档项目。 ') }}</p>
      <p v-if="rev && unchanged && hasRoot && scan">{{ tr(' 当前快照 #{0}{1}，仅可查询匹配的单项目范围。 ', scan, partial ? tr(' · 部分完成') : "") }}</p>
      <div v-if="rev && unchanged && hasRoot" class="tools">
        <button :disabled="scanning" @click="run('scan')">{{ tr('扫描此项目') }}</button>
        <select
          v-model="mode"
          @change="
            filter = '';
            reset();
          "
        >
          <option value="files">{{ tr('文件') }}</option>
          <option value="folders">{{ tr('子目录') }}</option>
          <option value="duplicates">{{ tr('重复项') }}</option>
        </select>
        <input
          v-if="mode !== 'duplicates' || content"
          v-model="filter"
          :placeholder="mode === 'folders' ? tr('目录前缀，以反斜杠结尾') : tr('筛选文件路径')"
          @input="reset"
        />
        <button data-query :disabled="!scan || scanning" @click="run('search')">{{ tr(' 查询已登记范围 ') }}</button>
      </div>
      <template v-if="data.page && mode === 'duplicates' && !content && scan">
        <p>{{ tr('扫描 #{0} 未保存内容摘要。可单独授权核对本项目的重复文件。', scan) }}</p>
        <DuplicateCheck
          :id="scan"
          folder=""
          :models="false"
          :partial="!!partial"
          :size="(n) => (n == null ? '未知' : n.toLocaleString(language()) + ' 字节')"
          @close="reset"
        />
      </template>
      <template v-else-if="data.page">
        <p v-if="!data.page.files.length && !data.page.folders.length">{{ tr(' 没有匹配项 ') }}</p>
        <p>
          {{ data.page.device }}{{ tr(' · 扫描 #') }}{{ scan }}
          <span v-if="data.page.change"
            >{{ tr('新增 {0} · 移除 {1} · 变化 {2} 字节', data.page.change.added, data.page.change.removed, data.page.change.delta) }}</span
          ><span v-else>{{ tr('暂无可比较的基线') }}</span>
        </p>
        <ul>
          <li v-for="r in data.page.files" :key="r.path">
            {{ tr('{0} · {1} 字节{2}', r.path, r.bytes, r.duplicate ? tr(' · 重复项') : "") }}
          </li>
          <li v-for="r in data.page.folders" :key="r.name">
            {{ tr('{0} · {1} 项 · {2} 字节 ', r.name || tr('目录直属文件'), r.files, r.bytes) }}</li>
        </ul>
        <button :disabled="!offset" @click="run('search', offset - 50)">{{ tr(' 上一页 ') }}</button>
        <button :disabled="!data.page.more" @click="run('search', offset + 50)">{{ tr(' 下一页 ') }}</button>
      </template>
    </fieldset>
  </details>
</template>
<style scoped>
details {
  font-size: 14px;
  padding: 8px 0;
}
summary {
  cursor: pointer;
  color: #543794;
  font-weight: 600;
}
fieldset {
  border: 0;
  padding: 0;
  min-width: 0;
}
select {
  max-width: 320px;
}
ul {
  max-height: 230px;
  overflow: auto;
  overflow-wrap: anywhere;
}
</style>
