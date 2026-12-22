<script setup lang="ts">
import {
  FolderGit2,
  FolderOpen,
  Box,
  FileCode,
  Boxes,
  ScanLine,
  Plus,
  ChevronRight,
  HardDrive,
  Brain,
  Image as ImageIcon,
} from "@lucide/vue";
import { computed, ref, watch, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const inventory = useInventory();
import type ScanCatalog from "./ScanCatalog.vue";
const props = defineProps<{
  hash: boolean;
  reconcile: boolean;
  catalog?: InstanceType<typeof ScanCatalog>;
  scanId?: number;
}>();
type Choice = { id: number[]; label: string | null };
const rows = ref<Choice[]>([]),
  busy = ref(false),
  error = ref("");
const message = ref("");
const suggested = computed(
  () => props.catalog?.recommendations(rows.value.map((r) => r.label)) ?? [],
);
const useRecommended = ref(false);
const skipped = computed({
  get: () => inventory.excludedRecommendations,
  set: (v: string[]) => (inventory.excludedRecommendations = v),
});
const total = computed(() => selected.value.length + accepted.value.length);
watch(
  () => props.scanId,
  () => {
    skipped.value = [];
    useRecommended.value = false;
  },
);
const accepted = computed(() =>
  (rows.value.length && !useRecommended.value ? [] : suggested.value)
    .filter((r) => !skipped.value.includes(r.path))
    .map((r) => r.index),
);
const selected = computed({
  get: () => inventory.draftChoices,
  set: (value: number[][]) => {
    inventory.draftChoices = value;
  },
});
const overlap = computed(() => {
  const paths = rows.value
    .filter((r) => r.label && selected.value.includes(r.id))
    .map((r) => r.label!)
    .concat(
      suggested.value
        .filter((r) => accepted.value.includes(r.index))
        .map((r) => r.path),
    )
    .map((path) => path.toLowerCase().replace(/\\+$/, "") + "\\");
  return paths.some((p, i) =>
    paths.some((other, j) => i !== j && other.startsWith(p)),
  );
});
const emit = defineEmits<{ changed: [Choice[]] }>();
function select(id: number[], event: Event) {
  const others = selected.value.filter((item) => item !== id);
  if ((event.target as HTMLInputElement).checked) others.push(id);
  selected.value = others;
}
type ModelRow = { path: string; bytes: number; precision: string | null };
const preview = ref<{ root: Choice; offset: number; items: ModelRow[] }>();
watch(
  () => inventory.state.model_batch,
  () => {
    preview.value = undefined;
  },
);
async function models(root: Choice, offset = 0) {
  const batch = inventory.state.model_batch;
  if (!batch || busy.value) return;
  const seq = ++version;
  busy.value = true;
  error.value = "";
  preview.value = undefined;
  try {
    const items = await invoke<ModelRow[]>("batch_models", {
      batch,
      id: root.id,
      offset,
    });
    if (seq === version && batch === inventory.state.model_batch)
      preview.value = { root, offset, items };
  } catch {
    if (seq === version && batch === inventory.state.model_batch)
      error.value = "目录不在当前批次内或结果已失效。";
  } finally {
    busy.value = false;
  }
}
let version = 0;
function reset() {
  ++version;
  preview.value = undefined;
  rows.value = [];
  error.value = "";
}
async function run(
  kind: "list" | "import" | "export" | "add" | "remove" | "start",
  id?: number[],
  additional?: number[][],
) {
  if (busy.value) return;
  message.value = "";
  const seq = ++version;
  busy.value = true;
  error.value = "";
  try {
    if (kind === "start") {
      if (
        additional && accepted.value.length
          ? await invoke<boolean>("scan_suggestions", {
              id: props.scanId,
              indices: accepted.value,
              ids: selected.value,
              minimum: props.hash ? inventory.scanMinimum || 0 : 0,
              hash: props.hash,
              reconcile: props.hash && props.reconcile,
            })
          : await invoke<boolean>("scan_choice", {
              id,
              ...(additional ? { additional } : {}),
              hash: props.hash,
              ...(props.hash && inventory.scanMinimum
                ? { minimum: inventory.scanMinimum }
                : {}),
              reconcile: props.hash && props.reconcile,
            })
      ) {
        inventory.dockerPending = inventory.withDocker;
        await inventory.refresh();
      }
    } else {
      const result = await invoke<Choice[]>("scan_choices", {
        action: id ? { kind, id } : { kind },
      });
      if (seq === version) {
        const current = new Map(
          result.filter((r) => r.label).map((r) => [r.id.join(","), r]),
        );
        selected.value = selected.value.flatMap((key) => {
          const row = current.get(key.join(","));
          return row ? [row.id] : [];
        });
        if (preview.value && !current.has(preview.value.root.id.join(",")))
          preview.value = undefined;
        if (kind === "remove" && id)
          message.value = result.some((r) => r.id.join(",") === id.join(","))
            ? "已保留目录。"
            : "已从常用范围移除。文件、项目登记和历史记录保留。";
        if (kind === "import")
          message.value =
            "已合并常用目录，新增 " +
            Math.max(0, result.length - rows.value.length) +
            " 项。";
        if (kind === "export")
          message.value = "已导出 " + result.length + " 个常用目录。";
        rows.value = result;
        emit("changed", result);
      }
    }
  } catch (e) {
    if (seq === version) {
      error.value =
        typeof e === "string" ? e : "操作未完成，请重新打开扫描设置。";
      message.value = "已保留本次勾选，请刷新目录核对。";
    }
  } finally {
    busy.value = false;
    if (seq !== version && !document.hidden && panel.value?.open)
      void run("list");
  }
}
const panel = ref<HTMLDetailsElement>();
function show() {
  if (!panel.value) return;
  if (panel.value.open) void run("list");
  else panel.value.open = true;
}
function importFolders() {
  if (!panel.value) return;
  panel.value.open = true;
  void run("import");
}
defineExpose({ show, importFolders });
const groups = computed(() => {
  const map = new Map<string, Choice[]>();
  for (const r of rows.value) {
    const path = r.label?.toLowerCase() ?? "";
    const tag =
      inventory.knownGroups[path] ??
      (/comfyui|models|stable-diffusion/.test(path)
        ? "模型与绘画"
        : /node_modules|pnpm|cache|\.venv/.test(path)
          ? "开发工具"
          : /skills|plugins|\.agents/.test(path)
            ? "AI 工具目录"
            : "自定义目录");
    const group = map.get(tag) ?? [];
    group.push(r);
    map.set(tag, group);
  }
  return [...map.entries()].map(([name, items]) => ({
    name,
    items,
    valid: items.filter((i) => i.label),
    count: items.filter((i) => selected.value.includes(i.id)).length,
  }));
});
const icons: Record<string, unknown> = {
  "Git 仓库": FolderGit2,
  开发工具: Box,
  模型与绘画: ImageIcon,
  "AI 工具目录": Brain,
  目录与小文件: FileCode,
  数据目录: HardDrive,
};
function selectGroup(items: Choice[], checked: boolean) {
  const ids = items.map((r) => r.id);
  selected.value = [
    ...selected.value.filter((key) => !ids.includes(key)),
    ...(checked ? ids : []),
  ];
}

function toggle(e: Event) {
  if ((e.target as HTMLDetailsElement).open) void run("list");
}
function hide() {
  if (document.hidden) {
    ++version;
    preview.value = undefined;
    rows.value = [];
    message.value = error.value = "";
  } else if (document.querySelector("details[data-scan-choices][open]"))
    void run("list");
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  reset();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <details ref="panel" data-scan-choices @toggle="toggle">
    <summary>常用扫描目录</summary>
    <div class="inv-bar">
      <h2>常用扫描目录</h2>
      <div class="inv-buttons">
        <button
          class="outline"
          data-import
          :disabled="busy"
          @click="run('import')"
        >
          导入目录
        </button>
        <button
          class="outline"
          :disabled="busy || !rows.length"
          @click="run('export')"
        >
          导出目录
        </button>
        <button class="primary" :disabled="busy" @click="run('add')">
          <Plus />添加文件夹
        </button>
      </div>
    </div>
    <p class="scope-note">
      已保存
      {{ rows.length }} 个目录。这里只决定扫描哪些位置，勾选不会授权删除。
    </p>
    <details class="recommended" v-if="suggested.length" :open="!rows.length">
      <summary>自动发现 · {{ suggested.length }} 个推荐目录</summary>
      <p>
        从这次扫描中优先选取各类占用较大的目录，跳过已保存和重叠位置。最多保存
        32 个。勾选后即可扫描，无需保存。
      </p>
      <div class="recommend-list">
        <label v-for="r in suggested" :key="r.path"
          ><input
            type="checkbox"
            :checked="accepted.includes(r.index)"
            @change="
              if (rows.length && !useRecommended) {
                useRecommended = true;
                skipped = suggested.map((s) => s.path);
              }
              skipped = skipped.includes(r.path)
                ? skipped.filter((p) => p !== r.path)
                : [...skipped, r.path];
            "
          /><span
            ><b>{{ r.title }}</b> · {{ r.marker }}<br />{{ r.path }}</span
          ></label
        >
      </div>
      <div class="inv-buttons">
        <button
          class="outline"
          @click="
            skipped = accepted.length ? suggested.map((r) => r.path) : [];
            useRecommended = true;
          "
        >
          {{ accepted.length ? "取消全选" : "全部选择" }}
        </button>
        <button
          class="outline"
          :disabled="busy || !accepted.length || catalog?.loadingSuggestions()"
          @click="catalog?.saveSuggestions(accepted)"
        >
          另存为常用目录（{{ accepted.length }}）
        </button>
      </div>
      <p role="status" v-if="catalog?.message()">{{ catalog.message() }}</p>
    </details>
    <p role="status" v-if="message">{{ message }}</p>
    <p role="status" v-else-if="catalog?.message() && !suggested.length">
      {{ catalog.message() }}
    </p>
    <p role="alert" v-if="overlap">
      已选目录相互包含。请保留上层目录或只选择需要的子目录。
    </p>
    <p v-if="inventory.state.remaining_roots" role="status">
      当前目录之后还有 {{ inventory.state.remaining_roots }} 个目录待扫描
    </p>
    <p role="status" v-if="busy || error">{{ error || "正在核对本机设置…" }}</p>
    <p v-else-if="!rows.length && !suggested.length">
      {{
        catalog?.loadingSuggestions()
          ? "正在整理推荐目录…"
          : "还没有常用目录。可以添加文件夹、导入备份或先扫描磁盘。"
      }}
    </p>
    <section class="choice-list">
      <div class="inv-bar">
        <b
          >本次已选 {{ total }} 个目录{{
            inventory.withDocker ? " + Docker" : ""
          }}</b
        >
        <div class="inv-buttons">
          <button
            data-refresh-choices
            class="inv-link"
            :disabled="busy"
            @click="run('list')"
          >
            刷新目录
          </button>
          <button
            class="inv-link"
            :disabled="busy || inventory.busy"
            @click="
              selected = selected.length
                ? []
                : rows.filter((r) => r.label).map((r) => r.id)
            "
          >
            {{ selected.length ? "取消全选" : "全选常用目录" }}
          </button>
        </div>
      </div>
      <details
        v-for="g in groups"
        :key="g.name"
        :open="groups.length === 1"
        class="scope-group"
      >
        <summary>
          <input
            type="checkbox"
            :aria-label="'选择' + g.name"
            :disabled="!g.valid.length || busy || inventory.busy"
            :checked="!!g.count && g.count === g.valid.length"
            :indeterminate="!!g.count && g.count < g.valid.length"
            @change="
              selectGroup(g.valid, ($event.target as HTMLInputElement).checked)
            "
          />
          <i class="inv-symbol"
            ><component :is="icons[g.name] ?? FolderOpen"
          /></i>
          <b>{{ g.name }}</b><span>{{ g.count }} / {{ g.items.length }}</span
          ><ChevronRight />
        </summary>
        <div v-for="row in g.items" :key="row.id.join('-')" class="choice">
          <label
            ><input
              :checked="selected.includes(row.id)"
              @change="select(row.id, $event)"
              type="checkbox"
              :disabled="busy || !row.label || inventory.busy"
            />{{ row.label || "当前用户无法解密此记录" }}</label
          >
          <button
            :disabled="
              busy ||
              !row.label ||
              inventory.busy ||
              inventory.state.paused ||
              !inventory.state.ready
            "
            @click="run('start', row.id)"
          >
            扫描此目录
          </button>
          <button
            :disabled="busy || inventory.busy"
            @click="run('remove', row.id)"
          >
            移除
          </button>
          <button
            v-if="inventory.state.model_batch && row.label"
            :disabled="busy"
            @click="models(row)"
          >
            本批模型
          </button>
        </div>
      </details>
      <label class="scope-docker"
        ><input
          type="checkbox"
          v-model="inventory.withDocker"
          :disabled="busy || inventory.busy"
        /><i class="inv-symbol"><Boxes /></i><b>Docker Desktop</b
        ><span>单独确认 · 容器默认保护</span></label
      >
    </section>
    <div class="inv-foot">
      <div>
        <b>{{ total }} 个目录{{ inventory.withDocker ? " + Docker" : "" }}</b>
        <small v-if="total > 32">最多一次扫描 32 个位置，请减少勾选。</small
        ><small v-else>只扫描以上勾选的位置。未勾选的目录保留在清单中。</small>
        <details v-if="total">
          <summary>查看本次范围</summary>
          <p
            v-for="r in suggested.filter((r) => accepted.includes(r.index))"
            :key="r.path"
          >
            {{ r.path }}
          </p>
          <p
            v-for="r in rows.filter((x) => selected.includes(x.id))"
            :key="r.id.join()"
          >
            {{ r.label }}
          </p>
        </details>
      </div>
      <button
        data-scan-selected
        class="primary"
        :disabled="
          busy ||
          !total ||
          total > 32 ||
          overlap ||
          inventory.stale ||
          inventory.busy ||
          inventory.state.paused ||
          !inventory.state.ready
        "
        @click="run('start', selected[0], selected.slice(1))"
      >
        <ScanLine />扫描选中位置
      </button>
    </div>
    <section v-if="preview" data-model-page>
      <h3>{{ preview.root.label }} · 本批模型（只读）</h3>
      <p v-if="!preview.items.length">此目录未发现模型候选</p>
      <ul>
        <li v-for="item in preview.items.slice(0, 50)" :key="item.path">
          {{ item.path }} · {{ item.precision ?? "未知" }} ·
          {{ item.bytes.toLocaleString() }} 字节
        </li>
      </ul>
      <button
        :disabled="preview.offset === 0"
        @click="models(preview.root, preview.offset - 50)"
      >
        上一页
      </button>
      <button
        :disabled="preview.items.length <= 50"
        @click="models(preview.root, preview.offset + 50)"
      >
        下一页
      </button>
    </section>
  </details>
</template>
<style scoped>
details {
  font-size: 14px;
  padding: 12px 0;
}
summary {
  font-weight: 600;
  cursor: pointer;
  color: #543794;
}
.choice {
  display: grid;
  grid-template-columns: 1fr auto auto;
  gap: 8px;
  align-items: center;
  border-bottom: 1px solid #eeeaf5;
}
section,
label {
  overflow-wrap: anywhere;
}

details[data-scan-choices] {
  padding: 0;
}
details[data-scan-choices] > summary {
  display: none;
}
.scope-note {
  color: #605674;
  margin: 5px 0 18px;
}
.scope-group,
.scope-docker {
  padding: 0;
  border-top: 1px solid #eeebf4;
}
.choice-list {
  border-radius: 15px;
  border-color: #e7e3ed;
}
.choice-list > .inv-bar {
  padding: 10px 24px;
  background: #faf9fc;
}
.scope-group summary,
.scope-docker {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 12px 24px;
  color: #221a35;
  cursor: pointer;
  margin: 0;
}
.scope-group summary > svg {
  width: 16px;
}
.scope-group[open] summary > svg {
  transform: rotate(90deg);
}
.scope-group:nth-child(even) .inv-symbol {
  background: #e8f0ff;
  color: #3269bd;
}
.scope-group:nth-child(3n) .inv-symbol {
  background: #e4f6f3;
  color: #187f73;
}
.inv-symbol {
  width: 30px;
  height: 30px;
  border-radius: 8px;
}
.scope-group span {
  color: #7054b2;
}
.choice {
  padding: 3px 14px 3px 58px;
  grid-template-columns: minmax(0, 1fr) auto auto auto;
}
.choice label {
  margin: 0;
  flex-wrap: nowrap;
}
.scope-docker span {
  margin-left: auto;
}
.inv-bar {
  flex-wrap: wrap;
}
.inv-foot details {
  padding: 4px 0 0;
}
.recommended {
  background: white;
  border: 1px solid #e3deef;
  border-radius: 14px;
  padding: 18px 22px;
  margin: 16px 0;
}
.recommended summary {
  font-weight: 600;
  cursor: pointer;
}
.recommend-list {
  max-height: 34vh;
  overflow: auto;
  margin: 14px 0;
}
.recommend-list label {
  display: flex;
  flex-wrap: nowrap;
  gap: 14px;
  align-items: flex-start;
  padding: 12px 8px;
  margin: 0;
  border-top: 1px solid #efecf5;
  overflow-wrap: anywhere;
  line-height: 1.55;
}
.recommend-list input {
  flex: none;
  margin-top: 3px;
}
</style>
