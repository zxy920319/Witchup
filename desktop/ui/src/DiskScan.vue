<script setup lang="ts">
import { Search, HardDrive, Box, ScanLine, Plus, Lock } from "@lucide/vue";
const rules = ref<HTMLDialogElement>();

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
const quick = ref(true);
function regular() {
  quick.value = false;
  mode.value = "files";
  mft.value = false;
}
function reconcileChoices(list: Choice[]) {
  choices.value = list;
  const keys = new Set(list.flatMap((r) => (r.label ? [r.id.join()] : [])));
  for (const k of ["files", "models", "flows"] as const)
    folders.value[k] = folders.value[k].filter((key) => keys.has(key));
}
defineExpose({
  regular,
  reconcileChoices,
  showRules: () => rules.value?.showModal(),
});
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
  modelHash = ref(false),
  minimum = computed({
    get: () => store.scanMinimum,
    set: (value: number) => {
      store.scanMinimum = value;
    },
  }),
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
    folders.value = config.folders;
    modelHash.value = config.modelHash === true;
    catalog.value = config.catalog === true;
    sessions.value = config.sessions === true;
    if ([0, 1, 4, 16, 64, 100, 512].includes(config.minimum))
      minimum.value = config.minimum;
  }
} catch {}
watch(
  [folders, minimum, modelHash, sessions, catalog],
  () => {
    try {
      localStorage.setItem(
        presetKey,
        JSON.stringify({
          folders: folders.value,
          minimum: minimum.value,
          modelHash: modelHash.value,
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
async function directories(kind: "add" | "list") {
  try {
    reconcileChoices(
      await invoke<Choice[]>("scan_choices", {
        action: { kind },
      }),
    );
    editing.value = true;
    error.value = "";
  } catch {
    error.value = "目录不可用，请重试";
  }
}
const extra = computed(() => folders.value[mode.value]);
watch(
  () => [
    mode.value,
    props.hash,
    quick.value,
    chosen.value.join(","),
    extra.value.length,
  ],
  () => {
    mft.value = false;
  },
);
const hasScope = computed(
  () =>
    extra.value.length > 0 ||
    (mode.value === "files" && selected.value.length > 0),
);
async function start() {
  if (locked.value || !hasScope.value) return;
  const hash =
    mode.value === "models"
      ? modelHash.value
      : mode.value === "files" && props.hash;
  const ids = extra.value.map((x) => x.split(",").map(Number));
  const selection = selected.value.map((d) => [d.letter, d.token]);
  starting.value = true;
  error.value = "";
  try {
    if (
      await invoke<boolean>("scan_disks", {
        ...(mode.value === "files" && !hash && quick.value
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
        hash,
        reconcile: hash && props.reconcile,
        ...(ids.length ? { extra: ids } : {}),
        ...(mode.value !== "files" ? { collection: mode.value } : {}),
        ...(hash && mode.value === "files" && minimum.value
          ? { minimum: minimum.value }
          : {}),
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
    }
  } catch (e) {
    error.value = typeof e === "string" ? e : "磁盘扫描未能启动，请刷新重试。";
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
  <section class="disk-scan" aria-label="按磁盘扫描">
    <div class="disk-actions">
      <h2 style="margin-right: auto">选择磁盘</h2>
      <button class="inv-link" @click="rules?.showModal()">
        <Search />AI 目录发现范围
      </button>
      <dialog class="inv-dialog" ref="rules">
        <h2>AI 目录发现范围</h2>
        <p>
          只在本次选择的磁盘和文件夹内识别。发现以下工具目录时，仅记录目录存在，不进入私密目录。
        </p>
        <p>
          Codex、DSH、Claude、Gemini、OpenCode、Antigravity、Hermes、Cursor、Windsurf、Cline、Roo、Aider、Continue、Kiro、Qwen、Trae、Kilo、Copilot、OpenClaw
        </p>
        <p>
          另按可见的名称归纳模型、工作流、Skills、MCP
          和插件，不读取会话正文与凭据。
        </p>
        <button class="primary" @click="rules?.close()">知道了</button>
      </dialog>
      <button
        v-if="mode === 'files'"
        data-all
        :disabled="locked || !disks.length"
        @click="toggle"
      >
        {{
          selected.length === disks.length && disks.length
            ? "取消全选"
            : "全选磁盘"
        }}
      </button>
    </div>
    <div v-if="mode === 'files'" class="disk-grid">
      <label
        v-for="disk in disks"
        :key="disk.token + disk.letter"
        :class="{ chosen: selected.includes(disk) }"
      >
        <div class="inv-bar">
          <HardDrive /><input
            type="checkbox"
            v-model="chosen"
            :disabled="locked"
            :value="disk.letter + disk.token"
          />
        </div>
        <b>{{ disk.letter }} 盘</b>
        <progress
          :value="disk.total - disk.free"
          :max="disk.total"
          :aria-label="disk.letter + ' 盘已用空间'"
        />
        <small>可用 {{ size(disk.free) }} / {{ size(disk.total) }}</small>
      </label>
    </div>
    <label v-if="mode === 'files'" class="inv-docker">
      <input type="checkbox" v-model="store.withDocker" :disabled="locked" /><i
        class="inv-symbol"
        ><Box
      /></i>
      <div>
        <b>同时检查 Docker Desktop</b
        ><small>通过本机引擎单独读取镜像、容器和缓存清单。</small>
      </div>
      <span class="inv-buttons"><Lock />容器默认保护</span></label
    >
    <div class="disk-actions">
      <h2 style="margin-right: auto">额外文件夹</h2>
      <button :disabled="locked" data-settings @click="directories('list')">
        设置目录（{{ extra.length }}）
      </button>
      <button :disabled="locked" @click="directories('add')" class="outline">
        <Plus />添加文件夹
      </button>
    </div>
    <div v-if="editing">
      <p>勾选后自动记住本预设的目录。整盘已包含的目录无需重复勾选。</p>
      <label v-for="c in choices" :key="c.id.join()"
        ><input
          type="checkbox"
          :disabled="locked || !c.label"
          data-extra-choice
          v-model="folders[mode]"
          :value="c.id.join()"
        />{{ c.label || "不可用" }}</label
      >
      <button :disabled="locked" @click="folders[mode] = []">
        清空本预设目录
      </button>
      <button @click="editing = false">收起</button>
      <label
        ><input type="checkbox" v-model="sessions" />核对 Codex
        会话索引（手动提供）</label
      >
      <ExternalIndex v-if="sessions" /><label
        ><input
          type="checkbox"
          v-model="catalog"
        />公开模型目录（更新前另行确认）</label
      ><Publishers v-if="catalog" />
      <p>工作流仅列出 JSON 文件。依赖核对需在模型明细中单独发起。</p>
    </div>
    <details class="inv-options">
      <summary>
        扫描方式 ·
        {{
          mode !== "files"
            ? "专项扫描"
            : quick && !hash
              ? "快速盘点"
              : "常规扫描"
        }}
        · 预设与高级选项
      </summary>
      <div class="disk-actions">
        <label
          >扫描预设
          <select v-model="mode" :disabled="locked">
            <option value="files">磁盘与额外目录</option>
            <option value="models">跨盘模型库</option>
            <option value="flows">工作流 JSON 清单</option>
          </select></label
        >
        <label v-if="mode === 'files' && hash"
          >查重下限
          <select v-model.number="minimum" :disabled="locked">
            <option
              v-for="n in [0, 1, 4, 16, 64, 100, 512]"
              :value="n"
              :key="n"
            >
              {{ n }} MiB
            </option>
          </select></label
        >
        <label v-if="mode === 'models'"
          ><input
            data-model-hash
            v-model="modelHash"
            type="checkbox"
            :disabled="locked"
          />模型查重</label
        >
        <button :disabled="loading || starting" @click="refresh">刷新</button>
      </div>
      <label v-if="mode === 'files' && !hash"
        ><input
          type="checkbox"
          v-model="quick"
          :disabled="locked"
        />快速盘点<span
          >只读目录列表和逻辑大小。取消勾选改为常规扫描，可核实分配空间、核对工具环境。</span
        ></label
      >
      <label
        v-if="
          mode === 'files' &&
          !hash &&
          quick &&
          selected.length === 1 &&
          !extra.length &&
          selected[0]?.mft
        "
      >
        <input type="checkbox" data-mft v-model="mft" :disabled="locked" />MFT
        盘点（按需请求管理员权限）
        <span
          >优先用 USN
          变更日志更新本地索引。重建时会在内存处理整卷文件名和大小，包含私密目录。仅保存授权范围内的结果和编号。</span
        >
      </label>
    </details>
    <div class="inv-foot">
      <div>
        <b v-if="hasScope">
          {{
            mode === "files"
              ? selected.map((d) => d.letter + " 盘").join("、")
              : ""
          }}
          {{
            extra
              .map(
                (id) =>
                  choices.find((c) => c.id.join() === id)?.label ||
                  "待核对的常用目录",
              )
              .join("、")
          }}
          {{ mode === "files" && store.withDocker ? " + Docker" : "" }}</b
        ><b v-else>请选择磁盘或文件夹</b
        ><small>
          {{
            mode === "files" && quick && !hash
              ? "快速盘点 · 先看空间和文件分布，不能核对工具环境"
              : "常规扫描 · 完整结束后可核对工具环境"
          }}
        </small>
      </div>
      <button
        data-start-disks
        class="primary"
        :disabled="
          locked || !hasScope || store.state.paused || !store.state.ready
        "
        @click="start"
      >
        <ScanLine />{{
          starting
            ? "等待确认…"
            : store.state.busy
              ? "扫描中…"
              : mode === "files" && selected.length
                ? "开始全盘扫描"
                : "开始扫描"
        }}
      </button>
    </div>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-else-if="mode !== 'files'">
      请设置本预设的目录，独立扫描，不含上方磁盘。已选
      {{ extra.length }} 个目录。
    </p>
    <p v-else-if="!disks.length">
      {{
        loading ? "正在读取磁盘…" : "未找到可用的本地固定盘，可选择文件夹扫描。"
      }}
    </p>
    <p v-else-if="chosen.length > selected.length">
      上次选择的部分磁盘不在线或已更换，请核对后重选。
    </p>
    <p v-else-if="store.state.busy">扫描中，可随时取消。</p>
  </section>
</template>
<style scoped>
.disk-scan {
  margin: 18px 0;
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
  grid-template-columns: repeat(auto-fit, minmax(168px, 1fr));
  gap: 10px;
  margin-top: 12px;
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
.disk-grid .chosen {
  background: #f4efff;
  border-color: #7854ca;
}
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
p[role="alert"] {
  color: #a12727;
}

.disk-scan {
  overflow: visible;
  border: none;
  background: none;
  padding: 0;
  margin: 0;
}
.disk-actions {
  margin-top: 20px;
}
.disk-grid label {
  padding: 16px;
  gap: 12px;
}
.disk-grid .chosen {
  background: #faf8ff;
  border-color: #8053ed;
  box-shadow: 0 0 0 1px #8053ed;
}
.disk-grid svg {
  color: #7552cb;
}
.inv-docker {
  border-radius: 14px;
  border: 1px solid #e6e2ee;
  background: white;
  padding: 18px 22px;
  margin: 20px 0;
  gap: 15px;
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
</style>
