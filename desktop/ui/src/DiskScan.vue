<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import Feedback from "./Feedback.vue";
import { Search, HardDrive, Box, ScanLine, Plus, Lock } from "@lucide/vue";
const emit = defineEmits<{ rules: [] }>();

import Publishers from "./Publishers.vue";
import ExternalIndex from "./ExternalIndex.vue";
import { watch, computed, ref, onMounted, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const props = defineProps<{
  hash: boolean;
  reconcile: boolean;
  size: (n: number | null) => string;
}>();
type Disk = {
  mft?: boolean;
  letter: string;
  token: string;
  total: number;
  free: number;
};
const store = useInventory(),
  disks = ref<Disk[]>([]),
  chosen = ref<string[]>([]),
  loading = ref(false),
  starting = ref(false),
  error = ref("");
function reconcileChoices(list: Choice[]) {
  choices.value = list;
  const keys = new Set(list.flatMap((r) => (r.label ? [r.id.join()] : [])));
  for (const k of ["files", "models", "flows"] as const)
    folders.value[k] = folders.value[k].filter((key) => keys.has(key));
}
const scanMessage = ref("");
const scanFailed = ref(false);
const mft = ref(false);
const key = "inventory.drives.v1";
const locked = computed(() => store.busy || store.state.busy || starting.value);
const selected = computed(() =>
  disks.value.filter((d) => chosen.value.includes(d.letter + d.token)),
);
let timer = 0,
  ended = false,
  initialized = false;
function initial() {
  try {
    const x = JSON.parse(localStorage.getItem(key) ?? "null");
    if (Array.isArray(x) && x.every((s) => typeof s === "string"))
      return x as string[];
  } catch {}
  return disks.value
    .filter((d) => d.letter === "C")
    .map((d) => d.letter + d.token);
}
async function refresh() {
  if (loading.value || starting.value || document.hidden) return;
  loading.value = true;
  try {
    const rows = await invoke<Disk[]>("list_disks");
    if (ended) return;
    disks.value = rows;
    if (rows.length && !initialized) {
      chosen.value = initial();
      initialized = true;
    }
    error.value = "";
  } catch {
    disks.value = [];
    error.value = "无法读取本机磁盘，请刷新或选择文件夹。";
  } finally {
    loading.value = false;
  }
}
function toggle() {
  chosen.value =
    selected.value.length === disks.value.length
      ? []
      : disks.value.map((d) => d.letter + d.token);
}
type Mode = "files" | "models" | "flows";
type Choice = { label: string | null; id: number[] };
const mode = ref<Mode>("files"),
  choices = ref<Choice[]>([]),
  editing = ref(false),
  catalog = ref(false),
  sessions = ref(false);
const folders = ref<Record<Mode, string[]>>({
  files: [],
  models: [],
  flows: [],
});
const presetKey = "inventory.plan.v1";
try {
  const config = JSON.parse(localStorage.getItem(presetKey) ?? "null");
  if (
    config &&
    ["files", "models", "flows"].every(
      (k) =>
        Array.isArray(config.folders?.[k]) &&
        config.folders[k].every((v: unknown) => typeof v === "string"),
    )
  ) {
    if (config.mode === "models" || config.mode === "flows") mode.value = config.mode;
    folders.value = config.folders;
    catalog.value = config.catalog === true;
    sessions.value = config.sessions === true;
  }
} catch {}
watch(
  [mode, folders, sessions, catalog],
  () => {
    try {
      localStorage.setItem(
        presetKey,
        JSON.stringify({
          mode: mode.value,
          folders: folders.value,
          sessions: sessions.value,
          catalog: catalog.value,
        }),
      );
    } catch {
      error.value = "未能保存扫描设置";
    }
  },
  { deep: true },
);
const folderError = ref("");
const readingFolders = ref(false);
const preset = computed(() => ({files:"磁盘与额外目录", models:"跨盘模型库", flows:"工作流 JSON 清单"})[mode.value]);
defineExpose({ reconcileChoices, mode, preset });
async function directories(kind: "add" | "list") {
  if (readingFolders.value || locked.value) return;
  readingFolders.value = true;
  try {
    reconcileChoices(
      await invoke<Choice[]>("scan_choices", {
        action: { kind },
      }),
    );
    editing.value = true;
    folderError.value = "";
  } catch {
    folderError.value = kind === "add" ? "未能添加目录，请核对常用目录。" : "无法读取预设目录。";
  } finally {
    readingFolders.value = false;
  }
}
const extra = computed(() => folders.value[mode.value]);
watch(
  () => [mode.value, chosen.value.join(","), extra.value.length],
  () => {
    mft.value = false;
    scanMessage.value = "";
  },
);
const startLabel = computed(() => {
  if (mode.value !== "files") return tr('扫描{0}', displayMessage(preset.value));
  if (extra.value.length || store.withDocker || !selected.value.length) return tr('扫描已选范围');
  return selected.value.length === 1 ? tr('扫描 {0} 盘', selected.value[0].letter) : tr('扫描已选的 {0} 个磁盘', selected.value.length);
});
const hasScope = computed(
  () =>
    extra.value.length > 0 ||
    (mode.value === "files" && selected.value.length > 0),
);
async function start() {
  if (locked.value || readingFolders.value || (folderError.value && extra.value.length) || !hasScope.value) return;
  const ids = extra.value.map((x) => x.split(",").map(Number));
  const selection = selected.value.map((d) => [d.letter, d.token]);
  starting.value = true;
  scanMessage.value = "";
  scanFailed.value = false;
  error.value = "";
  try {
    if (
      await invoke<boolean>("scan_disks", {
        ...(mode.value === "files"
          ? {
              quick: true,
              ...(mft.value &&
              selected.value[0]?.mft &&
              selection.length === 1 &&
              !ids.length
                ? { mft: true }
                : {}),
            }
          : {}),
        selection: mode.value === "files" ? selection : [],
        hash: false,
        reconcile: false,
        ...(ids.length ? { extra: ids } : {}),
        ...(mode.value !== "files" ? { collection: mode.value } : {}),
      })
    ) {
      try {
        if (mode.value === "files")
          localStorage.setItem(
            key,
            JSON.stringify(selection.map(([letter, token]) => letter + token)),
          );
      } catch {}
      store.dockerPending = mode.value === "files" && store.withDocker;
      if (store.archived) await store.reopen(null);
      await store.refresh();
    } else {
      scanMessage.value = "本次扫描未启动，选择已保留。";
    }
  } catch (e) {
    scanFailed.value = true;
    scanMessage.value = typeof e === "string" ? e : "磁盘扫描未能启动，请刷新重试。";
  } finally {
    mft.value = false;
    starting.value = false;
  }
}
onMounted(() => {
  void refresh();
  if (Object.values(folders.value).some((ids) => ids.length))
    void directories("list");
  timer = window.setInterval(refresh, 30000);
  document.addEventListener("visibilitychange", refresh);
});
onBeforeUnmount(() => {
  ended = true;
  clearInterval(timer);
  document.removeEventListener("visibilitychange", refresh);
});
</script>
<template>
  <section class="disk-scan" :aria-label="tr('按磁盘扫描')" :aria-busy="loading && !disks.length">
    <div class="disk-actions">
      <h2 style="margin-right: auto">{{ mode === "files" ? tr('选择磁盘') : displayMessage(preset) }}</h2>
      <button v-if="mode !== 'files'" class="outline" :disabled="locked" @click="mode = 'files'">{{ tr('返回磁盘扫描') }}</button>
      <button class="inv-link" @click="emit('rules')">
        <Search />{{ tr('AI 目录发现范围 ') }}</button>

      <button
        v-if="mode === 'files'"
        data-all
        :disabled="locked || !disks.length"
        @click="toggle"
      >
        {{ selected.length === disks.length && disks.length ? tr('取消全选') : tr('全选磁盘') }}
      </button>
    </div>
    <div v-if="mode === 'files' && loading && !disks.length && !error" class="disk-grid placeholders" aria-hidden="true">
      <div v-for="i in 3" :key="i"></div>
    </div>
    <div v-else-if="mode === 'files'" class="disk-grid">
      <label
        v-for="disk in disks"
        :key="disk.token + disk.letter"
        :class="{ chosen: selected.includes(disk) }"
      >
        <div class="inv-bar">
          <HardDrive aria-hidden="true" /><b>{{ tr('{0} 盘', disk.letter) }}</b><input
            type="checkbox"
            v-model="chosen"
            :disabled="locked"
            :value="disk.letter + disk.token"
          />
        </div>
        <progress
          :value="disk.total - disk.free"
          :max="disk.total"
          :aria-label="tr('{0} 盘已用空间', disk.letter)"
        />
        <small>{{ tr('可用 {0} / {1}', size(disk.free), size(disk.total)) }}</small>
      </label>
    </div>
    <label v-if="mode === 'files'" class="inv-docker">
      <input type="checkbox" v-model="store.withDocker" :disabled="locked" /><i
        class="inv-symbol"
        ><Box
      /></i>
      <div>
        <b>{{ tr('同时检查 Docker Desktop') }}</b
        ><small>{{ tr('通过本机引擎单独读取镜像、容器和缓存清单。') }}</small>
      </div>
      <span class="inv-buttons"><Lock />{{ tr('容器默认保护') }}</span></label
    >
    <p v-if="mode !== 'files'">{{ tr('仅扫描加入本预设的目录。磁盘选择已保留，返回磁盘扫描后生效。') }}</p>
    <div class="disk-actions">
      <h2 style="margin-right: auto">{{ mode === "files" ? tr('额外文件夹') : tr('为{0}添加目录', displayMessage(preset)) }}</h2>
      <button :disabled="locked || readingFolders" data-settings @click="directories('list')">{{ tr(' 加入扫描预设（{0}） ', extra.length) }}</button>
      <button :disabled="locked || readingFolders" @click="directories('add')" class="outline">
        <Plus />{{ tr('保存到常用目录 ') }}</button>
    </div>
    <Feedback v-if="folderError" tone="error" urgent :title="folderError">
      <button :disabled="locked || readingFolders" @click="directories('list')">{{ tr('重新读取目录') }}</button>
    </Feedback>
    <div v-if="editing">
      <p>{{ tr('添加会保存到常用目录。勾选后加入扫描预设，取消勾选后仍保留在常用目录。') }}</p>
      <label v-for="c in choices" :key="c.id.join()"
        ><input
          type="checkbox"
          :disabled="locked || !c.label"
          data-extra-choice
          v-model="folders[mode]"
          :value="c.id.join()"
        />{{ displayMessage(c.label) || tr('不可用') }}</label
      >
      <button :disabled="locked" @click="folders[mode] = []">{{ tr(' 清空本预设目录 ') }}</button>
      <button @click="editing = false">{{ tr('收起') }}</button>
      <label
        ><input type="checkbox" v-model="sessions" />{{ tr('核对 Codex 会话索引（手动提供）') }}</label
      >
      <ExternalIndex v-if="sessions" /><label
        ><input
          type="checkbox"
          v-model="catalog"
        />{{ tr('公开模型目录（更新前另行确认）') }}</label
      ><Publishers v-if="catalog" />
      <p>{{ tr('工作流仅列出 JSON 文件。依赖核对需在模型明细中单独发起。') }}</p>
    </div>
    <details class="inv-options">
      <summary>{{ tr('扫描预设与高级选项 · {0}', displayMessage(preset)) }}</summary>
      <div class="disk-actions">
        <label
          >{{ tr('扫描预设 ') }}<select v-model="mode" :disabled="locked">
            <option value="files">{{ tr('磁盘与额外目录') }}</option>
            <option value="models">{{ tr('跨盘模型库') }}</option>
            <option value="flows">{{ tr('工作流 JSON 清单') }}</option>
          </select></label
        >
        <button :disabled="loading || starting" @click="refresh">{{ tr('刷新') }}</button>
      </div>
      <label
        v-if="
          mode === 'files' &&
          selected.length === 1 &&
          !extra.length &&
          selected[0]?.mft
        "
      >
        <input type="checkbox" data-mft v-model="mft" :disabled="locked" />{{ tr('MFT 盘点（按需请求管理员权限） ') }}<span
          >{{ tr('优先用 USN 变更日志更新本地索引。重建时会在内存处理整卷文件名和大小，包含私密目录。仅保存授权范围内的结果和编号。') }}</span
        >
      </label>
    </details>
    <div
      class="inv-foot scan-command"
      :class="{ inactive: store.state.paused || !store.state.ready }"
    >
      <div class="scope-summary">
        <b v-if="hasScope">
          {{ mode === "files" ? selected.map((d) => tr('{0} 盘', d.letter)).join("、") : "" }}
          {{
            extra
              .map(
                (id) =>
                  choices.find((c) => c.id.join() === id)?.label ||
                  tr('待核对的常用目录'),
              )
              .join("、")
          }}
          {{ mode === "files" && store.withDocker ? " + Docker" : "" }}</b
        ><b v-else>{{ mode === "files" ? tr('请选择磁盘或文件夹') : tr('请为当前预设选择目录') }}</b
        ><small>
          {{ mode === "files" ? tr('仅扫描文件元数据，不读取文件内容') : displayMessage(preset) }}
        </small>
      </div>
      <button
        data-start-disks
        :aria-busy="starting"
        class="primary"
        :disabled="
          locked || readingFolders || (!!folderError && !!extra.length) || !hasScope || store.state.paused || !store.state.ready
        "
        @click="start"
      >
        <ScanLine />{{ starting ? tr('等待确认…') : store.state.busy ? tr('扫描中…') : startLabel }}
      </button>
    </div>
    <Feedback v-if="scanMessage && !store.state.busy" :title="scanMessage" reveal
      :tone="scanFailed ? 'error' : 'info'" :urgent="scanFailed">
      <button v-if="scanFailed" :disabled="loading || starting" @click="scanMessage = ''; refresh()">{{ tr('刷新磁盘') }}</button>
    </Feedback>
    <Feedback v-if="error && mode === 'files'" tone="error" urgent :title="displayMessage(error)">
      <button :disabled="loading || starting" @click="refresh">{{ tr('刷新磁盘') }}</button>
    </Feedback>

    <p v-else-if="mode === 'files' && !disks.length" role="status">
      {{ loading ? tr('正在读取磁盘…') : tr('未找到可用的本地固定盘，可选择文件夹扫描。') }}
    </p>
    <p v-else-if="mode === 'files' && chosen.length > selected.length">{{ tr(' 上次选择的部分磁盘不在线或已更换，请核对后重选。 ') }}</p>
    <p v-else-if="store.state.busy">{{ tr('扫描中，可随时取消。') }}</p>
  </section>
</template>
<style scoped>
.disk-scan {
  overflow: visible;
  border: none;
  background: none;
  padding: 0;
  margin: 0;
}
.disk-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.primary {
  margin-left: auto;
}
.disk-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(170px, 100%), 1fr));
  gap: 10px;
  margin-top: 8px;
}
.disk-grid label {
  display: grid;
  gap: 10px;
  border: 1px solid #dcd9e5;
  background: white;
  border-radius: 12px;
  padding: 14px;
  cursor: pointer;
  margin: 0;
  color: #332c42;
}
.disk-grid label:not(:has(:disabled)):hover { border-color: #926bdb; }
.disk-grid label:has(:disabled) { cursor: default; }
progress {
  width: 100%;
  height: 8px;
  accent-color: #6540b2;
}
input {
  accent-color: #6540b2;
}
small,
p {
  font-size: 13px;
  color: #625b70;
}

.disk-actions { margin-top: 12px; }
.disk-grid .chosen {
  background: #faf8ff;
  border-color: #8053ed;
  outline: 1px solid #8053ed;
  outline-offset: -2px;
}
.disk-grid svg {
  color: #7552cb;
}
.inv-docker {
  border-radius: 14px;
  border: 1px solid #e6e2ee;
  background: white;
  padding: 12px 16px;
  margin: 14px 0;
  gap: 12px;
}
.inv-docker span {
  margin-left: auto;
  color: #6142b8;
}
.inv-docker small {
  margin-top: 4px;
}
.inv-bar {
  display: flex;
  justify-content: space-between;
}
progress {
  height: 9px;
  appearance: none;
}
progress::-webkit-progress-bar {
  background: #eeeaf4;
  border-radius: 6px;
  overflow: hidden;
}
progress::-webkit-progress-value {
  background: #7954ce;
}
.inv-bar b { margin-right: auto; }
.inv-docker > div { flex: 1 1 230px; }
.inv-docker .inv-buttons { gap: 5px; font-size: 13px; }
.disk-grid small { padding: 0; margin: 0; font-variant-numeric: tabular-nums; }
.placeholders > div { height: 102px; border-radius: 12px; background: #ece9f3; }
.scan-command {
  flex-wrap: nowrap;
  gap: 12px;
  margin: 14px 0;
  bottom: 0;
  padding: 12px 18px;
  box-shadow: 0 -3px 16px #25144014;
}
.scan-command.inactive { position: static; }
.scope-summary { max-height: 18vh; overflow-y: auto; }
.disk-scan :is(input,summary,button):not([data-start-disks]) { scroll-margin-block-end: 120px; }
@media (max-height: 640px) {
  .disk-grid label { padding: 11px 12px; gap: 7px; }
  .disk-actions { margin-top: 8px; }
  .inv-docker + .disk-actions { margin-top: 18px; }
  .inv-docker { padding: 10px 12px; margin: 10px 0; }
  .scan-command { padding: 10px 14px; border-radius: 12px 12px 0 0; }
}
</style>
