<script setup lang="ts">
import { ui, locale } from "./i18n";
import AppDataReview from "./AppDataReview.vue";
import StorageReview, { type StorageReport } from "./StorageReview.vue";
import ProjectInsights, { type Project } from "./ProjectInsights.vue";
import Feedback from "./Feedback.vue";
import StatusToast from "./StatusToast.vue";
import { computed, nextTick, ref, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, FolderOpen, ShieldCheck, RefreshCw } from "@lucide/vue";
const emit = defineEmits<{ overview: [] }>();
type Item = {
  external?: boolean;
  cache?: boolean;
  artifact?: boolean;
  releaseFiles?: string[];
  origin?: { task: string; lease: number; ended: number };
  kind?: string;
  size?: { bytes: number; partial: boolean; note?: string };
  reviewPaths?: string[];
  outputs?: string[];
  registration?: boolean;
  eligible?: boolean;
  merge?: string;
  modified?: number;
  ignored?: number;
  path: string;
  repo: string;
  head: string;
  target: string;
  branch: string;
  reason: string;
  token: string;
  pending: boolean;
  active: boolean;
  protected: boolean;
  held: boolean;
  facts?: {
    estimate?: number;
    singleBytes?: number;
    shared?: number;
    retained?: number;
    selectedFiles?: number;
    idleUnits?: number;
    busyUnits?: number;
    local: number;
    localBytes: number;
    localTypes: Record<string, number>;
    files: number;
    bytes: number;
    types: [string, number][];
  };
};
type RecordRow = {
  retried?: boolean;
  drive?: string;
  freeBefore?: number;
  freeAfter?: number;
  pathAfter?: boolean;
  registeredBefore?: boolean;
  registeredAfter?: boolean;
  failed?: boolean;
  skipped?: boolean;
  reason?: string;
  task?: string;
  manual?: boolean;
  kind?: string;
  target?: string;
  path: string;
  repo: string;
  time: number;
  bytes: number;
  branch: string;
  branchDeleted: boolean;
  branchReason: string;
  reconciliation?: string;
  pending?: boolean;
  freed?: number;
  estimate?: number;
};
type Budget = {
  id: string;
  repo: string;
  bytes: number;
  trial: number[];
  free?: number;
  present: boolean;
  alert?: boolean;
  limits?: { cap: number; reserve: number; hours: number; automatic: boolean };
};
type Panel = {
  storage?: StorageReport;
  projects?: Project[];
  budgets?: Budget[];
  scheduled?: boolean;
  paused?: boolean;
  next?: number;
  outcome?: {
    removed: number;
    bytes: number;
    failures?: { path: string; reason: string }[];
    skips: { path: string; reason: string }[];
  };
  summary?: {
    time: number;
    roots: number;
    repos: number;
    skipped: number;
    removed: number;
    execute: boolean;
  };
  folders?: string[];
  enabled?: boolean;
  rules: { path: string; id: string }[];
  items: Item[];
  notes: string[];
  history: RecordRow[];
};
type Answer = {
  model: string;
  answer: { decision: string; evidence: string; limits: string; next: string };
};
type ConfirmationAction = "remove" | "outputs" | "discard" | "clean";
type ConfirmationItem = {
  retention?: string;
  external?: boolean;
  path: string;
  branch?: string;
  target?: string;
  kind?: string;
  merge?: string;
  modified?: number;
  ignored?: number;
  bytes?: number;
  estimate?: number;
  files?: number;
  local?: number;
  localBytes?: number;
  outputs?: string[];
};
type Confirmation = {
  id: string;
  action: ConfirmationAction;
  title: string;
  confirmLabel: string;
  message: string;
  items: ConfirmationItem[];
  count: number;
  totalBytes: number;
  lose: string;
  keep: string[];
  recovery: string;
  warning: string;
  expiresInSeconds: number;
};
type AnalysisModel = {
  id: string;
  label: string;
  status: string;
  name: string;
  ollama: boolean;
};
const model = ref(localStorage.getItem("workspace-analysis-model") || "");
const models = ref<AnalysisModel[]>([]);
const loadingModels = ref(false);
const selectedModel = computed(() =>
  models.value.find((m) => m.id === model.value),
);
function saveModel() {
  localStorage.setItem("workspace-analysis-model", model.value);
  localStorage.removeItem("workspace-local-model");
}
async function refreshModels() {
  if (loadingModels.value) return;
  loadingModels.value = true;
  try {
    const list = await invoke<AnalysisModel[]>("worktree_manager", {
      action: "models",
      values: [],
    });
    models.value = Array.isArray(list) ? list : [];
    const old = localStorage.getItem("workspace-local-model");
    if (!model.value) {
      model.value =
        (old
          ? models.value.find((m) => m.ollama && m.name === old)
          : models.value[0]
        )?.id || "";
    }
    if (!selectedModel.value) model.value = "";
  } catch {
    models.value = [];
    model.value = "";
  } finally {
    loadingModels.value = false;
  }
}
const data = ref<Panel>({ rules: [], items: [], notes: [], history: [] });
const tab = ref("可以清理"),
  path = ref(""),
  busy = ref(""),
  error = ref(""),
  selected = ref<string[]>([]),
  answers = ref<Record<string, Answer>>({});
const activeToken = ref("");
const askingKey = ref("");
const confirmation = ref<Confirmation | null>(null);
const confirmTokens = ref<string[]>([]);
const confirmBusy = ref(false);
const confirmError = ref("");
const expiredIntent = ref(false);
const noticeTone = ref<"success" | "warning" | "info">("info");
const keepNotice = ref(false);
const confirmDialog = ref<HTMLDialogElement | null>(null);
const cancelConfirmButton = ref<HTMLButtonElement | null>(null);
let confirmReturnFocus: HTMLElement | null = null;
const pending = computed(() => [...new Map(data.value.items.filter(r => r.pending).map(r => [r.token, r])).values()]);
const pendingGroups = computed(() => {
  const map = new Map<string, Item[]>();
  for (const row of pending.value) {
    const key = reason(row);
    const rows = map.get(key) || [];
    rows.push(row);
    map.set(key, rows);
  }
  return [...map]
    .map(([key, rows]) => ({
      key,
      rows,
      tokens: rows.map((r) => r.token),
    }))
    .sort((a, b) => b.rows.length - a.rows.length || a.key.localeCompare(b.key, "zh-CN"));
});
const activeItem = computed(
  () => pending.value.find((r) => r.token === activeToken.value) || pending.value[0] || null,
);
const tabLabels = computed(() => ({
  需要你确认: ui.value.needsDecision,
  可以清理: ui.value.eligible,
  项目与资源: ui.value.resources,
  受保护: ui.value.protectedTab,
  回收记录: ui.value.reclaimed,
}));
const counts = computed<Record<string, number>>(() => ({
  需要你确认: pending.value.length,
  可以清理: eligible.value.length,
  受保护: data.value.rules.length,
  项目与资源: data.value.projects?.length ?? 0,
  回收记录: data.value.history.filter((r) => !r.pending && !r.skipped).length,
}));
const query = ref(""),
  folderPick = ref<string[]>([]),
  notice = ref("");
const fmtTime = (t: number) => new Date(t * 1000).toLocaleString(locale.value);
const short = (s: string) => s.split(/[\\/]/).filter(Boolean).at(-1) || s;
const format = (n: number) =>
  n < 1024
    ? n + " B"
    : n < 1048576
      ? (n / 1024).toFixed(1) + " KiB"
      : n < 1073741824
        ? (n / 1048576).toFixed(1) + " MiB"
        : (n / 1073741824).toFixed(1) + " GiB";
function sizeFor(r: Item) {
  if (r.size) return (r.size.partial ? "至少 " : "") + format(r.size.bytes);
  if (r.facts) return format(r.facts.bytes);
  return "大小未统计";
}
function rowBytes(r: Item) {
  return r.facts?.estimate ?? r.size?.bytes ?? r.facts?.bytes ?? 0;
}
function cacheInfo(r: Item) {
  const f = r.facts;
  if (f?.singleBytes == null) return "空间未核实，已保留";
  return [
    f.idleUnits != null ? "闲置单元 " + f.idleUnits + " 个" : "",
    f.busyUnits ? "占用中 " + f.busyUnits + " 个，已跳过" : "",
    "逻辑大小 " + format(f.bytes),
    "单链接占用 " + format(f.singleBytes),
    "共享链接 " + f.shared + " 项",
    r.eligible ? "预计释放 " + format(f.estimate ?? 0) : "仅盘点",
    r.eligible ? "保留 " + f.retained + " 个文件" : "",
  ].filter(Boolean).join(" · ");
}
function hasKnownSize(r: Item) {
  return Boolean(r.facts) || Boolean(r.size && !r.size.partial);
}
const folders = computed(() =>
  (data.value.folders || []).filter(
    (f) =>
      f.toLowerCase().includes(query.value.trim().toLowerCase()) &&
      !data.value.rules.some((r) => r.path.toLowerCase() === f.toLowerCase()),
  ),
);
const categories = ["Git 工作树", "临时项目副本", "开发缓存", "外部检出", "历史安装包与发布产物"];
const breakdown = computed(() =>
  categories.map((label, i) => {
    const rows = eligible.value.filter(
      (r) =>
        r.eligible &&
        !r.protected &&
        (i === 0
          ? !r.kind && !r.external
          : i === 4 ? r.artifact : i === 3 ? r.external : i === 1
            ? r.kind === "临时项目副本"
            : !r.artifact && r.kind && r.kind !== "临时项目副本"),
    );
    return {
      label,
      rows,
      count: rows.length,
      size: format(rows.reduce((n, r) => n + rowBytes(r), 0)),
    };
  }),
);
const eligible = computed(() =>
  data.value.items.filter(
    (r) =>
      r.eligible &&
      !r.pending &&
      !r.protected &&
      !r.active &&
      !r.held &&
      !r.registration,
  ),
);
const localRows = computed(() => eligible.value.filter(r => !r.external));
const stale = computed(() => data.value.items.filter(r => r.registration && r.reason === "失效登记"));
const helpers = computed(() => (data.value.projects ?? []).flatMap(g =>
  g.trees.filter(t => t.state === "未登记辅助目录").map(t => t.path)));
function volumeEstimates(rows: ConfirmationItem[]) {
  const values = new Map<string, number>();
  for (const r of rows) {
    const drive = r.path.slice(0, 2).toUpperCase();
    values.set(drive, (values.get(drive) ?? 0) + (r.estimate ?? r.bytes ?? 0));
  }
  return [...values].map(([drive, n]) => drive + " " + format(n)).join(" · ");
}
function volumeResults(rows: RecordRow[]) {
  // History is newest first. Show the outer observations per drive so that
  // concurrent writes and skipped items are not added as reclaimed bytes.
  const drives = new Map<string, { before?: number; after?: number }>();
  for (const row of rows) {
    if (!row.drive || row.skipped) continue;
    if (!drives.has(row.drive)) drives.set(row.drive, { after: row.freeAfter });
    drives.get(row.drive)!.before = row.freeBefore;
  }
  return [...drives].map(([drive, {before, after}]) => {
    if (before == null || after == null) return drive + " · 未测量";
    return drive + " 可用空间 " + format(before) + " → " + format(after) + " · 净变化 " +
      (after < before ? "−" : "+") + format(Math.abs(after - before));
  });
}
const gib = 1024 ** 3;
const budgetId = ref("");
const budget = computed(() => data.value.budgets?.find((b) => b.id === budgetId.value) || data.value.budgets?.[0]);
const alerts = computed(() => data.value.budgets?.filter((b) => b.alert).length ?? 0);
const cap = ref(10), reserve = ref(0), hours = ref(72), automatic = ref(false);
function chooseBudget(b?: Budget) {
  budgetId.value = b?.id ?? "";
  cap.value = b?.limits ? b.limits.cap / gib : 10;
  reserve.value = (b?.limits?.reserve ?? 0) / gib;
  hours.value = b?.limits?.hours ?? 72;
  automatic.value = b?.limits?.automatic ?? false;
}
function saveBudget() {
  if (!budget.value?.present) return;
  return run("budget", [budget.value.id, JSON.stringify({
    hours: hours.value, cap: Math.round(cap.value * gib),
    reserve: Math.round(reserve.value * gib), automatic: automatic.value,
  })]);
}
const estimate = computed(() =>
  eligible.value.some((r) => !hasKnownSize(r))
    ? "大小未知"
    : format(eligible.value.reduce((n, r) => n + rowBytes(r), 0)),
);
const success = computed(() =>
  data.value.history.filter((r) => !r.pending && !r.skipped),
);
const recent = computed(() =>
  success.value.filter((r) => Date.now() / 1000 - r.time < 30 * 86400),
);
const checked = ref<string[]>([]);
const chosen = computed(() =>
  eligible.value.filter((r) => checked.value.includes(r.token)),
);
const sum = (rows: Item[]) =>
  rows.some((r) => !hasKnownSize(r))
    ? "大小待核对"
    : format(rows.reduce((n, r) => n + rowBytes(r), 0));
const total = (rows: RecordRow[]) =>
  format(rows.reduce((n, r) => n + r.bytes, 0));
const batches = computed(() => {
  const map = new Map<string, RecordRow[]>();
  data.value.history.forEach((r, i) => {
    if (r.pending && !r.failed) return;
    const id = r.task || "legacy-" + i;
    const list = map.get(id) || [];
    list.push(r);
    map.set(id, list);
  });
  return [...map].map(([id, rows]) => ({
    id,
    rows,
    first: rows[0],
    ok: rows.filter((r) => !r.skipped && !r.pending),
    errors: rows.filter(r => r.failed),
    volumes: volumeResults(rows),
    fail: rows.filter((r) => r.skipped),
  }));
});
function checkRows(rows: Item[], on: boolean) {
  const ids = new Set(checked.value);
  for (const r of rows)
    if (on) ids.add(r.token);
    else ids.delete(r.token);
  checked.value = [...ids];
}
function changeTab(name: string) {
  if (tab.value === name) return;
  tab.value = name;
  selected.value = [];
  activeToken.value = "";
  if (name === "需要你确认") {
    if (!models.value.length) void refreshModels();
  }
}
const mode = computed(() =>
  data.value.enabled
    ? data.value.paused
      ? "已暂停"
      : "已开启"
    : "已关闭",
);
const monthly = computed(() =>
  categories.map((label, i) => {
    const rows = recent.value.filter((r) =>
      !r.kind ? i === 0 : r.kind === "临时项目副本" ? i === 1 : r.kind === categories[4] ? i === 4 : i === 2,
    );
    return { label, count: rows.length, size: total(rows) };
  }),
);
const reasons: Record<string, string> = {
  不在授权目录内: "工作树在常用目录之外，未检查文件",
  失效登记: "Git 仍有记录，但找不到原目录",
  "分离 HEAD": "没有关联本地分支，保留当前版本",
  含忽略文件: "有 Git 忽略的本地文件，请确认是否需要留存",
  本地有修改或未跟踪文件: "还有未提交的文件或改动",
  尚未合入: "未确认成果已合并",
  缺少独立开发或合并记录: "没有足够证据确认工作已交付",
  "无法唯一确定集成分支，保留": "没有可靠的合并目标，已保留整个项目",
  已锁定: "Git 已锁定这个目录",
  "位于另一个常用目录，不自动删除": "位于另一个常用目录，未自动处理",
  "包含构建或依赖目录，未证明可重建": "包含构建或依赖目录，尚未确认能否重建",
  含嵌套仓库: "里面还有嵌套仓库，可能含有独立工作",
  "合并后仍有本地内容，需确认": "已合并，但本地仍有内容需要你确认",
  合入后相关文件已变化: "合入后本地文件又发生变化，需要核对",
  "内容等价，需复核": "内容看起来等价，仍需你复核",
};
function reason(r: Item) {
  return r.protected
    ? "已受保护"
    : r.held
      ? "已暂时保留"
      : reasons[r.reason] || r.reason || "状态待确认";
}
function headline(r: Item) {
  if (r.protected) return "已受保护，自动清理会跳过它。";
  if (r.held) return "已在本轮保留，状态变化后会再提醒。";
  if (r.active) return "正在被使用，暂时不会处理。";
  if (r.kind) return r.reason || "这个项目副本还需要你确认。";
  const why = r.reason || "";
  if (/未提交|未跟踪|本地有修改/.test(why)) return "还有未提交的文件，自动清理不会动它。";
  if (why.includes("忽略")) return "还有被 Git 忽略的本地文件，自动清理不会动它。";
  if (why.includes("构建或依赖")) return "这里有尚未确认能否重建的目录，自动清理不会动它。";
  if (why.includes("嵌套仓库")) return "里面还有嵌套仓库，自动清理不会动它。";
  if (why.includes("尚未合入") || why.includes("等价") || why.includes("已变化")) return "还没有确认成果已完整交付，自动清理不会动它。";
  if (why.includes("另一个常用目录")) return "它位于另一个常用目录，自动清理不会动它。";
  if (why.includes("集成分支") || why.includes("无法唯一确定")) return "没有可靠的集成分支，先保留整个项目。";
  if (why.includes("已锁定")) return "Git 已锁定这个目录，自动清理不会动它。";
  return "这条目录还需要你确认，自动清理不会动它。";
}
function factsFor(r: Item) {
  const facts: { label: string; value: string }[] = [];
  if (r.merge) {
    facts.push({
      label: "合并情况",
      value:
        r.merge +
        (r.modified ? ` · 本地 ${r.modified} 项变化` : ""),
    });
  } else if (r.modified) {
    facts.push({ label: "本地状态", value: `${r.modified} 项变化` });
  }
  if (r.ignored && !r.facts?.local) {
    facts.push({ label: "忽略文件", value: `${r.ignored} 个` });
  }
  if (r.facts?.local) {
    facts.push({
      label: "未跟踪（含忽略）",
      value: `${r.facts.local} 个 · ${format(r.facts.localBytes)}`,
    });
  }
  if (r.facts) {
    facts.push({
      label: "目录大小",
      value: `${r.facts.files} 个文件 · ${sizeFor(r)}`,
    });
  } else if (r.size) {
    facts.push({
      label: "目录大小",
      value: `${r.size.partial ? "至少 " : ""}${format(r.size.bytes)}`,
    });
  }
  if (r.active) facts.unshift({ label: "当前状态", value: "正在使用" });
  return facts.slice(0, 3);
}
const status = (r: Item) =>
  r.protected
    ? "已保护"
    : r.held
      ? "暂时保留"
      : r.active
        ? "使用中"
        : r.pending
          ? "待确认"
          : r.eligible
            ? "可回收"
            : "已保留";
const groups = computed(() => {
  const projects = new Map<string, Map<string, Item[]>>();
  for (const row of data.value.items) {
    if (!projects.has(row.repo)) projects.set(row.repo, new Map());
    const sections = projects.get(row.repo)!,
      k = reason(row);
    if (!sections.has(k)) sections.set(k, []);
    sections.get(k)!.push(row);
  }
  return [...projects].map(([repo, map]) => ({
    repo,
    sections: [...map],
    rows: [...map.values()].flat(),
    tokens: pending.value.filter((r) => r.repo === repo).map((r) => r.token),
  }));
});
type Progress = {
  cleaning?: boolean;
  enabled?: boolean;
  paused?: boolean;
  next?: number;
  done: number;
  total: number;
  folder: string;
  repos: number;
};
const progress = ref<Progress | null>(null);
let timer: ReturnType<typeof setInterval> | undefined,
  polling = false;
let pendingRequested = new URLSearchParams(location.search).get("tab") === "pending";
function showPending() {
  pendingRequested = false;
  tab.value = "需要你确认";
  if (pending.value.length) ensureModels();
  nextTick(() => {
    const tab = document.querySelector<HTMLElement>(".trees .tabs [aria-pressed=true]");
    tab?.focus({ preventScroll: true });
    tab?.scrollIntoView?.({ block: "nearest" });
  });
}
async function tick() {
  if (polling || confirmBusy.value) return;
  polling = true;
  try {
    const result = await invoke<Progress | null>("worktree_manager", {
      action: "progress",
      values: [],
    });
    if (pendingRequested && !busy.value && !confirmation.value && !document.querySelector("dialog[open]")) {
      await run("read");
      if (pendingRequested) showPending();
    }
    if (result && !result.total && typeof result.enabled === "boolean") {
      if (data.value.enabled !== result.enabled && !busy.value)
        await run("read");
      data.value.paused = result.paused;
      data.value.next = result.next;
    }
    if (result?.total) progress.value = result;
    else if (progress.value && !busy.value) {
      progress.value = null;
      await run("read");
    }
  } catch {
  } finally {
    polling = false;
  }
}
onUnmounted(() => clearInterval(timer));
function ensureModels() {
  if (!models.value.length && !loadingModels.value) void refreshModels();
}
function applyPanelResult(action: string, values: string[], result: Panel) {
  const includesCache = eligible.value.some((r) => r.cache && values.includes(r.token));
  const first =
    !data.value.summary &&
    !data.value.items.length &&
    !data.value.history.length;
  data.value = result;
  // A rescan may discover new directories. Only retain explicitly checked tokens.
  checked.value = chosen.value.map((r) => r.token);
  noticeTone.value = "success";
  keepNotice.value = ["clean", "discard", "remove", "outputs"].includes(action);
  if (action === "budget" || action === "budget_remove" || budgetId.value !== budget.value?.id)
    chooseBudget(budget.value);
  if (action === "project_settings") notice.value = "已保存项目提醒与完工回收设置。";
  if (action === "project_revoke") notice.value = "已撤销项目提醒和完工回收授权。";
  if (action === "budget") notice.value = "已保存项目缓存预算。";
  if (action === "budget_remove") notice.value = "已撤销此项目的预算和清理授权。";
  if (action === "read" && pendingRequested && !confirmation.value) showPending();
  else if (first) {
    if (eligible.value.some((r) => r.cache)) tab.value = "可以清理";
    else if (pending.value.length) {
      tab.value = "需要你确认";
      ensureModels();
    } else if (eligible.value.length) tab.value = "可以清理";
  }
  if (action === "clean" || action === "discard") {
    progress.value = null;
    const o = result.outcome;
    if (o?.skips.length || o?.failures?.length) noticeTone.value = "warning";
    if (o) checked.value = checked.value.filter((id) => !values.includes(id));
    if (o)
      notice.value =
        "已清理 " +
        o.removed +
        (includesCache ? " 项 · 逻辑大小 " : " 个目录 · 逻辑大小 ") +
        format(o.bytes) +
        "，跳过 " +
        o.skips.length +
        " 个" + (o.failures?.length ? "，失败 " + o.failures.length + " 个，请核对回收记录" : "") + "。";
  }
  if (action === "remove")
    notice.value = "已永久删除所选目录；分支和远端仓库仍然保留。";
  if (action === "outputs")
    notice.value = "已清理构建产物；工作树和分支保留。";
  if (action === "protect") {
    path.value = "";
    folderPick.value = [];
    notice.value =
      "已保护 " + values.length + " 个目录，可在「受保护」中解除。";
  }
  if (action === "release") notice.value = "已解除保护，下次巡检再判断。";
  if (action === "hold")
    notice.value = "已保留 " + values.length + " 项；状态变化时会再提醒。";
  if (action === "scan") {
    progress.value = null;
    notice.value = "扫描完成，没有删除任何文件。";
    answers.value = {};
  }
  delete answers.value.batch;
  selected.value = [];
}

async function showConfirmation(preview: Confirmation, tokens: string[]) {
  confirmError.value = "";
  expiredIntent.value = false;
  confirmTokens.value = tokens;
  confirmation.value = preview;
  await nextTick();
  const dialog = confirmDialog.value;
  if (dialog && typeof dialog.showModal === "function" && !dialog.open)
    dialog.showModal();
  cancelConfirmButton.value?.focus();
}

function hideConfirmation(restoreFocus = true) {
  const dialog = confirmDialog.value;
  if (dialog?.open && typeof dialog.close === "function") dialog.close();
  confirmation.value = null;
  confirmTokens.value = [];
  confirmError.value = "";
  const target = confirmReturnFocus;
  confirmReturnFocus = null;
  if (restoreFocus && target?.isConnected) target.focus();
}

function cancelConfirmation() {
  if (confirmBusy.value) return;
  const id = confirmation.value?.id;
  const cancelled = Boolean(id) && !confirmError.value;
  if (id)
    void invoke("worktree_manager", {
      action: "confirm_cancel",
      values: [id],
    }).catch(() => {});
  hideConfirmation();
  noticeTone.value = "info";
  keepNotice.value = false;
  if (cancelled) notice.value = "已取消，未删除任何文件。";
}

async function requestConfirmation(
  action: ConfirmationAction,
  tokens: string[],
) {
  if (busy.value) return;
  confirmReturnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  busy.value = "confirm-preview";
  error.value = "";
  notice.value = "";
  try {
    const preview = await invoke<Confirmation>("worktree_manager", {
      action: "confirm_preview",
      values: [action, ...tokens],
    });
    await showConfirmation(preview, tokens);
  } catch (e) {
    error.value = String(e);
    confirmReturnFocus = null;
  } finally {
    busy.value = "";
  }
}

async function renewPreview() {
  const current = confirmation.value;
  if (!current || !expiredIntent.value || confirmBusy.value) return;
  confirmBusy.value = true;
  try {
    const preview = await invoke<Confirmation>("worktree_manager", {
      action: "confirm_preview",
      values: [current.action, ...confirmTokens.value],
    });
    confirmation.value = preview;
    confirmError.value = "";
    expiredIntent.value = false;
    const body = confirmDialog.value?.querySelector(".confirm-body");
    if (body) body.scrollTop = 0;
  } catch {
    confirmError.value = "无法重新生成预览。请关闭后重新检查目录。";
    expiredIntent.value = false;
  } finally {
    confirmBusy.value = false;
    await nextTick();
    cancelConfirmButton.value?.focus();
  }
}
async function inspectRecords() {
  hideConfirmation(false);
  changeTab("回收记录");
  await run("read");
  await nextTick();
  document.querySelector<HTMLElement>(".tab-btn[aria-pressed='true']")?.focus();
}
async function commitConfirmation() {
  const current = confirmation.value;
  if (!current || confirmBusy.value || confirmError.value) return;
  confirmBusy.value = true;
  try {
    const result = await invoke<Panel | null>("worktree_manager", {
      action: "confirm_commit",
      values: [current.id],
    });
    if (!result) {
      confirmError.value = "操作没有执行。请关闭后刷新列表再核对。";
      return;
    }
    const { action } = current;
    const tokens = confirmTokens.value;
    hideConfirmation(false);
    applyPanelResult(action, tokens, result);
    await nextTick();
    const nextFocus =
      document.querySelector<HTMLElement>(".queue-item.active .item-open") ||
      document.querySelector<HTMLElement>(".detail-open") ||
      document.querySelector<HTMLElement>(".tab-btn[aria-pressed='true']");
    nextFocus?.focus();
  } catch (e) {
    // Only the pre-commit expiry response guarantees that no mutation began.
    expiredIntent.value = e === "确认已过期，请关闭后重新核对。";
    confirmError.value = expiredIntent.value
      ? "重新核对目录后，再决定是否清理。"
      : typeof e === "string" && e.trim() ? e : "执行结果尚未确认，请先核对回收记录和本机状态。";
    try {
      const fresh = await invoke<Panel | null>("worktree_manager", {
        action: "read",
        values: [],
      });
      if (fresh) applyPanelResult("read", [], fresh);
    } catch {
      // The error itself stays in the confirmation sheet.
    }
  } finally {
    confirmBusy.value = false;
    if (confirmError.value) {
      await nextTick();
      cancelConfirmButton.value?.focus();
    }
  }
}
async function run(action: string, values: string[] = [], answerKey = "") {
  if (
    action === "remove" ||
    action === "outputs" ||
    action === "discard" ||
    action === "clean"
  ) {
    await requestConfirmation(action, values);
    return;
  }
  if (busy.value) return;
  busy.value = action;
  error.value = "";
  notice.value = "";
  try {
    if (action === "ask" && !selectedModel.value)
      throw new Error(
        loadingModels.value
          ? "模型列表正在加载，请稍后重试"
          : "请先选择分析模型",
      );
    const call = <T,>() =>
      invoke<T>("worktree_manager", {
        action,
        values,
        ...(action === "ask" && model.value ? { model: model.value } : {}),
      });
    if (action === "pick")
      path.value = (await call<string | null>()) ?? path.value;
    else if (action === "ask") {
      const answer = await call<Answer>();
      const key =
        answerKey || (values.length > 1 ? "group:" + values[0] : values[0]);
      answers.value[key] = answer;
      if (key === "batch") answers.value.batch = answer;
    } else if (action === "open" || action === "project_processes") await call();
    else {
      const result = await call<Panel | null>();
      if (!result) {
        noticeTone.value = "info";
        keepNotice.value = false;
        notice.value = "已取消，未删除任何文件。";
        return;
      }
      applyPanelResult(action, values, result);
    }
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = "";
  }
}
async function ask(values: string[], key: string) {
  askingKey.value = key;
  try {
    await run("ask", values, key);
  } finally {
    askingKey.value = "";
  }
}
function dismissNotice() {
  notice.value = "";
}
function toggle(rows: Item[]) {
  const ids = rows.map((r) => r.token);
  selected.value = ids.every((id) => selected.value.includes(id))
    ? selected.value.filter((id) => !ids.includes(id))
    : [...new Set([...selected.value, ...ids])];
}
const picked = computed(() =>
  pending.value.filter((r) => selected.value.includes(r.token)),
);
let initialRead: Promise<void> | undefined;
const insights = ref<InstanceType<typeof ProjectInsights>>();
async function reveal(target: string) {
  await initialRead;
  if (!target || busy.value || confirmation.value) return;
  const normalize = (path: string) => path.replaceAll("/", "\\").toLowerCase();
  const group = data.value.projects?.find(g => g.trees.some(t => normalize(t.path) === normalize(target)));
  if (group) {
    changeTab("项目与资源");
    await nextTick();
    insights.value?.selectProject(group.id);
    await nextTick();
    document.querySelector<HTMLElement>('.trees [aria-label="查看项目"]')?.focus();
    return;
  }
  changeTab("全部目录");
  await nextTick();
  const row = Array.from(document.querySelectorAll<HTMLElement>(".trees [data-checkout]"))
    .find(el => normalize(el.dataset.checkout || "") === normalize(target));
  if (row) {
    row.focus();
    row.scrollIntoView?.({ block: "center" });
  } else {
    noticeTone.value = "info";
    notice.value = "当前盘点没有这个目录，请核对上次扫描范围。";
  }
}
async function revealPending() {
  pendingRequested = true;
  await initialRead;
  if (!pendingRequested || busy.value || confirmation.value || document.querySelector("dialog[open]")) return;
  await run("read");
  if (pendingRequested) showPending();
}
defineExpose({ reveal, revealPending, canLeave: () => !busy.value && !confirmation.value && !progress.value });
onMounted(() => {
  initialRead = run("read");
  timer = setInterval(tick, 1200);
});
</script>
<template>
  <main class="trees">
    <header class="page-head">
      <div class="head-copy">
        <h1>{{ ui.manageTitle }}</h1>
        <p v-if="data.summary" class="scan-meta">
          {{ ui.lastScan.replace('{time}', fmtTime(data.summary.time))
            .replace('{roots}', String(data.summary.roots))
            .replace('{repos}', String(data.summary.repos)) }}
          <template v-if="data.summary.skipped">
            · {{ ui.skippedFolders.replace('{count}', String(data.summary.skipped)) }}</template
          >
        </p>
        <p v-else class="scan-meta">
          {{ ui.scanHint }}
        </p>
      </div>
      <div class="head-actions">
        <button type="button" class="outline" :disabled="!!busy || !!progress" @click="emit('overview')">{{ ui.overview }}</button>
        <span v-if="busy && busy !== 'scan'" role="status" class="busy-chip">
          {{ busy === "ask" ? ui.preparingAI : ui.processing }}
        </span>
        <button
          type="button"
          class="outline"
          :disabled="!!busy || !!progress"
          @click="run('scan')"
        >
          <RefreshCw :size="16" />{{ ui.rescan }}
        </button>
      </div>
    </header>

    <section class="overview" :aria-label="ui.workspaceSummary">
      <button
        type="button"
        class="overview-card attention"
        :class="{ quiet: !pending.length }"
        @click="changeTab('需要你确认')"
      >
        <span class="overview-label">现在需要你决定</span>
        <strong class="overview-main">{{
          pending.length ? pending.length + " 项需要你确认" : "现在没有待确认项"
        }}</strong>
        <span class="overview-note">{{
          pending.length
            ? "先看原因，再决定保留还是删除。"
            : "有新变化时，会自动出现在这里。"
        }}</span>
      </button>
      <button type="button" class="overview-card" @click="changeTab('可以清理')">
        <span class="overview-label">可以清理 · {{ eligible.length }} 项</span>
        <strong class="overview-main">{{ estimate }}</strong>
        <span class="overview-note">{{
          eligible.length
            ? "预计可释放 · 只处理你勾选的目录。"
            : "当前没有符合清理规则的目录。"
        }}</span>
      </button>
      <div class="overview-card mode-card">
        <span class="overview-label">自动清理</span>
        <strong class="overview-main">{{ mode }}</strong>
        <span class="overview-note">
          <template v-if="data.enabled && !data.paused">
            {{
              data.next && data.next * 1000 > Date.now()
                ? "下次预计 " + fmtTime(data.next)
                : "等待空闲巡检"
            }}
            · 近 30 天已回收 {{ recent.length }} 个项目 · 逻辑大小 {{ total(recent) }}
          </template>
          <template v-else-if="data.paused">恢复巡检后，才会自动清理。</template>
          <template v-else
            >手动清理只处理你在「可以清理」里勾选的目录。</template
          >
        </span>
        <button
          v-if="data.enabled"
          type="button"
          class="overview-link"
          @click="changeTab('回收记录')"
        >
          查看回收记录 →
        </button>
      </div>
    </section>

    <div v-if="data.enabled && recent.length" class="submetrics">
      <span v-for="m in monthly" :key="m.label">
        {{ m.label }} · {{ m.count }} 个 · {{ m.size }}
      </span>
    </div>
    <div v-if="data.enabled" class="page-note">
      {{
        eligible.length
          ? "还有 " + eligible.length + " 个目录可以清理 · " + estimate
          : data.summary
            ? "当前没有符合自动清理条件的目录。"
            : "等待首次扫描"
      }}
    </div>
    <div v-if="progress && !progress.cleaning" class="page-note">
      下方显示上次扫描结果，完成后会自动更新。
    </div>
    <div v-if="progress || busy === 'scan'" role="status" class="scan-box">
      <progress :value="progress?.done" :max="progress?.total || 1"></progress>
      <span>{{
        progress
          ? progress.cleaning
            ? "正在复核并清理 " +
              (progress.done + 1) +
              " / " +
              progress.total +
              " · " +
              progress.folder
            : "正在检查 " +
              progress.folder +
              " · 已检查 " +
              progress.done +
              " / " +
              progress.total +
              " 个目录 · " +
              progress.repos +
              " 个仓库"
          : "正在核对常用目录…"
      }}</span>
    </div>

    <nav class="tabs" :aria-label="ui.workspaceViews">
      <div class="tablist">
        <button
          v-for="(label, name) in tabLabels"
          :key="name"
          type="button"
          class="tab-btn"
          :aria-pressed="tab === name"
          @click="changeTab(name)"
        >
          {{ label }}
          <span v-if="name !== '回收记录'" class="tab-count">{{
            counts[name]
          }}</span>
        </button>
      </div>
      <button
        v-if="tab !== '全部目录'"
        type="button"
        class="view-all"
        @click="changeTab('全部目录')"
      >
        {{ ui.allFolders }} <span v-if="data.items.length">{{ data.items.length }}</span> →
      </button>
      <button
        v-else
        type="button"
        class="view-all"
        @click="changeTab(pending.length ? '需要你确认' : '可以清理')"
      >
        ← {{ ui.returnPending }}
      </button>
    </nav>

    <div v-if="tab === '全部目录'" class="view-banner">
      <b>{{ ui.folderTitle }}</b>
      <span>{{ ui.folderHint }}</span>
    </div>

    <Feedback v-if="error" :title="error" tone="error" urgent reveal class="error-banner">
      <button type="button" :disabled="!!busy" @click="run('read')">
        刷新列表
      </button>
    </Feedback>
    <details v-if="data.outcome?.failures?.length" open class="log">
      <summary>清理未完成，请核对回收记录</summary>
      <p v-for="r in data.outcome.failures" :key="r.path">{{ r.path }} · {{ r.reason }}</p>
    </details>
    <details v-if="data.outcome?.skips.length" class="log">
      <summary>查看跳过原因</summary>
      <p v-for="r in data.outcome.skips" :key="r.path">
        {{ r.path }} · {{ r.reason }}
      </p>
    </details>

    <StatusToast v-if="notice" :message="notice" :tone="noticeTone"
      :persistent="keepNotice" @dismiss="dismissNotice" />

    <fieldset class="panel-body" :disabled="!!busy">
      <ProjectInsights ref="insights" v-if="tab === '项目与资源'"
        :projects="data.projects ?? []" :scheduled="data.scheduled && !data.paused"
        :format="format" @run="run" @history="changeTab('回收记录')" @processes="run('project_processes')" />
      <!-- 需要你确认：原因队列 + 单条决定区 -->
      <template v-else-if="tab === '需要你确认'">
        <details v-if="pending.length" class="model-picker">
          <summary>
            <span>AI 分析模型（可选）</span>
            <b>{{
              selectedModel
                ? selectedModel.label
                : loadingModels
                  ? "正在读取模型…"
                  : "选择分析模型"
            }}</b>
            <small v-if="selectedModel" class="model-status">{{
              selectedModel.status
            }}</small>
          </summary>
          <div class="model-controls">
            <select
              v-model="model"
              aria-label="分析模型"
              :disabled="loadingModels || !!busy"
              @change="saveModel"
            >
              <option value="" disabled>
                {{ loadingModels ? "正在读取模型…" : "选择分析模型" }}
              </option>
              <option v-for="m in models" :key="m.id" :value="m.id">
                {{ m.label }}
              </option>
            </select>
            <button
              type="button"
              class="outline small"
              :disabled="loadingModels || !!busy"
              @click="refreshModels"
            >
              刷新模型
            </button>
            <span v-if="!loadingModels && !models.length"
              >还没有可用的 AI 模型，可在 AI 设置中添加；不影响手动决定。</span
            >
            <span v-else
              >AI 只供你参考，不会自动改变目录状态；发送前还会再次确认。</span
            >
          </div>
        </details>

        <section v-if="answers.batch" class="batch-advice" aria-label="所选目录的 AI 参考">
          <div class="ai-head">
            <div>
              <b>所选目录的 AI 参考</b>
              <span class="ai-pill">仅为建议</span>
            </div>
            <span class="ai-model">{{ answers.batch.model }}</span>
          </div>
          <div class="ai-fields">
            <p><b>可能用途</b>{{ answers.batch.answer.decision }}</p>
            <p><b>依据</b>{{ answers.batch.answer.evidence }}</p>
            <p><b>风险与未知</b>{{ answers.batch.answer.limits }}</p>
            <p><b>建议下一步</b>{{ answers.batch.answer.next }}</p>
          </div>
          <small>AI 不会改变目录状态，也不会自动执行。</small>
        </section>

        <div v-if="pending.length" class="workbench">
          <section class="queue" aria-label="需要确认的目录">
            <div class="queue-head">
              <div>
                <b>按「为什么还需要你」分组</b>
                <span>共 {{ pending.length }} 项 · {{ sum(pending) }}</span>
              </div>
            </div>
            <div v-for="g in pendingGroups" :key="g.key" class="queue-group">
              <div class="group-label">
                <span>{{ g.key }} · {{ g.rows.length }} 项</span>
                <button
                  v-if="g.rows.length > 1"
                  type="button"
                  class="text-link"
                  @click="toggle(g.rows)"
                >
                  {{
                    g.rows.every((r) => selected.includes(r.token))
                      ? "取消此组"
                      : "选择此组"
                  }}
                </button>
              </div>
              <article
                v-for="r in g.rows"
                :key="r.token"
                class="queue-item"
                :class="{ active: activeItem?.token === r.token }"
              >
                <label class="item-check" :title="'选择 ' + short(r.repo)">
                  <input
                    v-model="selected"
                    type="checkbox"
                    :value="r.token"
                    :aria-label="r.path"
                  />
                </label>
                <button
                  type="button"
                  class="item-open"
                  @click="activeToken = r.token"
                >
                  <span class="item-title-row">
                    <strong>{{ short(r.repo) }}</strong>
                    <span class="status-pill">{{ status(r) }}</span>
                  </span>
                  <span class="item-branch"
                    >{{ r.branch
                    }}<template v-if="!r.registration && !r.kind">
                      → {{ r.target }}</template
                    ></span
                  >
                  <span class="item-meta">{{ sizeFor(r) }} · {{ g.key }}</span>
                </button>
              </article>
            </div>

            <div v-if="picked.length" class="selection-bar">
              <div class="selection-copy">
                <b>已选 {{ picked.length }} 项</b>
                <span>{{ sum(picked) }}</span>
              </div>
              <div class="selection-actions">
                <button
                  type="button"
                  class="outline small"
                  :disabled="!!busy"
                  @click="ask(picked.map((r) => r.token), 'batch')"
                >
                  {{
                    askingKey === "batch" ? "正在分析…" : "AI 帮我判断"
                  }}
                </button>
                <button
                  type="button"
                  class="primary"
                  @click="run('hold', picked.map((r) => r.token))"
                >
                  本次先保留
                </button>
                <button
                  type="button"
                  class="outline"
                  @click="run('protect', picked.map((r) => r.path))"
                >
                  保护所选
                </button>
                <span class="danger-sep">
                  <button
                    type="button"
                    class="danger"
                    :disabled="!!progress || data.paused"
                    @click="run('discard', picked.map((r) => r.token))"
                  >
                    永久删除所选…
                  </button>
                </span>
              </div>
            </div>
          </section>

          <section
            v-if="activeItem"
            class="detail"
            :aria-label="'目录：' + short(activeItem.repo)"
          >
            <div class="detail-head">
              <div class="detail-title">
                <h2>{{ short(activeItem.repo) }}</h2>
                <p>
                  {{ activeItem.branch
                  }}<template v-if="!activeItem.registration && !activeItem.kind">
                    → {{ activeItem.target }}</template
                  >
                </p>
              </div>
              <span class="status-pill">{{ status(activeItem) }}</span>
              <button
                type="button"
                class="outline small detail-open"
                @click="run('open', [activeItem.token])"
              >
                打开文件夹
              </button>
            </div>

            <div class="pathline">
              {{ activeItem.path
              }}<template v-if="activeItem.head">
                · {{ activeItem.head.slice(0, 8) }}</template
              >
            </div>

            <div class="why">
              <p class="eyebrow">为什么还在这里？</p>
              <h3>{{ headline(activeItem) }}</h3>
            </div>

            <div v-if="factsFor(activeItem).length" class="fact-grid">
              <div
                v-for="fact in factsFor(activeItem)"
                :key="fact.label"
                class="fact"
              >
                <small>{{ fact.label }}</small>
                <strong>{{ fact.value }}</strong>
              </div>
            </div>
            <p v-if="activeItem.size?.partial" class="support-line">
              {{ activeItem.size.note }}
            </p>

            <details class="evidence">
              <summary>查看完整证据</summary>
              <dl class="evidence-grid">
                <template v-if="activeItem.path">
                  <dt>完整路径</dt>
                  <dd>{{ activeItem.path }}</dd>
                </template>
                <template v-if="activeItem.merge || activeItem.modified">
                  <dt>提交与合并</dt>
                  <dd>
                    {{ activeItem.merge || "合并状态未说明"
                    }}<template v-if="activeItem.modified">
                      · 本地状态 {{ activeItem.modified }} 项变化</template
                    ><template v-if="activeItem.ignored">
                      · {{ activeItem.ignored }} 个忽略项</template
                    >
                  </dd>
                </template>
                <template v-if="activeItem.head">
                  <dt>当前提交</dt>
                  <dd>{{ activeItem.head.slice(0, 8) }}</dd>
                </template>
                <template v-if="activeItem.facts">
                  <dt>目录证据</dt>
                  <dd>
                    全目录 {{ activeItem.facts.files }} 个文件{{
                      activeItem.facts.types.length ? " · " : ""
                    }}{{
                      activeItem.facts.types
                        .map(([ext, n]) => ext + " × " + n)
                        .join("　")
                    }}
                  </dd>
                </template>
                <template v-if="activeItem.facts?.local">
                  <dt>未跟踪（含忽略文件）</dt>
                  <dd>
                    {{ activeItem.facts.local }} 个 ·
                    {{ format(activeItem.facts.localBytes) }} ·
                    {{
                      Object.entries(activeItem.facts.localTypes)
                        .map(([ext, n]) => ext + " × " + n)
                        .join("　")
                    }}
                  </dd>
                </template>
                <template
                  v-if="
                    !activeItem.facts &&
                    !activeItem.size &&
                    !activeItem.registration
                  "
                >
                  <dt>目录大小</dt>
                  <dd>大小未统计</dd>
                </template>
                <template v-if="activeItem.reviewPaths?.length">
                  <dt>请核对</dt>
                  <dd>{{ activeItem.reviewPaths.join("、") }}</dd>
                </template>
                <template v-if="activeItem.outputs?.length">
                  <dt>可单独清理的构建产物</dt>
                  <dd>{{ activeItem.outputs.join("、") }}</dd>
                </template>
              </dl>
              <p v-if="activeItem.registration" class="evidence-note">
                {{
                  activeItem.reason === "不在授权目录内"
                    ? "如需检查，可把所在目录加入常用目录。"
                    : activeItem.reason === "失效登记"
                      ? "可能已移动或手动移除。未清理 Git 记录。"
                      : "已保留，不执行自动删除。"
                }}
              </p>
            </details>

            <section class="ai-advice" aria-label="AI 参考">
              <div class="ai-head">
                <div>
                  <b>AI 参考</b>
                  <span class="ai-pill">仅为建议</span>
                </div>
                <span v-if="selectedModel" class="ai-model">
                  {{ selectedModel.label }} · {{ selectedModel.status }}
                </span>
              </div>
              <template v-if="answers[activeItem.token]">
                <div class="ai-fields">
                  <p>
                    <b>可能用途</b
                    >{{ answers[activeItem.token].answer.decision }}
                  </p>
                  <p>
                    <b>依据</b>{{ answers[activeItem.token].answer.evidence }}
                  </p>
                  <p>
                    <b>风险与未知</b
                    >{{ answers[activeItem.token].answer.limits }}
                  </p>
                  <p>
                    <b>建议下一步</b
                    >{{ answers[activeItem.token].answer.next }}
                  </p>
                </div>
                <small>这是模型建议，不是核验结论；目录仍然保留。</small>
              </template>
              <p
                v-else-if="askingKey === activeItem.token"
                role="status"
                class="ai-wait"
              >
                正在分析此目录…
              </p>
              <p v-else class="ai-hint">
                {{
                  selectedModel
                    ? "让模型帮你梳理可能用途、依据和风险。它不会替你做决定，也不会自动执行。"
                    : "还没有可选的 AI 模型。你可以继续手动判断；AI 不是必需步骤。"
                }}
              </p>
              <button
                type="button"
                class="text-link ask-action"
                :disabled="!!busy || !selectedModel"
                @click="ask([activeItem.token], activeItem.token)"
              >
                {{
                  askingKey === activeItem.token
                    ? "正在分析…"
                    : answers[activeItem.token]
                      ? "重新分析此目录"
                      : "AI 帮我判断"
                }}
              </button>
            </section>

            <div class="outcome-preview">
              <p class="preview-label">结果预览</p>
              <div class="preview-grid">
                <div>
                  <b>本次先保留</b>
                  <span>不改文件；状态变化时再提醒。</span>
                </div>
                <div>
                  <b>保护此目录</b>
                  <span>以后自动清理都跳过它，可随时解除。</span>
                </div>
                <div class="preview-danger">
                  <b>永久删除</b>
                  <span>删除目录及未提交文件，无法撤销；分支保留。</span>
                </div>
              </div>
            </div>

            <div class="detail-actions">
              <button
                type="button"
                class="primary"
                @click="run('hold', [activeItem.token])"
              >
                本次先保留
              </button>
              <button
                type="button"
                class="outline"
                @click="run('protect', [activeItem.path])"
              >
                保护此目录
              </button>
              <button
                v-if="
                  activeItem.outputs?.length &&
                  !activeItem.protected &&
                  !activeItem.held &&
                  !activeItem.active
                "
                type="button"
                class="outline"
                @click="run('outputs', [activeItem.token])"
              >
                仅清理构建产物
              </button>
              <span class="danger-sep">
                <button
                  type="button"
                  class="danger"
                  :disabled="!!progress || data.paused"
                  @click="run('remove', [activeItem.token])"
                >
                  永久删除…
                </button>
              </span>
            </div>
            <p class="action-hint">
              拿不准时，先选「本次先保留」；之后仍可改为保护或删除。
            </p>
          </section>
        </div>

        <div v-else class="empty-state">
          <b>现在没有需要你确认的目录。</b>
          <p>
            上次扫描：{{
              data.summary ? fmtTime(data.summary.time) : "尚未扫描"
            }}。有新变化时可以重新扫描。
          </p>
          <button
            type="button"
            class="outline"
            :disabled="!!busy || !!progress"
            @click="run('scan')"
          >
            <RefreshCw :size="16" />重新扫描
          </button>
        </div>
      </template>

      <!-- 可以清理 -->
      <template v-else-if="tab === '可以清理'">
        <details v-if="stale.length" class="cache-budget">
          <summary>失效登记预览 · {{ stale.length }} 条</summary>
          <p>原检出目录缺失，可能已迁移。下列登记不参与文件删除，不修剪分支。</p>
          <p v-for="r in stale" :key="r.token">{{ r.repo }} · {{ r.branch }} → {{ r.path }}</p>
        </details>
        <details v-if="helpers.length" class="cache-budget">
          <summary>未登记辅助目录 · {{ helpers.length }} 个</summary>
          <p>没有 Git 检出登记。只单列能核实的缓存或临时副本，不整目录删除。</p>
          <p v-for="path in helpers" :key="path">{{ path }}</p>
        </details>
        <AppDataReview :format="format" :disabled="!!busy || !!progress || !!data.paused" @refreshed="run('read')" />
        <StorageReview v-if="data.storage" :report="data.storage" :format="format" />
        <details v-if="budget" class="cache-budget">
          <summary>缓存预算与试算<span v-if="alerts"> · {{ alerts }} 个项目触发提醒</span></summary>
          <form @submit.prevent="saveBudget">
            <select aria-label="预算项目" :value="budget.id"
              @change="chooseBudget(data.budgets?.find(b => b.id === ($event.target as HTMLSelectElement).value))">
              <option v-for="b in data.budgets" :key="b.id" :value="b.id">
                {{ b.alert ? "已超限 · " : "" }}{{ b.repo }}{{ b.limits?.automatic ? " · 已授权" : "" }}
              </option>
            </select>
            <template v-if="budget.present">
              <p>缓存独占 {{ format(budget.bytes) }} · 磁盘可用 {{ budget.free == null ? "未知" : format(budget.free) }}</p>
              <p>预计可回收 <span v-for="(label, i) in ['24 小时', '72 小时', '7 天']" :key="label">
                {{ label }} · <b>{{ format(budget.trial[i]) }}</b>
              </span></p>
              <div>
                <label>缓存超过 <input v-model.number="cap" type="number" min="0" max="1048576" step="0.1" required /> GiB</label>
                <label>或磁盘可用低于 <input v-model.number="reserve" type="number" min="0" max="1048576" step="0.1" required /> GiB</label>
                <label>闲置满
                  <select v-model.number="hours"><option :value="24">24 小时</option><option :value="72">72 小时</option><option :value="168">7 天</option></select>
                </label>
              </div>
              <label><input v-model="automatic" type="checkbox" /> 超出预算时自动清理（不勾选则仅提醒）</label>
              <small>阈值填 0 可关闭该条件。试算与自动清理只包括 Rust、Go 和 Python 缓存。迁移目录和 npm 依赖需手动勾选。</small>
              <small v-if="!data.scheduled || data.paused">巡检未运行，恢复常用目录巡检后生效。</small>
            </template>
            <p v-else>本次扫描没有匹配到该项目的缓存。</p>
            <div>
              <button v-if="budget.present" type="submit" class="outline" :disabled="!!busy || (!cap && !reserve)">保存预算</button>
              <button v-if="budget.limits" type="button" :disabled="!!busy" @click="run('budget_remove', [budget.id])">撤销预算和授权</button>
            </div>
          </form>
        </details>
        <p v-if="eligible.some((r) => r.cache)" class="section-hint">
          手动清理 Rust 闲置单元无需等满 24 小时。清理后首次构建可能更慢。
        </p>
        <div v-if="eligible.length" class="line cleanbar">
          <label
            ><input
              type="checkbox"
              aria-label="全选可清理目录"
              :disabled="!localRows.length"
              :checked="localRows.length > 0 && localRows.every(r => checked.includes(r.token))"
              :indeterminate="
                localRows.some(r => checked.includes(r.token)) && !localRows.every(r => checked.includes(r.token))
              "
              @change="
                checkRows(localRows, ($event.target as HTMLInputElement).checked)
              "
            />全选{{ localRows.length !== eligible.length ? "（不含外部检出）" : "" }}</label
          >
          <strong>已选 {{ chosen.length }} 项 · {{ sum(chosen) }}</strong>
          <button
            class="primary"
            :disabled="!chosen.length || !!progress || data.paused || !!busy"
            @click="
              run(
                'clean',
                chosen.map((r) => r.token),
              )
            "
          >
            核对清理范围
          </button>
        </div>
        <p v-if="eligible.length" class="section-hint">
          历史产物仅删除清单中的文件，保留目录。确认后会逐项复核，跳过已变化、受保护或正在使用的目录。手动清理不会开启自动清理。
        </p>
        <template v-for="b in breakdown" :key="b.label">
          <div v-if="b.count" class="category">
            <input
              type="checkbox"
              :aria-label="'选择全部' + b.label"
              :checked="b.rows.every((r) => checked.includes(r.token))"
              :indeterminate="
                b.rows.some((r) => checked.includes(r.token)) &&
                !b.rows.every((r) => checked.includes(r.token))
              "
              @change="
                checkRows(b.rows, ($event.target as HTMLInputElement).checked)
              "
            />
            <details>
              <summary>
                <ChevronRight class="expand-group" aria-hidden="true" />
                <b>{{ b.label }}</b> · {{ b.count }} 个
                <b class="amount">{{ b.size }}</b>
              </summary>
              <article
                v-for="r in b.rows"
                :key="r.token"
                class="line candidate"
              >
                <input
                  v-model="checked"
                  type="checkbox"
                  :value="r.token"
                  :aria-label="r.path"
                />
                <strong
                  >{{ r.cache ? r.branch : short(r.path) }}<small>{{ r.path }}</small
                  ><small>{{
                    r.kind || r.external
                      ? r.reason
                      : r.branch + " → " + r.target + " · 已确认合并满 24 小时"
                  }}</small><small v-if="r.cache">{{ cacheInfo(r) }}</small>
                  <small v-if="r.artifact">仅手动清理 · {{ r.releaseFiles?.join("、") }}</small>
                  <small v-if="r.origin">关联任务 {{ r.origin.task.slice(0, 8) }} · {{ fmtTime(r.origin.ended) }} 已结束</small></strong
                >
                <b>{{ sum([r]) }}</b>
                <button type="button" @click="run('open', [r.token])">
                  打开文件夹</button
                ><button type="button" @click="run('protect', [r.path])">
                  保护此目录
                </button>
              </article>
            </details>
          </div>
        </template>
        <div class="empty-state small-empty" v-if="!eligible.length">
          <b>{{
            data.summary
              ? "现在没有符合清理规则的目录。"
              : "请先扫描常用目录。"
          }}</b>
          <p v-if="data.summary">
            可以在「查看全部目录」里核对每个目录保留的原因。
          </p>
          <button
            type="button"
            class="outline"
            @click="changeTab('全部目录')"
          >
            {{ ui.allFolders }} →
          </button>
        </div>
        <button
          v-if="pending.length"
          class="review-link"
          @click="changeTab('需要你确认')"
        >
          还有 {{ pending.length }} 个目录需要你确认，自动清理不会动它们 →
        </button>
      </template>

      <!-- 受保护：规则与常用目录 -->
      <template v-else-if="tab === '受保护'">
        <section class="settings-panel">
          <h2>保护规则</h2>
          <p class="section-hint">
            保护范围覆盖父目录和子目录。解除保护后不会立即删除，下次巡检才会重新判断。
          </p>
          <form @submit.prevent="run('protect', [path.trim()])">
            <input
              v-model="path"
              aria-label="文件夹路径"
              placeholder="输入本机文件夹的完整路径"
            /><button type="button" @click="run('pick')">
              <FolderOpen :size="16" />选择文件夹</button
            ><button class="primary" :disabled="!path.trim() || !!busy">
              添加保护
            </button>
          </form>
          <article v-for="r in data.rules" :key="r.id" class="rule-row">
            <div class="line">
              <ShieldCheck :size="18" /><strong>{{ r.path }}</strong
              ><button
                type="button"
                :disabled="!!busy"
                @click="run('release', [r.id])"
              >
                解除保护
              </button>
            </div>
          </article>
          <p v-if="!data.rules.length" class="section-hint">
            尚未添加保护目录。
          </p>
        </section>

        <section class="settings-panel folder-panel">
          <div class="line shelf">
            <h2>常用目录</h2>
            <button
              v-if="folderPick.length"
              type="button"
              class="primary"
              :disabled="!!busy"
              @click="run('protect', folderPick)"
            >
              保护所选 {{ folderPick.length }} 个目录
            </button>
          </div>
          <input
            class="filter"
            v-model="query"
            type="search"
            aria-label="搜索常用目录"
            placeholder="搜索名称或路径"
          />
          <p v-if="!folders.length" class="section-hint">
            没有其他匹配的常用目录。
          </p>
          <div v-for="f in folders" :key="f" class="line folder">
            <input
              type="checkbox"
              v-model="folderPick"
              :value="f"
              :aria-label="f"
            />
            <strong
              >{{ short(f) }}<small>{{ f }}</small></strong
            >
            <button type="button" @click="run('protect', [f])">保护</button>
          </div>
        </section>
      </template>

      <!-- 回收记录 -->
      <template v-else-if="tab === '回收记录'">
        <section class="history-panel">
          <h2>近 30 天 · 已回收 {{ recent.length }} 项</h2>
          <p class="section-hint">
            已移除文件的逻辑大小
            {{ format(recent.reduce((n, r) => n + r.bytes, 0)) }}。卷空间变化还会受其他写入影响。
          </p>
          <details v-if="data.history.some((r) => r.pending)">
            <summary>操作中断，结果待核对</summary>
            <p v-for="r in data.history.filter((r) => r.pending)" :key="r.time">
              {{ fmtTime(r.time) }} · {{ r.path }} · {{ r.reconciliation || "请核对目录和分支" }}
            </p>
          </details>
          <p v-if="!success.length" class="section-hint">
            暂无确认成功的回收。{{
              data.enabled
                ? "上次扫描的保留原因见全部目录。"
                : "自动清理已关闭，手动扫描只检查。"
            }}
          </p>
          <details
            class="batch"
            v-for="g in batches"
            :key="g.id"
          >
            <summary>
              {{ fmtTime(g.first.time) }} ·
              {{
                g.first.manual
                  ? "手动清理"
                  : g.first.task
                    ? "自动清理"
                    : "历史清理"
              }}
              · {{ g.ok.length }} 个已清理 · {{ g.fail.length }} 个跳过
              <template v-if="g.errors.length"> · {{ g.errors.length }} 个失败</template>
              <b class="amount">{{ total(g.ok) }}</b>
            </summary>
            <p v-for="line in g.volumes" :key="line">{{ line }}</p>
            <p v-for="r in g.errors" :key="r.path">{{ r.path }} · 失败 · {{ r.reason }} · {{ r.reconciliation }}</p>
            <p v-for="r in g.fail" :key="r.path">
              {{ r.path }} · 跳过 · {{ r.reason }}
            </p>
            <article v-for="(r, i) in g.ok" :key="i">
              <strong>{{ r.path }}</strong>
              <p>
                {{ new Date(r.time * 1000).toLocaleString() }} · {{ r.repo }}
                <template v-if="r.target"> · 已合入 {{ r.target }}</template>
                <template v-if="r.retried"> · 自动复核后清理</template>
              </p>
              <p v-if="r.pathAfter != null">
                目录 {{ r.pathAfter ? "保留" : "已移除" }}
                <template v-if="r.registeredBefore"> · Git 登记{{ r.registeredAfter === false ? "已移除" : "待核对" }}</template>
              </p>
              <p v-if="r.kind">{{ r.kind }} · {{ r.branchReason }}</p>
              <p v-else>
                {{
                  r.pending
                    ? "操作中断或尚未核实，请检查目录与分支"
                    : r.branchDeleted
                      ? "已删除本地分支"
                      : "已保留本地分支"
                }}
                {{ r.branch }} {{ r.branchReason }}
              </p>
              <p>
                逻辑大小 {{ format(r.bytes) }} ·
                <template v-if="r.estimate != null">预计释放 {{ format(r.estimate) }} · </template>
                卷可用空间变化
                {{
                  r.freed == null
                    ? "未测量"
                    : (r.freed < 0 ? "−" : "+") + format(Math.abs(r.freed))
                }}
              </p>
            </article>
          </details>
        </section>
      </template>

      <!-- 全部目录：次级浏览视图 -->
      <template v-else>
        <details v-if="data.notes?.length" class="log scan-log">
          <summary>扫描详情和跳过原因</summary>
          <p v-for="(n, i) in data.notes" :key="i">
            {{ n.startsWith("@") ? fmtTime(Number(n.slice(1))) : n }}
          </p>
        </details>
        <div v-if="!groups.length && !busy" class="empty-state small-empty">
          <b>还没有目录记录。</b>
          <p>点击「重新扫描」核对最新状态。</p>
        </div>
        <section v-for="g in groups" :key="g.repo" class="all-project">
          <div class="line project">
            <h2>
              {{ short(g.repo) }} · {{ g.rows.length }} 项
              <small>{{ g.repo }}</small>
            </h2>
          </div>
          <div v-for="[key, rows] in g.sections" :key="key" class="all-section">
            <div class="line reason">
              <strong>{{ key }} · {{ rows.length }} 项</strong>
            </div>
            <article v-for="r in rows" :key="r.token" class="all-row" :data-checkout="r.path" tabindex="-1">
              <div class="line">
                <strong
                  >{{ r.branch
                  }}<template v-if="!r.registration && !r.kind">
                    → {{ r.target }}</template
                  ></strong
                ><strong class="tree-size">{{
                  r.size?.partial ? "至少 " : ""
                }}{{
                  r.size || r.facts
                    ? format(r.size?.bytes ?? r.facts!.bytes)
                    : "大小未统计"
                }}</strong
                ><span class="status-pill">{{ status(r) }}</span
                ><span v-if="r.kind">{{ r.kind }}</span>
              </div>
              <p>
                {{ r.path
                }}<template v-if="r.head"> · {{ r.head.slice(0, 8) }}</template>
              </p>
              <p v-if="r.cache">{{ cacheInfo(r) }}</p>
              <p v-if="r.merge">
                {{ r.merge
                }}<template v-if="r.modified">
                  · 本地状态 {{ r.modified }} 项变化</template
                ><template v-if="r.ignored">
                  · {{ r.ignored }} 个忽略项</template
                >
              </p>
              <p v-if="r.facts">
                全目录 {{ r.facts.files }} 个文件{{
                  r.facts.types.length ? " · " : ""
                }}
                {{
                  r.facts.types.map(([ext, n]) => ext + " × " + n).join("　")
                }}
              </p>
              <p v-else-if="r.registration">
                {{
                  r.reason === "不在授权目录内"
                    ? "如需检查，可把所在目录加入常用目录。"
                    : r.reason === "失效登记"
                      ? "可能已移动或手动移除。未清理 Git 记录。"
                      : "已保留，不执行自动删除。"
                }}
              </p>
              <p v-else>文件状态未核实，目录大小单独统计。</p>
              <p v-if="r.facts?.local">
                未跟踪（含忽略文件） {{ r.facts.local }} 个 ·
                {{ format(r.facts.localBytes) }} ·
                {{
                  Object.entries(r.facts.localTypes)
                    .slice(0, 12)
                    .map(([ext, n]) => ext + " × " + n)
                    .join("　")
                }}
              </p>
              <p v-if="r.reviewPaths?.length">
                请核对 · {{ r.reviewPaths.join("、") }}
              </p>
              <p v-if="r.outputs?.length">
                可单独清理的构建产物 · {{ r.outputs.join("、") }}
              </p>
              <div v-if="!r.registration" class="line actions">
                <button
                  v-if="
                    r.outputs?.length && !r.protected && !r.held && !r.active
                  "
                  type="button"
                  @click="run('outputs', [r.token])"
                >
                  仅清理构建产物
                </button>
                <button
                  type="button"
                  @click="run('open', [r.token])"
                >
                  打开文件夹
                </button>
                <button
                  v-if="!r.protected"
                  type="button"
                  @click="run('protect', [r.path])"
                >
                  保护此目录
                </button>
                <button
                  v-if="r.pending"
                  type="button"
                  @click="run('hold', [r.token])"
                >
                  本次先保留
                </button>
                <button
                  v-if="r.pending && !r.protected && !r.held"
                  type="button"
                  class="danger"
                  @click="run('remove', [r.token])"
                >
                  {{ r.kind ? "永久删除目录…" : "永久删除…" }}
                </button>
                <button
                  v-if="r.pending"
                  type="button"
                  class="text-link"
                  @click="changeTab('需要你确认')"
                >
                  去确认 →
                </button>
              </div>
              <section
                v-if="answers[r.token]"
                class="ai-advice compact"
                aria-label="AI 参考"
              >
                <div class="ai-head">
                  <div>
                    <b>AI 参考</b>
                    <span class="ai-pill">仅为建议</span>
                  </div>
                  <span class="ai-model">{{ answers[r.token].model }}</span>
                </div>
                <div class="ai-fields">
                  <p><b>可能用途</b>{{ answers[r.token].answer.decision }}</p>
                  <p><b>依据</b>{{ answers[r.token].answer.evidence }}</p>
                  <p><b>风险与未知</b>{{ answers[r.token].answer.limits }}</p>
                  <p><b>建议下一步</b>{{ answers[r.token].answer.next }}</p>
                </div>
              </section>
            </article>
          </div>
        </section>
      </template>
    </fieldset>

    <dialog
      v-if="confirmation"
      ref="confirmDialog"
      class="confirm-dialog"
      aria-labelledby="confirm-dialog-title"
      aria-describedby="confirm-impact"
      @cancel.prevent="cancelConfirmation"
      @click.self="cancelConfirmation"
    >
      <div class="confirm-panel">
        <header class="confirm-head">
          <h2 id="confirm-dialog-title">{{ expiredIntent ? "重新核对清理范围" : confirmation.title }}</h2>
          <p class="confirm-sub" id="confirm-impact">
            删除范围 · {{ confirmation.lose }}。{{ confirmation.recovery }}
          </p>
        </header>
        <div class="confirm-body">
          <div v-if="confirmation.action !== 'clean'" class="confirm-warning">
            <strong>确认前请看</strong>
            <span>{{ confirmation.warning }}</span>
          </div>
          <ul class="confirm-list">
            <li
              v-for="(item, i) in confirmation.items"
              :key="item.path + i"
              class="confirm-item"
            >
              <div class="confirm-item-head">
                <strong>{{ short(item.path) }}</strong>
                <span v-if="item.external" class="confirm-kind">外部检出 · 保留分支</span>
                <span v-if="item.kind" class="confirm-kind">{{
                  item.kind
                }}</span>
              </div>
              <p v-if="item.branch" class="confirm-item-branch">
                {{ item.branch
                }}<template v-if="item.target && !item.kind">
                  → {{ item.target }}</template
                >
              </p>
              <p class="confirm-item-path">{{ item.path }}</p>
              <div class="confirm-item-facts">
                <span v-if="item.estimate != null">预计释放 {{ format(item.estimate) }}</span>
                <span v-else-if="item.bytes != null"
                  >目录大小 {{ format(item.bytes) }}</span
                >
                <span v-if="item.files != null">{{ item.files }} 个文件</span>
                <span v-if="item.local"
                  >{{ item.local }} 个未跟踪或忽略文件 ·
                  {{ format(item.localBytes || 0) }}</span
                >
                <span v-if="item.modified"
                  >{{ item.modified }} 项本地变化</span
                >
                <span v-if="item.ignored">{{ item.ignored }} 个忽略项</span>
              </div>
              <p v-if="item.retention" class="confirm-merge">{{ item.retention }}</p>
              <p v-if="item.merge" class="confirm-merge">{{ item.merge }}</p>
              <p v-if="item.outputs?.length" class="confirm-outputs">
                仅处理：{{ item.outputs.join("、") }}
              </p>
            </li>
          </ul>
          <p
            v-if="confirmation.count > 1 || confirmation.action === 'outputs'"
            class="confirm-total"
          >
            共 {{ confirmation.count }} 项<template
              v-if="confirmation.action !== 'outputs'"
            >
              · 合计 {{ format(confirmation.totalBytes) }}</template
            >
          </p>
          <p v-if="confirmation.action === 'clean'" class="confirm-total">
            预计释放 · {{ volumeEstimates(confirmation.items) }}
          </p>
          <div class="confirm-outcomes">
            <div>
              <b>将删除</b>
              <p>{{ confirmation.lose }}</p>
            </div>
            <div>
              <b>将保留</b>
              <ul>
                <li v-for="k in confirmation.keep" :key="k">{{ k }}</li>
              </ul>
            </div>
            <div>
              <b>可以恢复吗？</b>
              <p>{{ confirmation.recovery }}</p>
            </div>
          </div>
          <details class="confirm-more">
            <summary>查看完整核对文本</summary>
            <pre>{{ confirmation.message }}</pre>
          </details>
        </div>
        <footer class="confirm-footer">
          <Feedback v-if="confirmError" class="confirm-error" urgent
            :tone="expiredIntent ? 'warning' : 'error'"
            :title="expiredIntent ? '确认已过期，本次未执行' : '请核对操作结果'"
            :detail="confirmError" />
          <span v-else class="confirm-expiry">
            预览有效期约 {{ Math.max(1, Math.floor(confirmation.expiresInSeconds / 60)) }} 分钟。取消不会改动文件。
          </span>
          <div class="confirm-actions">
            <button
              ref="cancelConfirmButton"
              type="button"
              class="outline"
              :disabled="confirmBusy"
              @click="cancelConfirmation"
            >
              {{ confirmError ? "关闭" : "取消" }}
            </button>
            <button
              v-if="!confirmError"
              type="button"
              class="danger-solid"
              :disabled="confirmBusy"
              @click="commitConfirmation"
            >
              {{
                confirmBusy ? ui.processing : confirmation.confirmLabel
              }}
            </button>
            <button v-else type="button" class="primary" :disabled="confirmBusy"
              @click="expiredIntent ? renewPreview() : inspectRecords()">
              {{ confirmBusy ? "正在核对…" : expiredIntent ? "重新核对" : "核对记录" }}
            </button>
          </div>
        </footer>
      </div>
    </dialog>
  </main>
</template>

<style scoped>
.all-row:focus { outline: 2px solid var(--wu-accent); outline-offset: -2px; }
.trees {
  --ink: var(--wu-ink);
  --muted: #6f667f;
  --line: #e7e2ef;
  --purple: var(--wu-accent);
  --amber: #8a5209;
  --amber-line: #efd2aa;
  --red: #b33a32;
  margin: 0;
  max-width: none;
  width: 100%;
  height: 100vh;
  overflow: auto;
  box-sizing: border-box;
  padding: 27px clamp(22px, 3.25vw, 46px) 64px;
  background:
    radial-gradient(1050px 500px at 100% -10%, #eee9fa 0%, rgba(238, 233, 250, 0) 62%),
    #f7f5fb;
  color: var(--ink);
  font: 14px/1.55 "Microsoft YaHei", "Segoe UI", sans-serif;
  -webkit-font-smoothing: antialiased;
}
.trees * {
  box-sizing: border-box;
}
.trees > *:not(.notice-toast) {
  width: 100%;
  max-width: 1260px;
  margin-left: auto;
  margin-right: auto;
}
.panel-body {
  min-width: 0;
  margin: 0;
  padding: 0;
  border: 0;
}
:is(button, input, select) {
  font: inherit;
}
button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-height: 34px;
  padding: 6px 12px;
  border: 0;
  border-radius: 9px;
  background: transparent;
  color: inherit;
  font-weight: 600;
  line-height: 1.35;
  white-space: nowrap;
  cursor: pointer;
}
button:hover {
  background: #f1ecfb;
}
button:disabled {
  opacity: 0.48;
  cursor: default;
}
:is(button, input, select, summary):focus-visible {
  outline: 3px solid #855bdb;
  outline-offset: 2px;
}
.trees small {
  display: inline;
  margin: 0;
  padding: 0;
  color: inherit;
  font-size: 12px;
  font-weight: 400;
}
.trees strong {
  display: inline;
  font-size: inherit;
  font-variant-numeric: tabular-nums;
}
.trees p {
  margin: 0;
}
.trees .primary {
  border: 1px solid var(--purple);
  background: var(--purple);
  color: #fff;
  box-shadow: 0 4px 12px rgba(97, 66, 184, 0.16);
}
.trees .primary:enabled:hover {
  background: #4c3298;
  border-color: #4c3298;
}
.trees .outline {
  border: 1px solid #d9d2e6;
  background: #fff;
  color: #3a304f;
}
.trees .outline:hover {
  background: #f8f4ff;
  border-color: #c9badd;
}
.trees .outline.small {
  min-height: 32px;
  padding: 5px 10px;
  font-size: 12.5px;
}
.trees .danger {
  color: var(--red);
}
.trees button.danger:hover {
  background: #fdf0ee;
}
.trees .text-link {
  margin-left: auto;
  min-height: 0;
  padding: 0;
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: #6042a6;
  font-size: 12.5px;
  font-weight: 650;
  white-space: nowrap;
}
.trees .text-link:hover {
  background: transparent;
  text-decoration: underline;
}
.trees .danger-sep {
  margin-left: auto;
  padding-left: 13px;
  border-left: 1px solid #ded8e8;
}

/* Header */
.page-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 16px;
}
.head-copy {
  min-width: 0;
}
.page-head h1 {
  margin: 0;
  font-size: 29px;
  font-weight: 760;
  line-height: 1.3;
  letter-spacing: -0.025em;
}
.scan-meta {
  margin: 4px 0 0;
  color: var(--muted);
  font-size: 13px;
  line-height: 1.55;
}
.head-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex: none;
}
.busy-chip {
  color: #5f4a8e;
  font-size: 12px;
  white-space: nowrap;
}
.head-actions .outline {
  min-height: 38px;
  padding: 6px 14px;
}

/* Stable overview */
.overview {
  display: grid;
  grid-template-columns: 1.1fr 1fr 1.15fr;
  gap: 1px;
  margin-bottom: 12px;
  padding: 0;
  border: 1px solid var(--line);
  border-radius: 12px;
  background: var(--line);
  overflow: hidden;
}
.overview-card {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  justify-content: flex-start;
  gap: 0;
  min-height: 0;
  padding: 14px 16px;
  border: none;
  border-radius: 0;
  background: #fff;
  color: var(--ink);
  text-align: left;
  white-space: normal;
  line-height: 1.4;
  font-weight: 400;
  box-shadow: none;
}
.overview-card.attention { background: #fff6e8; }
.overview-card.attention.quiet { background: #fcfbfd; }
button.overview-card:enabled:hover { background: #f5f0ff; }
button.overview-card.attention:not(.quiet):enabled:hover { background: #ffeed4; }
.overview-label {
  color: #695e79;
  font-size: 12.5px;
  font-weight: 600;
}
.overview-card.attention .overview-label {
  color: #8b5a1a;
}
.trees .overview-main {
  display: block;
  margin-top: 3px;
  color: var(--ink);
  font-size: 20px;
  font-weight: 700;
  line-height: 1.3;
  letter-spacing: -0.02em;
}
.overview-card.attention .overview-main {
  color: #743f04;
}
.overview-card.attention.quiet .overview-main {
  color: #3c344a;
  font-size: 22px;
}
.overview-note {
  display: block;
  margin-top: 2px;
  color: #665c78;
  font-size: 12px;
  line-height: 1.55;
}
.mode-card {
  cursor: default;
}
.mode-card:hover {
  background: #fff;
  border-color: var(--line);
}
.overview-link {
  margin-top: auto;
  padding: 0;
  min-height: 0;
  color: #5d459c;
  font-size: 12px;
}
.overview-link:hover {
  background: transparent;
  text-decoration: underline;
}
.submetrics {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 20px;
  margin-bottom: 6px;
  color: #6e6383;
  font-size: 12px;
}
.page-note {
  margin-bottom: 8px;
  color: #766d85;
  font-size: 12.5px;
}

/* Scan progress */
.scan-box {
  display: flex;
  flex-direction: column;
  gap: 5px;
  margin-bottom: 12px;
  padding: 11px 14px;
  border: 1px solid #dfd6f1;
  border-radius: 10px;
  background: #f5f1fd;
  color: #564275;
  font-size: 12.5px;
}
.scan-box progress {
  display: block;
  width: 100%;
  height: 8px;
  accent-color: var(--purple);
}

/* Tabs */
.tabs {
  position: sticky;
  top: 0;
  z-index: 20;
  display: flex;
  align-items: stretch;
  gap: 18px;
  margin: 5px 0 15px;
  padding: 8px 0 0;
  border-bottom: 1px solid #ded8e9;
  background: #f7f5fb;
}
.tablist {
  display: flex;
  flex: 1;
  flex-wrap: wrap;
  gap: 26px;
}
.tab-btn {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-height: 0;
  padding: 5px 2px 11px;
  border-radius: 0;
  border-bottom: 3px solid transparent;
  background: none;
  color: #6b637b;
  font-size: 14.5px;
  font-weight: 650;
  white-space: nowrap;
}
.tab-btn:hover {
  background: none;
  color: #4d3985;
}
.tab-btn[aria-pressed="true"] {
  border-bottom-color: var(--purple);
  color: var(--purple);
  font-weight: 720;
}
.tab-count {
  display: inline-grid;
  place-items: center;
  min-width: 21px;
  height: 20px;
  padding: 0 6px;
  border-radius: 99px;
  background: #e9e2f6;
  color: #5b418e;
  font-size: 13px;
  font-weight: 700;
}
.view-all {
  flex: none;
  align-self: flex-start;
  gap: 4px;
  min-height: 0;
  margin-left: auto;
  padding: 5px 0 11px;
  border-radius: 4px;
  background: transparent;
  color: #6e5c8f;
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
}
.view-all:hover {
  background: transparent;
  color: var(--purple);
}
.view-all span {
  color: #625475;
  font-weight: 500;
}
.view-banner {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 8px;
  margin-bottom: 12px;
  padding: 9px 13px;
  border: 1px solid #e1d8f3;
  border-radius: 10px;
  background: #f4f0fc;
  color: #625278;
  font-size: 12.5px;
}
.view-banner b {
  color: #443266;
  font-size: 13px;
}

/* Feedback */
.error-banner { margin-bottom: 12px; }
.log {
  margin-bottom: 12px;
  padding: 10px 13px;
  border: 1px solid var(--line);
  border-radius: 10px;
  background: #fff;
  color: #62586f;
  font-size: 12.5px;
}
.log summary,
.evidence summary,
.model-picker summary {
  cursor: pointer;
  font-weight: 650;
}
.log p {
  margin-top: 7px;
  word-break: break-word;
  line-height: 1.6;
}
/* Shared AI result */
.ai-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
}
.ai-head > div {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 7px;
}
.ai-head b {
  color: #493679;
  font-size: 13.5px;
}
.ai-pill {
  display: inline-flex;
  align-items: center;
  height: 21px;
  padding: 0 8px;
  border-radius: 99px;
  background: #e8def8;
  color: #60448f;
  font-size: 10.5px;
  font-weight: 700;
}
.ai-model {
  color: #76678f;
  font-size: 11.5px;
  line-height: 1.5;
  text-align: right;
}
.ai-fields {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 7px 18px;
  margin: 7px 0 5px;
}
.ai-fields p {
  color: #463b5e;
  font-size: 13px;
  line-height: 1.62;
  word-break: break-word;
}
.ai-fields b {
  display: block;
  margin: 4px 0 0;
  color: #72658a;
  font-size: 11.5px;
  font-weight: 700;
}
.ai-fields p:first-child b {
  margin-top: 0;
}

/* Model picker */
.model-picker {
  margin-bottom: 13px;
  padding: 8px 13px;
  border: 1px solid var(--line);
  border-radius: 11px;
  background: #fcfbfd;
  color: #665b78;
  font-size: 12.5px;
}
.model-picker summary {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  color: #6c617e;
  line-height: 1.55;
}
.model-picker summary b {
  color: #45336a;
  font-size: 12.5px;
}
.model-picker .model-status {
  margin-left: auto;
  color: #77608f;
  font-size: 11.5px;
}
.model-controls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
  padding-top: 8px;
  border-top: 1px solid #ede8f4;
}
.model-controls select {
  min-height: 34px;
  max-width: min(100%, 380px);
  padding: 5px 10px;
  border: 1px solid #d9d2e6;
  border-radius: 8px;
  background: #fff;
  color: var(--ink);
}
.model-controls > span {
  flex: 1 1 260px;
  color: #776e86;
  font-size: 12px;
  line-height: 1.55;
}

/* Batch AI reference */
.batch-advice {
  margin-bottom: 13px;
  padding: 13px 16px 11px;
  border: 1px solid #e2d9f2;
  border-radius: 14px;
  background: linear-gradient(135deg, #f8f4ff, #f3eefb);
  overflow: visible;
}
.batch-advice > small {
  display: block;
  color: #7d7290;
  font-size: 11.5px;
}

/* Workbench */
.workbench {
  display: grid;
  grid-template-columns: clamp(270px, 30%, 340px) minmax(0, 1fr);
  align-items: start;
  gap: 20px;
  padding-bottom: 36px;
}
.queue {
  display: flex;
  flex-direction: column;
  min-width: 0;
  margin: 0;
  padding: 0;
  border: 0;
  border-radius: 0;
  background: transparent;
  overflow: visible;
}
.queue-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  min-height: 26px;
  margin: 1px 2px 6px;
  color: #5f556f;
  font-size: 12px;
}
.queue-head > div {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
}
.queue-head b {
  color: #40364f;
  font-size: 12.5px;
}
.queue-head span {
  color: #80748f;
  font-size: 11.5px;
  white-space: nowrap;
}
.group-label {
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 6px 1px 7px;
  color: var(--amber);
  font-size: 12px;
  font-weight: 700;
  line-height: 1.5;
}
.group-label::before {
  content: "";
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: #d18a32;
}
.group-label > span:first-child {
  min-width: 0;
  overflow-wrap: anywhere;
}
.queue-item {
  position: relative;
  display: flex;
  align-items: flex-start;
  gap: 8px;
  min-width: 0;
  margin-bottom: 9px;
  padding: 12px 13px 12px 9px;
  border: 1px solid var(--line);
  border-radius: 13px;
  background: #fff;
  transition: border-color 0.15s ease, box-shadow 0.15s ease;
}
.queue-item:hover {
  border-color: #d0c2e5;
}
.queue-item.active {
  border-color: var(--purple);
  box-shadow: 0 0 0 2px rgba(97, 66, 184, 0.08), 0 9px 22px rgba(52, 36, 93, 0.07);
}
.queue-item.active::before {
  content: "";
  position: absolute;
  top: 14px;
  bottom: 14px;
  left: -1px;
  width: 4px;
  border-radius: 0 4px 4px 0;
  background: var(--purple);
}
.item-check {
  display: flex;
  flex: none;
  align-items: flex-start;
  margin: 3px 0 0 0;
  padding: 0;
  cursor: pointer;
}
.item-check input {
  width: 16px;
  height: 16px;
  margin: 0;
  accent-color: var(--purple);
  cursor: pointer;
}
.item-open {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: flex-start;
  gap: 0;
  min-width: 0;
  min-height: 0;
  padding: 0;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: inherit;
  font-weight: 400;
  text-align: left;
  white-space: normal;
}
.item-open:hover {
  background: transparent;
}
.item-title-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 4px 8px;
  width: 100%;
}
.item-title-row strong {
  min-width: 0;
  overflow: hidden;
  color: #282034;
  font-size: 16px;
  font-weight: 730;
  line-height: 1.45;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.status-pill {
  display: inline-flex;
  flex: none;
  align-items: center;
  height: 22px;
  padding: 0 8px;
  border-radius: 99px;
  background: #fff0d9;
  color: #8a5209;
  font-size: 11px;
  font-weight: 700;
  line-height: 1;
  white-space: nowrap;
}
.item-title-row .status-pill {
  margin-left: auto;
}
.item-branch {
  display: block;
  max-width: 100%;
  margin-top: 3px;
  overflow: hidden;
  color: #514661;
  font: 12.5px/1.5 "Segoe UI", "Microsoft YaHei", sans-serif;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.item-meta {
  display: block;
  max-width: 100%;
  margin-top: 4px;
  color: #7c718a;
  font-size: 11.5px;
  line-height: 1.55;
}

.selection-bar {
  position: sticky;
  bottom: 14px;
  z-index: 8;
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-top: 10px;
  padding: 11px 12px;
  border: 1px solid #d7c9ee;
  border-radius: 14px;
  background: #fff;
  box-shadow: 0 12px 30px rgba(42, 28, 78, 0.17);
}
.selection-copy {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  color: #6f647f;
  font-size: 12px;
}
.selection-copy b {
  color: #382d4d;
  font-size: 13px;
}
.selection-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
}
.selection-actions > button {
  min-height: 32px;
  padding: 5px 9px;
  font-size: 12px;
}
.selection-actions .danger {
  padding-right: 2px;
  padding-left: 2px;
  font-size: 12px;
}
.selection-actions .danger-sep {
  padding-left: 8px;
}

/* Detail */
.detail {
  min-width: 0;
  margin: 0;
  padding: 21px 24px 17px;
  border: 1px solid var(--line);
  border-radius: 18px;
  background: #fff;
  box-shadow: 0 14px 36px rgba(52, 36, 93, 0.055);
  overflow: visible;
}
.detail-head {
  display: flex;
  align-items: flex-start;
  gap: 10px;
}
.detail-title {
  flex: 1;
  min-width: 0;
}
.detail-title h2 {
  margin: 0;
  color: #282034;
  font-size: 23px;
  font-weight: 760;
  line-height: 1.35;
  letter-spacing: -0.02em;
  overflow-wrap: anywhere;
}
.detail-title p {
  margin-top: 2px;
  color: #746b82;
  font-size: 13px;
  line-height: 1.5;
  overflow-wrap: anywhere;
}
.detail-head > .status-pill {
  margin-top: 4px;
}
.detail-open {
  flex: none;
  margin-left: auto;
}
.pathline {
  margin-top: 11px;
  padding: 8px 11px;
  border-radius: 8px;
  background: #f8f6fb;
  color: #655d75;
  font: 12px/1.55 "Cascadia Code", Consolas, "Microsoft YaHei", monospace;
  overflow-wrap: anywhere;
  word-break: break-word;
}
.why {
  margin-top: 16px;
}
.why .eyebrow {
  margin: 0;
  color: #756b87;
  font-size: 12px;
  font-weight: 700;
  letter-spacing: 0.04em;
}
.why h3 {
  margin: 5px 0 0;
  color: #282034;
  font-size: 21px;
  font-weight: 750;
  line-height: 1.48;
  letter-spacing: -0.02em;
}
.fact-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
  gap: 9px;
  margin-top: 12px;
}
.fact {
  min-width: 0;
  padding: 8px 11px;
  border: 1px solid #ede8f4;
  border-radius: 10px;
  background: #fbf9fd;
}
.fact small {
  display: block;
  color: #81778f;
  font-size: 11px;
  font-weight: 600;
}
.fact strong {
  display: block;
  margin-top: 2px;
  color: #372f48;
  font-size: 13.5px;
  font-weight: 700;
  line-height: 1.45;
  overflow-wrap: anywhere;
}
.support-line {
  margin-top: 7px;
  color: #776e86;
  font-size: 12px;
  line-height: 1.55;
}
.evidence {
  margin-top: 11px;
  padding: 0 12px;
  border: 1px solid var(--line);
  border-radius: 10px;
  background: #fcfbfd;
  color: #655c76;
  font-size: 12px;
}
.evidence summary {
  padding: 8px 0;
  color: #5e4a86;
  font-size: 12.5px;
  line-height: 1.5;
}
.evidence-grid {
  display: grid;
  grid-template-columns: 124px minmax(0, 1fr);
  gap: 5px 10px;
  margin: 0 0 10px;
}
.evidence-grid dt {
  color: #80748f;
}
.evidence-grid dd {
  margin: 0;
  color: #54495f;
  overflow-wrap: anywhere;
  word-break: break-word;
}
.evidence-note {
  margin: 0 0 10px;
  color: #655c76;
  line-height: 1.6;
}
.ai-advice {
  margin-top: 13px;
  padding: 12px 15px 11px;
  border: 1px solid #e2d9f2;
  border-radius: 14px;
  background: linear-gradient(135deg, #f8f4ff, #f3eefb);
  overflow: visible;
}
.ai-advice > small {
  display: block;
  color: #7d7290;
  font-size: 11.5px;
  line-height: 1.55;
}
.ai-hint,
.ai-wait {
  margin: 7px 0 4px;
  color: #5d5172;
  font-size: 12.5px;
  line-height: 1.6;
}
.ai-wait {
  color: #6042a6;
  font-weight: 600;
}
.trees .ask-action {
  margin-top: 4px;
  font-size: 12.5px;
}
.outcome-preview {
  margin-top: 12px;
  padding: 10px 13px 11px;
  border: 1px solid #ebe5f2;
  border-radius: 12px;
  background: #fcfbfd;
}
.preview-label {
  margin: 0 0 6px;
  color: #7c718e;
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.04em;
}
.preview-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 12px;
}
.preview-grid > div {
  min-width: 0;
  padding-left: 9px;
  border-left: 3px solid #d8cce9;
}
.preview-grid > div.preview-danger {
  border-left-color: #e0a6a0;
}
.preview-grid b {
  display: block;
  color: #372f48;
  font-size: 12px;
  font-weight: 750;
}
.preview-grid span {
  display: block;
  margin-top: 2px;
  color: #766c87;
  font-size: 11.5px;
  line-height: 1.55;
}
.detail-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 14px;
  padding-top: 13px;
  border-top: 1px solid #ece7f3;
}
.detail-actions > button {
  min-height: 38px;
  padding: 7px 14px;
  font-size: 13px;
}
.detail-actions .danger {
  padding-right: 2px;
  padding-left: 2px;
}
.action-hint {
  margin-top: 7px;
  color: #776e86;
  font-size: 12px;
  line-height: 1.55;
}

/* Empty state */
.empty-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 34px 24px;
  border: 1px solid var(--line);
  border-radius: 16px;
  background: #fff;
  text-align: center;
}
.empty-state b {
  color: #342b46;
  font-size: 17px;
}
.empty-state p {
  max-width: 560px;
  color: #6e657f;
  font-size: 13px;
  line-height: 1.65;
}
.empty-state .outline {
  margin-top: 5px;
}
.small-empty {
  margin-bottom: 14px;
  padding: 24px 20px;
}

/* Can-clean view */
.line {
  display: flex;
  align-items: center;
  gap: 9px;
}
.cleanbar {
  position: sticky;
  top: 57px;
  z-index: 6;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  margin-bottom: 10px;
  padding: 11px 14px;
  border: 1px solid #ddd2ef;
  border-radius: 12px;
  background: #f3effb;
}
.cleanbar label {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  color: #46385f;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
}
.cleanbar label input {
  width: 16px;
  height: 16px;
  accent-color: var(--purple);
}
.cleanbar strong {
  color: #3b3052;
  font-size: 13px;
  font-weight: 700;
}
.cleanbar > button {
  margin-left: auto;
  min-height: 36px;
  padding: 6px 15px;
}
.cleanbar + .section-hint { padding-inline: 12px; }
.section-hint {
  margin: 0 0 12px;
  color: #625972;
  font-size: 12.5px;
  line-height: 1.65;
}
.cache-budget {
  border-bottom: 1px solid var(--line);
  padding: 10px 0;
  font-size: 13px;
}
.cache-budget summary { cursor: pointer; font-weight: 600; }
.cache-budget summary span { color: var(--amber); }
.cache-budget form { display: grid; gap: 12px; padding: 14px 0 6px; }
.cache-budget form > div, .cache-budget p { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; margin: 0; }
.cache-budget small { color: var(--muted); }
.cache-budget select, .cache-budget input[type="number"] {
  max-width: 100%; min-width: 0; border: 1px solid var(--line); border-radius: 6px;
  padding: 6px; font: inherit; color: inherit; background: transparent;
}
.cache-budget input[type="number"] { width: 76px; }
.cache-budget input[type="checkbox"] { accent-color: var(--purple); }
.category {
  display: flex;
  align-items: flex-start;
  gap: 11px;
  margin-bottom: 10px;
  padding: 0 14px;
  border: 1px solid var(--line);
  border-radius: 12px;
  background: #fff;
}
.category > input {
  flex: none;
  margin-top: 21px;
  width: 16px;
  height: 16px;
  accent-color: var(--purple);
}
.category details {
  flex: 1;
  min-width: 0;
}
.category summary {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 7px;
  padding: 15px 0;
  color: #372f48;
  font-size: 14px;
  font-weight: 600;
  cursor: pointer;
}
.category summary .amount {
  margin-left: auto;
  color: #4d4263;
  font-weight: 700;
}
.candidate {
  flex-wrap: wrap;
  padding: 12px 0;
  border-top: 1px solid #efebf5;
  gap: 9px;
}
.candidate > input {
  flex: none;
  width: 16px;
  height: 16px;
  accent-color: var(--purple);
}
.candidate > strong {
  flex: 1;
  min-width: 170px;
  color: #3d344e;
  font-size: 13px;
  font-weight: 650;
  line-height: 1.5;
}
.candidate > strong small {
  display: block;
  margin-top: 1px;
  color: #7d728c;
  font-size: 11.5px;
  font-weight: 400;
  overflow-wrap: anywhere;
}
.candidate > b {
  color: #4b4261;
  font-size: 12.5px;
  white-space: nowrap;
}
.candidate button {
  min-height: 30px;
  padding: 4px 8px;
  color: #6042a6;
  font-size: 12px;
}
.review-link {
  display: block;
  width: 100%;
  margin-top: 14px;
  padding: 11px 14px;
  border: 1px solid #ead8bd;
  border-radius: 10px;
  background: #fff9ef;
  color: #7d4b09;
  font-size: 12.5px;
  text-align: left;
  white-space: normal;
}
.review-link:hover {
  background: #fff4e1;
}

/* Protection and history */
.settings-panel,
.history-panel {
  margin: 0 0 14px;
  padding: 19px 22px;
  border: 1px solid var(--line);
  border-radius: 16px;
  background: #fff;
  overflow: visible;
}
.settings-panel h2,
.history-panel h2 {
  margin: 0 0 6px;
  color: #312940;
  font-size: 18px;
  line-height: 1.4;
}
.settings-panel form {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin: 12px 0 13px;
}
.settings-panel form input {
  flex: 1 1 250px;
  min-width: 0;
}
.rule-row {
  padding: 11px 0;
  border-top: 1px solid #efebf5;
}
.rule-row .line {
  align-items: flex-start;
  flex-wrap: wrap;
}
.rule-row svg {
  flex: none;
  margin-top: 3px;
  color: #6647ac;
}
.rule-row strong {
  flex: 1;
  min-width: 180px;
  color: #413650;
  font-size: 13px;
  font-weight: 600;
  line-height: 1.6;
  overflow-wrap: anywhere;
}
.rule-row button {
  min-height: 30px;
  padding: 4px 8px;
  color: #6042a6;
  font-size: 12px;
}
.folder-panel .shelf {
  justify-content: space-between;
  margin-bottom: 10px;
}
.folder-panel .shelf h2 {
  margin: 0;
}
.filter {
  width: 100%;
  margin-bottom: 10px;
}
.folder {
  flex-wrap: wrap;
  padding: 10px 0;
  border-top: 1px solid #efebf5;
  margin: 0;
}
.folder > input {
  flex: none;
  width: 16px;
  height: 16px;
  accent-color: var(--purple);
}
.folder > strong {
  flex: 1;
  min-width: 160px;
  color: #3d344e;
  font-size: 13px;
  font-weight: 650;
  line-height: 1.5;
}
.folder > strong small {
  display: block;
  margin-top: 1px;
  color: #7d728c;
  font-size: 11.5px;
  font-weight: 400;
  overflow-wrap: anywhere;
}
.folder button {
  min-height: 30px;
  padding: 4px 8px;
  color: #6042a6;
  font-size: 12px;
}
.history-panel details {
  padding: 8px 0;
  border-top: 1px solid #efebf5;
}
.history-panel summary {
  padding: 5px 0;
  color: #3c334e;
  font-size: 13.5px;
  line-height: 1.6;
  cursor: pointer;
}
.history-panel .amount {
  margin-left: 10px;
  color: #5b4b7d;
  font-weight: 650;
}
.history-panel details p {
  margin-top: 5px;
  color: #6d627d;
  font-size: 12.5px;
  line-height: 1.6;
  overflow-wrap: anywhere;
}
.history-panel article {
  padding: 11px 0 4px;
  border-top: 1px dashed #ebe5f3;
}
.history-panel article > strong {
  display: block;
  color: #463b58;
  font-size: 13px;
  font-weight: 650;
  line-height: 1.55;
  overflow-wrap: anywhere;
}
.history-panel article p {
  margin-top: 4px;
  color: #71677f;
  font-size: 12.5px;
  line-height: 1.6;
  overflow-wrap: anywhere;
}

/* All directories */
.scan-log {
  margin-bottom: 12px;
}
.all-project {
  margin: 0 0 14px;
  padding: 15px 20px 8px;
  border: 1px solid var(--line);
  border-radius: 16px;
  background: #fff;
  overflow: visible;
}
.all-project .project {
  padding-bottom: 10px;
  border-bottom: 1px solid #eae5f1;
}
.project h2 {
  margin: 0;
  color: #282434;
  font-size: 17px;
  font-weight: 720;
  line-height: 1.45;
  overflow-wrap: anywhere;
}
.project h2 small {
  display: block;
  margin-top: 2px;
  color: #7f758f;
  font-size: 11.5px;
  font-weight: 400;
  overflow-wrap: anywhere;
}
.all-section + .all-section {
  border-top: 1px solid #f0ecf5;
}
.all-section .reason {
  padding: 9px 0 3px;
  color: var(--amber);
  font-size: 12.5px;
  font-weight: 700;
}
.all-section .reason strong {
  font-weight: 700;
}
.all-row {
  padding: 11px 0 13px;
  border-top: 1px solid #f3eff7;
}
.all-row .line {
  flex-wrap: wrap;
  gap: 5px 8px;
}
.all-row .line > strong:first-child {
  color: #40364f;
  font-size: 13.5px;
  font-weight: 700;
  line-height: 1.5;
}
.all-row .tree-size {
  margin-left: auto;
  color: #3b334d;
  font-size: 12.5px;
  white-space: nowrap;
}
.all-row .status-pill {
  margin-left: 0;
}
.all-row > p {
  margin-top: 4px;
  color: #6d627c;
  font-size: 12px;
  line-height: 1.6;
  overflow-wrap: anywhere;
}
.all-row .actions {
  flex-wrap: wrap;
  gap: 3px;
  margin-top: 7px;
}
.all-row .actions button {
  min-height: 29px;
  padding: 4px 8px;
  color: #6042a6;
  font-size: 12px;
}
.all-row .actions button.danger {
  color: var(--red);
}
.all-row .ai-advice.compact {
  margin-top: 9px;
  padding: 10px 13px 8px;
  border-radius: 11px;
}

/* In-app confirmation sheet for destructive workspace actions */
.trees > .confirm-dialog {
  width: min(720px, calc(100vw - 32px));
  max-width: min(720px, calc(100vw - 32px));
  max-height: min(88vh, 860px);
  margin: auto;
  padding: 0;
  border: 0;
  border-radius: 18px;
  background: #fff;
  color: var(--ink);
  box-shadow: 0 24px 80px rgba(23, 14, 44, 0.28);
  overflow: hidden;
}
.trees > .confirm-dialog::backdrop {
  background: rgba(23, 14, 44, 0.56);
}
.confirm-panel {
  display: flex;
  flex-direction: column;
  max-height: min(88vh, 860px);
  font-family: "Microsoft YaHei", "Segoe UI", sans-serif;
}
.confirm-head {
  display: flex;
  flex-direction: column;
  align-items: stretch;
  justify-content: flex-start;
  gap: 0;
  flex: none;
  margin: 0;
  padding: 21px 26px 14px;
  border-bottom: 1px solid #ece7f3;
}

.confirm-head h2 {
  margin: 0;
  color: #2b2039;
  font-size: 24px;
  font-weight: 760;
  line-height: 1.4;
  letter-spacing: -0.02em;
}
.confirm-sub {
  margin: 4px 0 0;
  max-height: 15vh;
  overflow: auto;
  overflow-wrap: anywhere;
  color: #74382c;
  font-size: 14px;
  line-height: 1.65;
}
.confirm-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 15px 26px 8px;
}
.confirm-warning {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 10px 12px;
  border: 1px solid #f0d2c5;
  border-radius: 10px;
  background: #fff7f2;
  color: #6c4032;
  font-size: 12.5px;
  line-height: 1.65;
}
.confirm-warning strong {
  flex: none;
  color: #993c24;
  font-size: 12px;
  font-weight: 750;
  white-space: nowrap;
}
.confirm-list {
  display: flex;
  flex-direction: column;
  gap: 9px;
  margin: 12px 0 0;
  padding: 0;
  list-style: none;
}
.confirm-item {
  padding: 11px 13px;
  border: 1px solid #ece6f3;
  border-radius: 11px;
  background: #fcfbfd;
}
.confirm-item-head {
  display: flex;
  align-items: center;
  gap: 8px;
}
.confirm-item-head strong {
  color: #31283f;
  font-size: 14px;
  font-weight: 730;
  overflow-wrap: anywhere;
}
.confirm-kind {
  flex: none;
  margin-left: auto;
  padding: 2px 8px;
  border-radius: 99px;
  background: #fff0d9;
  color: #8a5209;
  font-size: 11px;
  font-weight: 650;
}
.confirm-item-branch {
  margin: 2px 0 0;
  color: #5e4f78;
  font-size: 12.5px;
}
.confirm-item-path {
  margin: 3px 0 0;
  color: #7e748c;
  font: 12px/1.55 "Cascadia Code", Consolas, "Microsoft YaHei", monospace;
  overflow-wrap: anywhere;
  word-break: break-word;
}
.confirm-item-facts {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  margin-top: 6px;
  color: #5e526f;
  font-size: 12px;
}
.confirm-merge,
.confirm-outputs {
  margin: 5px 0 0;
  color: #6e637e;
  font-size: 12px;
  line-height: 1.55;
  overflow-wrap: anywhere;
}
.confirm-total {
  margin: 10px 0 0;
  color: #6f637e;
  font-size: 12px;
  font-weight: 600;
  text-align: right;
}
.confirm-outcomes {
  display: grid;
  grid-template-columns: 1.08fr 1.05fr 0.87fr;
  gap: 14px;
  margin-top: 12px;
  padding: 12px 13px;
  border: 1px solid #e9e2f2;
  border-radius: 12px;
  background: #faf8fd;
}
.confirm-outcomes > div {
  min-width: 0;
  padding-left: 10px;
  border-left: 3px solid #d8cce9;
}
.confirm-outcomes > div:nth-child(1) {
  border-left-color: #dca39a;
}
.confirm-outcomes > div:nth-child(2) {
  border-left-color: #9dbda7;
}
.confirm-outcomes b {
  display: block;
  margin-bottom: 3px;
  color: #382d4d;
  font-size: 12.5px;
  font-weight: 750;
}
.confirm-outcomes p,
.confirm-outcomes ul {
  margin: 0;
  color: #665a76;
  font-size: 12px;
  line-height: 1.65;
}
.confirm-outcomes ul {
  padding-left: 15px;
}
.confirm-outcomes li + li {
  margin-top: 1px;
}
.confirm-more {
  margin-top: 10px;
  padding-top: 8px;
  border-top: 1px solid #eee9f4;
  color: #5d4a86;
  font-size: 12px;
}
.confirm-more summary {
  cursor: pointer;
  font-weight: 650;
}
.confirm-more pre {
  max-height: 150px;
  margin: 8px 0 4px;
  padding: 10px;
  overflow: auto;
  border-radius: 8px;
  background: #f7f4fa;
  color: #51475f;
  font: 12px/1.6 "Cascadia Code", Consolas, "Microsoft YaHei", monospace;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
.confirm-error {
  flex: 1;
  max-height: 23vh;
  overflow: auto;
}
.confirm-footer:has(.confirm-error) {
  padding-block: 10px;
  gap: 12px;
}
.confirm-footer {
  display: flex;
  flex: none;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 14px 26px 18px;
  border-top: 1px solid #ece7f3;
  background: #fff;
}
.confirm-expiry {
  max-width: 340px;
  color: #625972;
  font-size: 13px;
  line-height: 1.55;
}
.confirm-actions {
  display: flex;
  flex: none;
  gap: 8px;
}
.confirm-actions button {
  min-height: 38px;
  padding: 7px 16px;
  font-size: 13px;
}
.trees .danger-solid {
  border: 1px solid #b33a32;
  background: #b33a32;
  color: #fff;
  font-weight: 650;
  box-shadow: 0 4px 12px rgba(179, 58, 50, 0.16);
}
.trees .danger-solid:hover {
  border-color: #992e27;
  background: #992e27;
}

@media (max-width: 980px) {
  .trees {
    padding-top: 22px;
  }
  .overview-card.attention.quiet .overview-main { font-size: 18px; }
  .overview-card {
    padding: 13px 14px 11px;
  }
  .trees .overview-main {
    font-size: 18px;
  }
  .overview-note {
    font-size: 12px;
  }
  .workbench {
    gap: 14px;
  }
  .detail {
    padding: 18px 18px 15px;
  }
  .detail-title h2 {
    font-size: 21px;
  }
  .why h3 {
    font-size: 19px;
  }
}
@media (max-width: 860px) {
  .workbench {
    grid-template-columns: 1fr;
  }
}
@media (max-width: 760px) {
  .trees {
    padding: 18px 16px 56px;
  }
  .page-head {
    flex-wrap: wrap;
  }
  .overview-card { padding: 10px 12px; }
  .overview-card {
    min-height: 0;
  }
  .overview-link {
    margin-top: 4px;
  }
  .tabs {
    flex-wrap: wrap;
    gap: 0 12px;
  }
  .tablist {
    gap: 14px;
  }
  .view-all {
    align-self: flex-start;
    margin-left: 0;
    padding-top: 6px;
  }
  .detail-open {
    display: none;
  }
  .selection-bar {
    position: static;
  }
  .evidence-grid {
    grid-template-columns: 1fr;
  }
  .evidence-grid dt {
    margin-top: 4px;
  }

}
.overview .overview-card:focus-visible { outline-offset: -3px; }
.overview .overview-main { font-variant-numeric: tabular-nums; }
.category .expand-group { width: 16px; height: 16px; color: var(--purple); }
.category details[open] .expand-group { transform: rotate(90deg); }
.category summary:hover { color: var(--purple); }
.category summary, .candidate button, .candidate input { scroll-margin-block: 140px 72px; }
.cleanbar .primary:disabled {
  opacity: 1;
  background: #e4ddee;
  color: #61576f;
  border-color: transparent;
  box-shadow: none;
  cursor: not-allowed;
}
@media (max-height: 560px) {
  .page-head h1 { font-size: 25px; }
  .page-head { margin-bottom: 12px; }
  .trees .overview-main, .overview-card.attention.quiet .overview-main { font-size: 17px; }
  .tabs { margin: 0 0 10px; padding-top: 4px; }
  .cleanbar { padding: 8px 12px; top: 49px; }
  .confirm-head { padding: 15px 22px 12px; }
  .confirm-head h2 { font-size: 21px; }
}
@media (max-width: 650px) {
  .overview { grid-template-columns: 1fr; }
  .tablist { flex-basis: 100%; }
}
@media (max-width: 620px) {
  .confirm-head,
  .confirm-body,
  .confirm-footer {
    padding-right: 18px;
    padding-left: 18px;
  }
  .confirm-outcomes {
    grid-template-columns: 1fr;
    gap: 9px;
  }
  .confirm-footer {
    align-items: stretch;
    flex-direction: column;
    gap: 10px;
  }
  .confirm-expiry {
    max-width: none;
  }
  .confirm-actions {
    justify-content: flex-end;
  }
  .ai-fields {
    grid-template-columns: 1fr;
  }
  .preview-grid {
    grid-template-columns: 1fr;
    gap: 7px;
  }
  .preview-grid > div {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
  }
  .preview-grid span {
    margin-top: 0;
  }
}
@media (prefers-reduced-motion: reduce) {
  .queue-item {
    transition: none;
  }
}
</style>
