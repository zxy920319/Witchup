<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import Feedback from "./Feedback.vue";
import {
  FolderGit2,
  FolderOpen,
  Box,
  FileCode,
  Boxes,
  ScanLine,
  Plus,
  RefreshCw,
  Ellipsis,
  ChevronRight,
  HardDrive,
  Brain,
  Image as ImageIcon,
} from "@lucide/vue";
import { computed, ref, watch, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const inventory = useInventory();
import FolderFilters from "./FolderFilters.vue";
import type ScanCatalog from "./ScanCatalog.vue";
const props = defineProps<{
  hash: boolean;
  reconcile: boolean;
  catalog?: InstanceType<typeof ScanCatalog>;
  scanId?: number;
  size?: (n: number) => string;
}>();
type Choice = { id: number[]; label: string | null; category?: string | null };
const rows = ref<Choice[]>([]),
  busy = ref(false),
  error = ref("");
const message = ref("");
const suggested = computed(() =>
  [
    ...(props.catalog?.recommendations(rows.value.map((r) => r.label)) ?? []),
  ].sort((a, b) => b.bytes - a.bytes),
);
type Recommendation = (typeof suggested.value)[number];
const workspaces = computed(() => {
  const groups = new Map<string, Recommendation[]>();
  for (const r of suggested.value) {
    if (r.marker !== "Git 仓库") continue;
    const parent = r.path.slice(0, r.path.lastIndexOf("\\"));
    if (parent.length < 3) continue;
    const k = parent.toLowerCase();
    const group = groups.get(k) ?? [];
    group.push(r);
    groups.set(k, group);
  }
  return [...groups.values()]
    .filter((items) => items.length > 1)
    .map((items) => ({
      path: items[0].path.slice(0, items[0].path.lastIndexOf("\\")),
      items,
    }))
    .sort((a, b) => b.items.length - a.items.length);
});
const others = computed(() => {
  const grouped = new Set(workspaces.value.flatMap((g) => g.items));
  return suggested.value
    .filter((r) => !grouped.has(r))
    .sort((a, b) => rank(a) - rank(b));
});
function rank(r: Recommendation) {
  if (r.kind === "skill_roots") return -1;
  if (r.marker === "Git 仓库") return 0;
  if (r.marker === "Git 工作树或子模块") return 4;
  if (r.kind === "cache") return 3;
  return r.kind === "models" ? 1 : 2;
}
function toggleWorkspace(items: Recommendation[], checked: boolean) {
  const paths = new Set(items.map((r) => r.path));
  chosen.value = [
    ...chosen.value.filter((p) => !paths.has(p)),
    ...(checked ? [...paths] : []),
  ];
}
const pageSize = 20;
function filters() {
  const query = ref(""),
    category = ref(""),
    page = ref(0);
  watch(
    [query, category],
    () => {
      page.value = 0;
    },
    { flush: "sync" },
  );
  function matches(path: string, tag: string) {
    return (
      (!category.value || category.value === tag) &&
      path
        .toLowerCase()
        .includes(query.value.trim().toLowerCase().replaceAll("/", "\\"))
    );
  }
  return { query, category, page, matches };
}
const { query, category, page, matches } = filters();
const {
  query: savedQuery,
  category: savedCategory,
  page: savedPage,
  matches: savedMatches,
} = filters();
function tag(r: Recommendation) {
  return r.kind === "projects" ? r.marker : r.title;
}
const types = computed(() => [...new Set(suggested.value.map(tag))]);
const matched = computed(() =>
  [...workspaces.value.flatMap((g) => g.items), ...others.value].filter((r) =>
    matches(r.path + " " + (r.marker ?? ""), tag(r)),
  ),
);
const visibleItems = computed(() =>
  matched.value.slice(page.value * pageSize, (page.value + 1) * pageSize),
);
const visibleWorkspaces = computed(() => {
  const visible = new Set(visibleItems.value);
  return workspaces.value
    .map((group) => ({
      path: group.path,
      items: group.items.filter((r) =>
        matches(r.path + " " + (r.marker ?? ""), tag(r)),
      ),
      visible: group.items.filter((r) => visible.has(r)),
    }))
    .filter((group) => group.visible.length);
});
const visibleOthers = computed(() => {
  const visible = new Set(visibleItems.value);
  return others.value.filter((r) => visible.has(r));
});
const workspaceOpen = ref<Record<string, boolean>>({});
watch([page, query, category], () => {
  workspaceOpen.value = {};
});
const pageSelected = computed(
  () =>
    visibleItems.value.length > 0 &&
    visibleItems.value.every((r) => chosen.value.includes(r.path)),
);
watch(matched, (items) => {
  page.value = Math.min(
    page.value,
    Math.max(0, Math.ceil(items.length / pageSize) - 1),
  );
});
watch(types, (names) => {
  if (!names.includes(category.value)) category.value = "";
});
const chosen = computed({
  get: () => inventory.pickedRecommendations,
  set: (v: string[]) => (inventory.pickedRecommendations = v),
});
const accepted = computed(() =>
  suggested.value
    .filter((r) => chosen.value.includes(r.path))
    .map((r) => r.index),
);
const failed = ref<string[]>([]);
const total = computed(() => selected.value.length + accepted.value.length);
watch(
  () => props.scanId,
  () => {
    chosen.value = [];
    page.value = 0;
    workspaceOpen.value = {};
    failed.value = [];
  },
);
const pathKey = (path: string) =>
  path.replace(/[\\/]+$/, "").toLowerCase() + "\\";
function basename(path: string) {
  return path.split(/[\\/]/).filter(Boolean).at(-1) || path;
}
const skillStats = computed(() => {
  const values = new Map<string, string>();
  for (const scan of inventory.history) {
    for (const total of scan.skill_totals ?? []) {
      const raw = scan.ranges?.[total.position];
      if (!raw) continue;
      const key = pathKey(raw.replace(/^[a-z]盘-\d+ · /i, ""));
      if (values.has(key)) continue;
      const delta = total.delta ?? 0;
      const net = total.net ?? 0;
      const change =
        total.net === null
          ? "首次记录"
          : (net
              ? (net > 0 ? "净增 " : "净减 ") + Math.abs(net) + " 个 · "
              : "") +
            (delta === 0
              ? "空间不变"
              : (delta > 0 ? "+" : "−") + props.size?.(Math.abs(delta)));
      values.set(
        key,
        total.count + " 个技能 · " + props.size?.(total.bytes) + " · " + change,
      );
    }
  }
  return values;
});
function occupied(path: string | null) {
  if (path && basename(path).toLowerCase() === "skills")
    return skillStats.value.get(pathKey(path)) ?? "扫描后统计";
  const n = path && props.catalog?.folderBytes?.(path);
  return typeof n === "number" ? props.size?.(n) : "";
}
const selected = computed({
  get: () => inventory.draftChoices,
  set: (value: number[][]) => {
    inventory.draftChoices = value;
  },
});
const selectedRows = computed(() =>
  rows.value.filter((r) => r.label && selected.value.includes(r.id)),
);
const selectionPreview = computed(() =>
  [
    ...selectedRows.value.map((r) => r.label!),
    ...suggested.value
      .filter((r) => chosen.value.includes(r.path))
      .map((r) => r.path),
  ].slice(0, pageSize),
);
const scanRecommendations = computed(() =>
  suggested.value.filter(
    (r) =>
      chosen.value.includes(r.path) &&
      !selectedRows.value.some((parent) =>
        pathKey(r.path).startsWith(pathKey(parent.label!)),
      ),
  ),
);
const outerRows = computed(() =>
  selectedRows.value.filter(
    (r) =>
      !scanRecommendations.value.some((parent) =>
        pathKey(r.label!).startsWith(pathKey(parent.path)),
      ) &&
      !selectedRows.value.some(
        (other) =>
          other !== r &&
          pathKey(r.label!).startsWith(pathKey(other.label!)) &&
          pathKey(r.label!) !== pathKey(other.label!),
      ),
  ),
);
const scanCount = computed(
  () => outerRows.value.length + scanRecommendations.value.length,
);
const emit = defineEmits<{ changed: [Choice[]]; started: [] }>();
watch(
  [selected, chosen],
  () => {
    if (!busy.value) {
      message.value = "";
      error.value = "";
      failed.value = [];
    }
  },
  { flush: "sync" },
);
function skipFailed() {
  const invalid = new Set(failed.value.map(pathKey));
  chosen.value = chosen.value.filter((p) => !invalid.has(pathKey(p)));
  selected.value = selectedRows.value
    .filter((r) => !invalid.has(pathKey(r.label!)))
    .map((r) => r.id);
  failed.value = [];
  error.value = "";
  message.value = "已移出本次选择，常用目录仍保留。";
}
function startSelected() {
  const ids = selected.value.filter((id) =>
    outerRows.value.some((r) => r.id === id),
  );
  void run("start", ids[0], ids.slice(1));
}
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
  kind: "list" | "import" | "export" | "add" | "remove" | "start" | "save",
  id?: number[],
  additional?: number[][],
) {
  if (busy.value) return;
  message.value = "";
  failed.value = [];
  const seq = ++version;
  busy.value = true;
  error.value = "";
  try {
    if (kind === "start") {
      if (
        additional && scanRecommendations.value.length
          ? await invoke<boolean>("scan_suggestions", {
              id: props.scanId,
              indices: scanRecommendations.value.map((r) => r.index),
              ids: id ? [id, ...additional] : [],
              minimum: 0,
              hash: false,
              reconcile: false,
            })
          : await invoke<boolean>("scan_choice", {
              id,
              ...(additional ? { additional } : {}),
              hash: false,
              reconcile: false,
            })
      ) {
        inventory.dockerPending = inventory.withDocker;
        emit("started");
        await inventory.refresh();
      } else message.value = "已取消扫描，选择已保留。";
    } else {
      const before = new Set(rows.value.map((r) => r.id.join()));
      if (kind === "save") {
        await invoke("use_groups", {
          id: props.scanId,
          indices: accepted.value,
          save: true,
        });
        if (seq !== version) return;
      }
      const result = await invoke<Choice[]>("scan_choices", {
        action: id ? { kind, id } : { kind: kind === "save" ? "list" : kind },
      });
      if (seq === version) {
        const current = new Map(
          result.filter((r) => r.label).map((r) => [r.id.join(","), r]),
        );
        selected.value = selected.value.flatMap((key) => {
          const row = current.get(key.join(","));
          return row ? [row.id] : [];
        });
        if (!inventory.choicesInitialized) {
          selected.value = [...current.values()].map((r) => r.id);
          inventory.choicesInitialized = true;
        } else if (kind === "save" || kind === "add" || kind === "import") {
          selected.value = [
            ...selected.value,
            ...[...current.values()]
              .filter((r) => !before.has(r.id.join()))
              .map((r) => r.id),
          ];
        }
        if (kind === "save") {
          chosen.value = [];
          message.value =
            "已加入 " +
            (result.length - rows.value.length) +
            " 个常用目录，可直接开始扫描。";
        }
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
        if (kind === "remove" && inventory.state.patrol_enabled)
          void inventory.refresh();
      }
    }
  } catch (e) {
    if (seq === version) {
      error.value =
        typeof e === "string" ? e : "操作未完成，请重新打开扫描设置。";
      if (error.value.startsWith("unavailable:")) {
        failed.value = JSON.parse(error.value.slice("unavailable:".length));
        error.value = "以下目录无法访问、已变化或受保护。";
      }
      if (error.value.startsWith("已取消")) {
        message.value = error.value;
        error.value = "";
      }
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
const savedGroups = computed(() => {
  const map = new Map<string, Choice[]>();
  for (const r of rows.value) {
    const path = r.label?.toLowerCase() ?? "";
    const tag =
      r.category ??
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
const filteredSaved = computed(() =>
  savedGroups.value.flatMap((g) =>
    g.items.filter((r) => savedMatches(r.label ?? "", g.name)),
  ),
);
watch(filteredSaved, (items) => {
  savedPage.value = Math.min(
    savedPage.value,
    Math.max(0, Math.ceil(items.length / pageSize) - 1),
  );
});
watch(savedGroups, (groups) => {
  if (!groups.some((g) => g.name === savedCategory.value))
    savedCategory.value = "";
});
const pageRows = computed(() =>
  filteredSaved.value.slice(
    savedPage.value * pageSize,
    (savedPage.value + 1) * pageSize,
  ),
);
const selectableRows = computed(() => pageRows.value.filter((r) => r.label));
const savedPageSelected = computed(() =>
  selectableRows.value.every((r) => selected.value.includes(r.id)),
);
const groups = computed(() =>
  savedGroups.value
    .map((g) => {
      const items = g.items.filter((r) => pageRows.value.includes(r));
      return {
        name: g.name,
        items,
        valid: items.filter((i) => i.label),
        count: items.filter((i) => selected.value.includes(i.id)).length,
      };
    })
    .filter((g) => g.items.length),
);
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
    failed.value = [];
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
    <summary>{{ tr('常用目录') }}</summary>
    <div class="inv-bar">
      <h2>{{ tr(' 我的常用目录 ') }}<span class="folder-count" v-if="rows.length">{{ rows.length }}</span>
      </h2>
      <div class="inv-buttons">
        <button
          data-refresh-choices
          class="inv-link"
          :aria-label="tr('刷新目录')"
          :title="tr('刷新目录')"
          :disabled="busy"
          @click="run('list')"
        >
          <RefreshCw :size="16" />
        </button>
        <button
          data-add-folder
          class="outline"
          :disabled="busy"
          @click="run('add')"
        >
          <Plus />{{ tr('保存到常用目录 ') }}</button>
        <details class="folder-menu">
          <summary :aria-label="tr('更多目录操作')"><Ellipsis /></summary>
          <div
            @click="
              (
                $event.currentTarget as HTMLElement
              ).parentElement?.removeAttribute('open')
            "
          >
            <button data-import :disabled="busy" @click="run('import')">{{ tr(' 导入目录 ') }}</button>
            <button :disabled="busy || !rows.length" @click="run('export')">{{ tr(' 导出目录 ') }}</button>
          </div>
        </details>
      </div>
    </div>
    <slot name="patrol" :folders="rows" :pending="busy" />
    <section class="choice-list" v-show="rows.length">
      <div class="inv-bar">
        <small>{{ tr('已选择 {0} 个常用目录', selected.length) }}</small>
        <button
          class="inv-link"
          :disabled="busy || inventory.busy"
          @click="selectGroup(selectableRows, !savedPageSelected)"
        >
          {{ savedPageSelected ? tr('取消本页选择') : tr('全选本页') }}
        </button>
      </div>
      <FolderFilters
        :label="tr('常用目录')"
        v-model:query="savedQuery"
        v-model:category="savedCategory"
        v-model:page="savedPage"
        :types="savedGroups.map((g) => g.name)"
        :count="filteredSaved.length"
        :size="pageSize"
      />
      <details
        v-for="g in groups"
        :key="g.name"
        :open="true"
        class="scope-group"
      >
        <summary>
          <input
            type="checkbox"
            :aria-label="tr('选择{0}', g.name)"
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
          <b>{{ displayMessage(g.name) }}</b><span>{{ g.count }} / {{ g.items.length }}</span
          ><ChevronRight />
        </summary>
        <div v-for="row in g.items" :key="row.id.join('-')" class="choice">
          <label
            ><input
              :checked="selected.includes(row.id)"
              @change="select(row.id, $event)"
              type="checkbox"
              :disabled="busy || !row.label || inventory.busy"
            /><span
              ><b>{{ row.label ? row.category === "Skills 目录" ? row.label.split("\\").slice(-2).join("\\") : basename(row.label) : tr('目录不可用') }}</b
              ><small>{{ row.label }}</small></span
            ></label
          >
          <small>{{ displayMessage(occupied(row.label)) }}</small>
          <details class="folder-menu">
            <summary :aria-label="tr('目录操作 {0}', row.label)">
              <Ellipsis />
            </summary>
            <div
              @click="
                (
                  $event.currentTarget as HTMLElement
                ).parentElement?.removeAttribute('open')
              "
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
              >{{ tr(' 扫描此目录 ') }}</button>
              <button
                :disabled="busy || inventory.busy"
                @click="run('remove', row.id)"
              >{{ tr(' 移除 ') }}</button>
              <button
                v-if="inventory.state.model_batch && row.label"
                :disabled="busy"
                @click="models(row)"
              >{{ tr(' 本批模型 ') }}</button>
            </div>
          </details>
        </div>
      </details>
    </section>
    <section v-if="suggested.length" class="recommended">
      <div class="inv-bar">
        <h3>{{ tr(' 为你推荐 ') }}<span class="folder-count">{{ suggested.length }}</span>
        </h3>
        <button
          class="inv-link"
          :disabled="busy"
          @click="toggleWorkspace(visibleItems, !pageSelected)"
        >
          {{ pageSelected ? tr('取消本页选择') : tr('全选本页') }}
        </button>
      </div>
      <FolderFilters
        :label="tr('推荐目录')"
        v-model:query="query"
        v-model:category="category"
        v-model:page="page"
        :types="types"
        :count="matched.length"
        :size="pageSize"
      />
      <div class="recommend-list">
        <details
          v-for="(group, i) in visibleWorkspaces"
          :key="group.path"
          class="workspace"
          :open="workspaceOpen[group.path] ?? (i === 0 || !!query)"
          @toggle="
            workspaceOpen[group.path] = (
              $event.target as HTMLDetailsElement
            ).open
          "
        >
          <summary>
            <input
              type="checkbox"
              :aria-label="tr('选择工作区 {0}', group.path)"
              :checked="group.items.every((r) => chosen.includes(r.path))"
              :indeterminate="
                group.items.some((r) => chosen.includes(r.path)) &&
                !group.items.every((r) => chosen.includes(r.path))
              "
              :disabled="busy || inventory.busy"
              @click.stop
              @change="
                toggleWorkspace(
                  group.items,
                  ($event.target as HTMLInputElement).checked,
                )
              "
            />
            <span
              ><b>{{ basename(group.path) }}</b
              ><small>{{ group.path }}</small></span
            >
            <strong
              >{{ tr('{0} 个 Git 仓库{1}', group.items.length, group.items.length > group.visible.length ? tr(' · 本页 {0} 个', group.visible.length) : "") }}</strong
            >
          </summary>
          <label
            v-for="r in (workspaceOpen[group.path] ?? (i === 0 || !!query))
              ? group.visible
              : []"
            :key="r.path"
            :title="r.path"
          >
            <input
              type="checkbox"
              v-model="chosen"
              :value="r.path"
              :disabled="busy || inventory.busy"
            />
            <span>{{ basename(r.path) }}</span>
            <small>{{ size?.(r.bytes) }}</small>
          </label>
        </details>
        <label v-for="r in visibleOthers" :key="r.path">
          <input
            type="checkbox"
            v-model="chosen"
            :value="r.path"
            :disabled="busy || inventory.busy"
          />
          <span
            ><b>{{ r.kind === "skill_roots" ? r.marker : basename(r.path) }}</b>
            · {{ displayMessage(r.title) }}<small>{{ r.path }}</small></span
          >
          <small>{{ r.kind === "skill_roots" ? displayMessage(occupied(r.path)) : size?.(r.bytes) }}</small>
        </label>
      </div>
    </section>
    <p v-else-if="catalog?.loadingSuggestions()" role="status">{{ tr(' 正在整理推荐目录… ') }}</p>
    <label class="scope-docker"
      ><input
        type="checkbox"
        v-model="inventory.withDocker"
        :disabled="busy || inventory.busy"
      /><Boxes :size="17" />{{ tr('同时检查 Docker Desktop ') }}<small>{{ tr('单独确认') }}</small></label
    >
    <div class="inv-foot folder-actions">
      <Feedback v-if="error || message || busy" class="feedback"
        :tone="error ? 'error' : 'info'" :urgent="!!error"
        :title="displayMessage(error) || displayMessage(message) || tr('正在核对目录…')">
        <details v-if="failed.length">
          <summary>{{ tr('查看 {0} 个不可用目录', failed.length) }}</summary>
          <p v-for="path in failed" :key="path">{{ path }}</p>
        </details>
        <button v-if="failed.length" class="inv-link" @click="skipFailed">{{ tr(' 跳过这些目录 ') }}</button>
      </Feedback>
      <div class="selection">
        <details v-if="total">
          <summary>{{ tr('已选 {0} 个目录', total) }}</summary>
          <button
            class="inv-link"
            :disabled="busy || inventory.busy"
            @click="
              selected = [];
              chosen = [];
            "
          >{{ tr(' 清空全部选择 ') }}</button>
          <p v-for="path in selectionPreview" :key="path">{{ path }}</p>
          <small v-if="total > pageSize"
            >{{ tr('仅显示前 {0} 个目录，另有 {1} 个已选。', pageSize, total - pageSize) }}</small
          >
        </details>
        <span v-else>{{ tr('请选择要扫描的目录') }}</span>
        <small v-if="accepted.length && rows.length + accepted.length > 512"
          >{{ tr('常用目录还可保存 {0} 项', 512 - rows.length) }}</small
        >
        <small v-if="scanCount > 512">{{ tr('一次最多选择 512 个位置') }}</small>
        <small v-else-if="scanCount > 32"
          >{{ tr('分批扫描 {0} 个位置，结果合并显示', scanCount) }}</small
        >
        <small v-else-if="scanCount < total"
          >{{ tr('子目录随上层一起扫描，共 {0} 个位置', scanCount) }}</small
        >
        <small v-if="inventory.withDocker">{{ tr('包含 Docker') }}</small>
      </div>
      <div class="inv-buttons">
        <button
          v-if="accepted.length"
          class="outline"
          data-save-selected
          :disabled="
            busy ||
            rows.length + accepted.length > 512 ||
            catalog?.loadingSuggestions()
          "
          @click="run('save')"
        >{{ tr(' 加入常用目录（{0}） ', accepted.length) }}</button>
        <button
          data-scan-selected
          class="primary"
          :disabled="
            busy ||
            !scanCount ||
            scanCount > 512 ||
            inventory.stale ||
            inventory.busy ||
            inventory.state.paused ||
            !inventory.state.ready
          "
          @click="startSelected"
        >
          <ScanLine />{{ tr('开始扫描 ') }}</button>
      </div>
    </div>
    <section v-if="preview" data-model-page>
      <h3>{{ tr('{0} · 本批模型（只读）', displayMessage(preview.root.label)) }}</h3>
      <p v-if="!preview.items.length">{{ tr('此目录未发现模型候选') }}</p>
      <ul>
        <li v-for="item in preview.items.slice(0, 50)" :key="item.path">
          {{ tr('{0} · {1} · {2} 字节 ', item.path, item.precision ?? tr('未知'), item.bytes.toLocaleString(language())) }}</li>
      </ul>
      <button
        :disabled="preview.offset === 0"
        @click="models(preview.root, preview.offset - 50)"
      >{{ tr(' 上一页 ') }}</button>
      <button
        :disabled="preview.items.length <= 50"
        @click="models(preview.root, preview.offset + 50)"
      >{{ tr(' 下一页 ') }}</button>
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
  margin: 14px 0;
}
.workspace {
  margin: 8px 0;
  border: 1px solid #e6e1f1;
  border-radius: 12px;
  overflow: hidden;
}
.workspace summary {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 12px;
  background: #f6f4fb;
  cursor: pointer;
}
.workspace summary span {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.workspace summary strong {
  font-size: 13px;
  color: #6042a2;
}
.workspace summary::after {
  content: "›";
  font-size: 20px;
}
.workspace[open] summary::after {
  transform: rotate(90deg);
}
.recommend-list .workspace label {
  padding: 8px 16px 8px 40px;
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
.choice label span,
.recommend-list label span {
  flex: 1;
  min-width: 0;
}
.choice small,
.recommend-list small {
  display: block;
  line-height: 1.55;
}
.choice small:last-of-type,
.recommend-list label > small {
  flex: none;
}
.choice {
  grid-template-columns: minmax(0, 1fr) auto auto;
  padding-block: 10px;
}
.folder-menu {
  position: relative;
  padding: 0;
}
.folder-menu summary {
  display: flex;
  padding: 7px;
  align-items: center;
}
.folder-menu > div {
  position: absolute;
  right: 0;
  top: 100%;
  padding: 5px;
  border: 1px solid #e6deef;
  background: white;
  border-radius: 12px;
  box-shadow: 0 6px 24px #29145222;
  z-index: 5;
  min-width: 142px;
}
.folder-menu button {
  width: 100%;
  white-space: nowrap;
}
.folder-menu button:hover {
  background: #f4f1fa;
}
.inv-foot.folder-actions {
  position: sticky;
  bottom: 8px;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  padding: 12px 18px;
  box-shadow: 0 4px 24px #32145818;
  border: 0;
}
.folder-actions .feedback {
  flex-basis: 100%;
  overflow-wrap: anywhere;
  max-height: 36vh;
  overflow: auto;
}
.folder-actions details[open] {
  max-height: 28vh;
  overflow: auto;
}
.folder-actions .selection {
  flex: 1 1 152px;
}
.folder-actions .inv-buttons {
  flex-wrap: wrap;
}
.folder-actions summary {
  margin: 0;
}
.folder-count {
  display: inline-block;
  vertical-align: middle;
  margin-left: 6px;
  padding: 1px 8px;
  color: #6344a6;
  background: #f0ebfb;
  border-radius: 12px;
  font:
    600 13px/1.5 "Segoe UI",
    sans-serif;
}
.choice label small,
.recommend-list label span small {
  padding: 0;
  margin: 3px 0 0;
}
.recommended h3 {
  margin: 0;
}
.scope-docker {
  font-size: 14px;
}
@media (max-width: 850px) {
  .choice {
    padding-left: 12px;
  }
  .folder-actions .inv-buttons button {
    padding-inline: 10px;
  }
}
</style>
