<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { ui } from "./i18n";
import Feedback from "./Feedback.vue";
import ProjectStar from "./ProjectStar.vue";
import { receptionReady } from "./receiver";
import AskIcon from "./AskIcon.vue";
import ScanHistory from "./ScanHistory.vue";
import ScanChanges from "./ScanChanges.vue";
import PatrolGrowth from "./PatrolGrowth.vue";
import FolderButton from "./FolderButton.vue";

import { Brush, Package, FileText, ScanLine, PanelsTopLeft } from "@lucide/vue";
import "./inventory-view.css";
import "./inventory-results.css";
import { Info, ListFilter, X } from "@lucide/vue";

import { invoke } from "@tauri-apps/api/core";
import Report from "./Report.vue";
import ExplainScan from "./ExplainScan.vue";
import ModelReview from "./ModelReview.vue";
import Processes from "./Processes.vue";
import LocalEdits from "./LocalEdits.vue";
import Projects from "./Projects.vue";
import ScanCatalog from "./ScanCatalog.vue";
import ScanChoices from "./ScanChoices.vue";
import DiskScan from "./DiskScan.vue";
import {useDevelopment} from "./development";
const development=useDevelopment();
import DeskPanel from "./DeskPanel.vue";
import { computed, nextTick, ref, onMounted, onUnmounted, watch } from "vue";
import {
  ExternalLink, Settings, Inbox, Keyboard, Power,
  Activity,
  Cpu,
  CopyCheck,
  ListChecks,
  HardDrive,
  History,
  FolderOpen,
  Search,
  ShieldCheck,
  Files,
  ChevronLeft,
  ChevronRight,
  Square,
  FolderSearch,
  Clock3,
} from "@lucide/vue";
import { useInventory } from "./inventory";
import LocalMonitor from "./LocalMonitor.vue";
import {scanTime} from "./scanTime";
import ScanTreemap from "./ScanTreemap.vue";
import DuplicateCheck from "./DuplicateCheck.vue";
import SpaceDetails from "./SpaceDetails.vue";
import type { SpaceSelection } from "./space";
import AccessSettings from "./AccessSettings.vue";
const settings = ref(false);
const connected = ref<boolean>();
const canReceive = ref(false);
const monitorLink = ref("checking");
const projectScope = ref("正在检查…");
const pendingDevice = ref<"pendingCheck" | "recovering" | "checking" | "awaiting" | "">("");
let connectionTimer = 0,
  disposed = false;
async function checkDevice() {
  try {
    const link = await invoke<{
      projects: number;
      receiverCheck?: string;
      model?: string;
      phase?: string;
      monitor?: boolean;
      monitorCheck?: string;
    } | null>("assistant_connection", {
      start: null,
      forget: null,
      open: false,
    });
    connected.value = !!link?.projects;
    canReceive.value = receptionReady(link?.receiverCheck, link?.model);
    if (connected.value && !disposed) void development.refresh();
    monitorLink.value = !link
      ? "unbound"
      : link.projects
        ? link.monitor
          ? link.monitorCheck === "ready"
            ? "enabled"
            : link.monitorCheck === "denied" || link.monitorCheck === "offline"
              ? link.monitorCheck
              : "probing"
          : "unsupported"
        : (link.phase ?? "checking");
    projectScope.value = link?.projects
      ? "已连接 " + link.projects + " 个项目。"
      : !link
        ? "尚未连接 Hub。"
        : link.phase === "unavailable"
          ? "暂时无法核对项目范围。"
          : link.phase === "recovering" || link.phase === "checking"
            ? "正在核对 Hub 连接。"
            : "等待 Hub 确认连接。";
    pendingDevice.value = !link
      ? ""
      : link.phase === "unavailable"
        ? "pendingCheck"
        : link.phase === "recovering"
          ? "recovering"
          : link.phase === "checking"
            ? "checking"
            : "awaiting";
  } catch {
    connected.value = undefined;
    monitorLink.value = "unavailable";
    projectScope.value = "暂时无法读取项目范围。";
  }
  if (!disposed) connectionTimer = window.setTimeout(checkDevice, 8000);
}
onMounted(checkDevice);
onUnmounted(() => {
  disposed = true;
  clearTimeout(connectionTimer);
});
function navigateRail(e: MouseEvent) {
  const button = (e.target as HTMLElement).closest("button");
  // Help, inbox, saved answers and tray controls are auxiliary to the current page.
  if (
    button?.matches(
      "[data-files], [data-monitor], [data-cleanup], [data-history], [data-processes], [data-report], [data-tasks], .inv-protection",
    )
  ) {
    // A rail destination starts at its heading. Dismissing settings restores the prior scroll.
    clearOrigins();
    previousScroll = 0;
    settings.value = false;
    nextTick(() => {
      if (window.scrollY) window.scrollTo(0, 0);
    });
  }
}
import type { Metric } from "./monitor";
const metric = ref<Metric | "gpu" | "receive" | "send" | "read" | "write">(
  "cpu",
);
const historyLimit = ref(30);
import SavedAnswer from "./SavedAnswer.vue";
import Proposal from "./Proposal.vue";
import TaskHistory from "./TaskHistory.vue";

const saved = ref<InstanceType<typeof SavedAnswer>>();
import FileReview from "./FileReview.vue";
import Cleanup from "./Cleanup.vue";
type Section =
  | "files"
  | "history"
  | "monitor"
  | "cleanup"
  | "protection"
  | "tasks"
  | "edits"
  | "report"
  | "processes";
const section = ref<Section>("files");
const ranking = ref(true);
const selection = ref<SpaceSelection>();
const modelSettings = ref(false);
const access = ref<InstanceType<typeof AccessSettings>>();
const settingsTab = ref(0);
function configure(index = 0) {
  settingsTab.value = index;
  if (settings.value) access.value?.select(index);
  else settings.value = true;
}
function skipToContent() {
  const title = Array.from(document.querySelectorAll<HTMLElement>("main h1, main")).find(el => el.getClientRects().length);
  if (!title) return;
  const heading = title.querySelector<HTMLElement>("h1") || title;
  heading.tabIndex = -1;
  heading.focus();
}
watch(settings, (open) => {
  if (!open) modelSettings.value = false;
});

function modelFiles() {
  ranking.value = false;
  void store.showModels(true);
  nextTick(() =>
    document
      .querySelector("[data-model-filter]")
      ?.scrollIntoView?.({ block: "center" }),
  );
}
const diskPanel = ref<InstanceType<typeof DiskScan>>();
const specialPreset = computed(() => diskPanel.value && diskPanel.value.mode !== "files" ? diskPanel.value.preset : "");
async function prepareCleanup() {
  section.value = "files";
  pane.value = "scope";
  await nextTick();
  await store.start(false, false, false);
}
const monitoring = computed(() => section.value === "monitor");
const monitorActive = ref(false);
const stopStatus = ref("");
const retryStop = ref(false);
function updateStop(status: string, retry: boolean) {
  stopStatus.value = status;
  retryStop.value = retry;
}
const monitor = ref<InstanceType<typeof LocalMonitor>>();
const historyPoint = ref<{ id: number; top: number }>();
function openResult(id: number) {
  if (store.last?.id !== id) {
    if (!store.history.some((r) => r.id === id && r.available)) return;
    ranking.value = false;
    category.value = "map";
    void store.reopen(id);
  }
  pane.value = "results";
  cleanupOrigin.value = undefined;
  historyPoint.value = { id, top: window.scrollY };
  section.value = "files";
  nextTick(() =>
    document.querySelector<HTMLElement>("[data-back-history]")?.focus(),
  );
}
function backToHistory() {
  const saved = historyPoint.value;
  historyPoint.value = undefined;
  section.value = "history";
  nextTick(() => {
    if (!saved) return;
    const anchor = document.querySelector<HTMLElement>(`[data-scan-row="${saved.id}"]`);
    const group = anchor?.closest("details");
    if (group) group.open = true;
    anchor?.focus({ preventScroll: true });
    window.scrollTo(0, saved.top);
  });
}
const returnPoint = ref<{ top: number; focus: HTMLElement | null } | null>(null);
function openInventory(history: boolean, modelsOnly = false) {
  ranking.value = false;
  historyPoint.value = undefined;
  returnPoint.value = {
    top: window.scrollY,
    focus: document.activeElement as HTMLElement | null,
  };

  section.value = history ? "history" : "files";
  if (!history) void store.showModels(modelsOnly);
  nextTick(() => {
    window.scrollTo(0, 0);
    document.querySelector<HTMLElement>("[data-return]")?.focus();
  });
}
function openMonitor() {
  historyPoint.value = undefined;
  section.value = "monitor";
  const saved = returnPoint.value;
  returnPoint.value = null;
  if (saved)
    nextTick(() => {
      saved.focus?.focus({ preventScroll: true });
      window.scrollTo(0, saved.top);
    });
}
const startupChecks = {
  checking: "正在通过 Client 核对 Hub 执行记录…",
  expired: "Hub 授权已到期，请在设置中重新核对。",
  matched: "已核对 Hub 执行记录。此结果仅供查看。",
  mismatch: "绑定或执行记录与 Hub 不一致，未接管任务。",
  unavailable: "未能核对 Hub 执行记录。本机盘点仍可使用。",
};
const store = useInventory();
const pane = ref<"results" | "scope" | "disk">();
const activePane = computed(
  () => pane.value ?? (store.last ? "results" : "disk"),
);
// Keep drive discoveries available after a narrow folder scan.
const catalogId = computed(() => {
  if (activePane.value !== "scope" || store.archived || store.combined)
    return store.last?.id;
  const drives = new Map<string, number>();
  for (const scan of store.history) {
    if (!scan.available || !["complete", "partial"].includes(scan.status)) continue;
    for (const [i, range] of (scan.ranges ?? []).entries()) {
      const root = rangePath(range).toUpperCase();
      if (!/^[A-Z]:\\$/.test(root) || drives.has(root)) continue;
      if (range.length !== 3 && !range.startsWith(root[0] + "盘-" + (i+1) + " · ")) continue;
      drives.set(root, scan.id);
    }
  }
  const sources = new Set(drives.values());
  if (!sources.size) return store.last?.id;
  const anchor = Math.max(...sources);
  return sources.size > 1 ? -anchor : anchor;
});
const category = ref("map");
const duplicatePanel = ref(false);
function driveSource(range: string) {
  const root = rangePath(range);
  return store.history.find(
    (s) =>
      s.available &&
      ["partial", "complete"].includes(s.status) &&
      s.ranges?.some(
        (r) => rangePath(r).toLowerCase() === root.toLowerCase(),
      ),
  );
}
const clockNow=ref(new Date());
let dateTimer:number;
onMounted(()=>{dateTimer=window.setInterval(()=>clockNow.value=new Date(),60000)});
onUnmounted(()=>window.clearInterval(dateTimer));
const drives=computed(()=>(store.combined?.ranges??[]).flatMap(range=>{
  const scan=driveSource(range);
  const name=range.split(" · ")[0];
  const stale=!!scan && clockNow.value.getTime()-scan.started*1000>=7*86400000;
  return scan?[{range,scan,name,caption:name.replace(/^([a-z])盘$/i,"$1:"),stale}]:[];
}));
const currentDrive=computed(()=>store.last?.id===store.combined?.id?drives.value.find(d=>d.name===store.mapDirs[0]):undefined);
const shownScan=computed(()=>currentDrive.value?.scan??store.last);
const scanCaption = computed(() => {
  const scan = shownScan.value;
  if (historyView.value) return "按磁盘查看最近结果，展开可查看早期记录";
  if (!scan) return "选择要检查的范围，自动发现以后需要关注的位置。";
  const time = scanTime(scan.started, clockNow.value);
  if (store.archived) return "历史快照 · 盘点开始于 " + time;
  if (historyPoint.value?.id === scan.id) return "盘点开始于 " + time;
  if (currentDrive.value) return currentDrive.value.name + " · 上次扫描 " + time;
  return (scan.id < 0 ? "最近更新 · " : "上次扫描 · ") + time;
});
const resultIssue=computed(()=>{
  const scan=shownScan.value;
  if (!scan || store.archived) return "";
  if (scan.available===false)return "明细已失效";
  const issue=[scan.errors?scan.errors+" 项无法读取":"",scan.offline?scan.offline+" 项离线":""].filter(Boolean).join("，") || (scan.status==="partial"?"扫描部分完成":"");
  return issue && currentDrive.value ? "来源扫描 · "+issue : issue;
});
const combinedSources = computed(() => {
  const sources = new Map<number, { scan: (typeof store.history)[number]; roots: string[] }>();
  for (const range of store.combined?.ranges ?? []) {
    if(currentDrive.value && range!==currentDrive.value.range)continue;
    const scan = driveSource(range);
    if (!scan) continue;
    if (!sources.has(scan.id)) sources.set(scan.id, { scan, roots: [] });
    sources.get(scan.id)!.roots.push(range);
  }
  return [...sources.values()];
});
async function browseDrive(range: string) {
  if (store.last?.id !== store.combined?.id) await store.reopen(null);
  store.modelsOnly=false;
  store.mapDirs = [range.split(" · ")[0]];
  store.filter = "";
}
watch(
  [
    () => store.last?.id,
    category,
    section,
    () => store.mapDirs,
    () => store.state.busy,
  ],
  () => {
    selection.value = undefined;
    duplicatePanel.value = false;
  },
);
const catalogPanel = ref<InstanceType<typeof ScanCatalog>>();
async function toolsPage() {
  if (!store.last) return;
  section.value = "files";
  pane.value = "results";
  await nextTick();
  catalogPanel.value?.cachePage();
  await nextTick();
  const current = document.querySelector<HTMLElement>(".catalog [aria-pressed='true']");
  current?.focus({ preventScroll: true });
  current?.scrollIntoView?.({ block: "center" });
}
const rules = ref<HTMLDialogElement>();
const rangeSearch = ref("");
function rangePath(raw: string) {
  return raw.replace(/^[a-z]盘(?:-\d+)? · /i, "");
}
function rangeSummary(ranges?: string[]) {
  if (!ranges?.length) return "未记录范围";
  if (ranges.length <= 4 && ranges.every((r) => /^[a-z]盘$/i.test(r)))
    return ranges.join("、");
  const paths = ranges.map(rangePath);
  const disks = [
    ...new Set(
      paths
        .map((p) => p.match(/^([a-z]):/i)?.[1]?.toUpperCase())
        .filter(Boolean),
    ),
  ];
  const drives = paths.filter((p) => /^[a-z]:\\?$/i.test(p)).length;
  const dirs = paths.length - drives;
  if (paths.length === 1)
    return drives
      ? disks[0] + " 盘"
      : paths[0].split("\\").filter(Boolean).pop();
  const where =
    disks.length > 3
      ? disks.length + " 个磁盘"
      : disks.map((d) => d + " 盘").join("、");
  return [where, drives ? drives + " 个整盘" : "", dirs ? dirs + " 个目录" : ""]
    .filter(Boolean)
    .join(" · ");
}
const visibleRanges = computed(() =>
  (currentDrive.value?[currentDrive.value.range]:(store.last?.ranges ?? []))
    .map(rangePath)
    .filter((path) =>
      path.toLowerCase().includes(rangeSearch.value.trim().toLowerCase()),
    ),
);
const rangeDialog = ref<HTMLDialogElement>();
const cleanupPanel = ref<InstanceType<typeof Cleanup>>();
const cleanupOrigin = ref<{ top: number; focus: HTMLElement | null }>();
function clearOrigins() {
  historyPoint.value = undefined;
  returnPoint.value = null;
  cleanupOrigin.value = undefined;
}
function leaveCleanup(target: "protection" | "tools" | "disk") {
  clearOrigins();
  cleanupOrigin.value = { top: window.scrollY, focus: document.activeElement as HTMLElement };
  if (target === "tools") return toolsPage();
  if (target === "disk") pane.value = "disk";
  section.value = target === "disk" ? "files" : "protection";
  if (target === "disk") nextTick(() => document.querySelector<HTMLElement>("[data-back-cleanup]")?.focus());
}
function backToCleanup() {
  const saved = cleanupOrigin.value;
  cleanupOrigin.value = undefined;
  section.value = "cleanup";
  nextTick(() => {
    saved?.focus?.focus({ preventScroll: true });
    window.scrollTo(0, saved?.top || 0);
  });
}
watch(section, dest => {
  if (dest !== "files" && dest !== "protection") cleanupOrigin.value = undefined;
  if (dest !== "files" && dest !== "history") {
    returnPoint.value = null;
    historyPoint.value = undefined;
  }
});
const projectPanel = ref<InstanceType<typeof Projects>>();
const savedPanel = ref<InstanceType<typeof ScanChoices>>();
watch(savedPanel, (panel) => {
  if (panel && activePane.value === "scope") panel.show();
});
function windowToTop(){
  nextTick(()=>document.querySelector(".inventory-view")?.scrollTo?.({top:0}));

}
async function scopePanel() {
  pane.value = "scope";
  await nextTick();
  savedPanel.value?.show();
}
watch(
  () => store.latest?.id,
  (id, prev) => {
    if (activePane.value==="scope" && projectPanel.value?.editing) return;
    if (id && prev !== id && !store.state.busy) {
      pane.value = "results";
      category.value = "map";
    }
  },
);
watch(
  () => store.last?.id,
  () => {
    category.value = "map";
  },
);
watch(section, (next) => {
  if (next === "cleanup") nextTick(() => window.scrollTo(0, 0));
  category.value = "map";
});
watch(
  () => store.state.start_settings,
  (start) => {
    if (start) configure(2);
  },
  { once: true },
);
let previousScroll = 0;
watch(settings, (open) => {
  if (open) previousScroll = window.scrollY;
  nextTick(() => window.scrollTo(0, open ? 0 : previousScroll));
});
// A connectivity hint can invalidate a result, never grant access. Wait for
// the native sequence barrier before displaying either polling stream again.
const offline = ref(!navigator.onLine);
const bindingFloor = ref(0);
const masked = computed(
  () =>
    offline.value || store.stale || store.state.sequence < bindingFloor.value,
);
let transition = 0;
async function connectionChanged(event?: Event) {
  const token = ++transition;
  offline.value = event ? event.type === "offline" : !navigator.onLine;
  bindingFloor.value = Infinity;
  try {
    const sequence = await invoke<number>("invalidate_binding");
    if (
      !active ||
      token !== transition ||
      !Number.isSafeInteger(sequence) ||
      sequence < 0
    )
      return;
    bindingFloor.value = sequence;
    if (!offline.value && store.state.startup_check && !document.hidden)
      await invoke("recheck_binding");
    if (active && token === transition) void store.refresh(true);
  } catch {
    // Keep an unconfirmed barrier masked. Local controls stay independent.
  }
}
const excludePrivate = ref(false);
const historyView = computed(() => section.value === "history");
const hash = false,
  reconcile = false;
const panel = ref<InstanceType<typeof DeskPanel>>();
const size = (n: number | null) => {
  if (n === null) return "未知";
  const index =
    n > 0 ? Math.min(4, Math.floor(Math.log(n) / Math.log(1024))) : 0;
  return (
    (n / 1024 ** index).toLocaleString(language(), { maximumFractionDigits: 1 }) +
    " " +
    ["B", "KiB", "MiB", "GiB", "TiB"][index]
  );
};
const date = (n: number) =>
  new Date(n * 1000).toLocaleString(language(), { hour12: false });
const labels: Record<string, string> = {
  complete: "已完成",
  pending: "准备中",
  running: "扫描中",
  interrupted: "已中断",
  offline: "卷离线",
  partial: "部分完成",
  cancelled: "已取消",
  other: "普通文件",
  model: "模型",
  model_disabled: "已停用",
  model_partial: "下载未完成",
  model_blob: "缓存候选",
  temporary: "临时文件",
  protected: "受保护",
};
let timer = 0,
  debounce = 0,
  active = true;
async function tick() {
  await store.refresh(true);
  if (active)
    timer = window.setTimeout(
      tick,
      document.hidden
        ? 4000
        : store.busy ||
            store.state.batch?.some((t) =>
              ["checking", "running", "sending", "syncing"].includes(t.status),
            ) ||
            (store.state.proposal &&
              ![
                "proposed",
                "applied",
                "unknown",
                "declined",
                "withdrawn",
                "stopped",
              ].includes(store.state.proposal.phase))
          ? 250
          : 1500,
    );
}
watch(
  () => store.filter,
  () => {
    clearTimeout(debounce);
    debounce = window.setTimeout(() => store.load(), 180);
  },
);
watch(
  () => store.modelsOnly,
  () => {
    clearTimeout(debounce);
    void store.load();
  },
);
const workspaceError = ref(false);
async function openWorkspace() {
  workspaceError.value = false;
  try {
    await invoke("worktree_manager", { action: "overview", values: [] });
  } catch {
    workspaceError.value = true;
  }
}
const historyPanel = ref<InstanceType<typeof TaskHistory>>();
async function workspaceTask(event: Event) {
  const request = (event as CustomEvent).detail;
  if (typeof request !== "string") return;
  await showTasks();
  if (request) historyPanel.value?.locate(request);
}
async function showTasks(request?: string) {
  settings.value = false;
  section.value = "tasks";
  await nextTick();
  if (request) {
    const target = Array.from(
      document.querySelectorAll<HTMLElement>("[data-proposal-request]"),
    ).find((el) => el.dataset.proposalRequest === request);
    if (target) {
      target.focus();
      target.scrollIntoView?.({ block: "center" });
      return;
    }
  }
  document.querySelector<HTMLElement>("[data-tasks]")?.focus();
}
function keys(e: KeyboardEvent) {
  if (
    !panel.value?.$el.isConnected ||
    e.defaultPrevented ||
    e.isComposing ||
    e.metaKey ||
    document.querySelector("dialog[open]")
  )
    return;
  const plain = !e.altKey && !e.ctrlKey && !e.shiftKey;
  const page =
    plain && e.key === "F1"
      ? "help"
      : e.altKey && !e.ctrlKey && !e.shiftKey && e.key === "Home"
        ? "inbox"
        : e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === "e"
          ? "access"
          : null;
  if (page) {
    e.preventDefault();
    if (!e.repeat) {
      if (page === "access") configure();
      else panel.value?.open(page);
    }
    return;
  }
  if (settings.value) {
    if (plain && !e.repeat && e.key === "Escape") settings.value = false;
    return;
  }
  const filter = document.querySelector<HTMLInputElement>(
    "main input[data-filter]",
  );
  if (
    e.ctrlKey &&
    !e.altKey &&
    !e.shiftKey &&
    e.key.toLowerCase() === "f" &&
    filter
  ) {
    e.preventDefault();
    filter.focus();
    filter.select();
    return;
  }
  if (!plain) return;
  const focus = document.activeElement;
  if (e.key === "Escape" && filter && focus === filter) {
    e.preventDefault();
    filter.value = "";
    filter.dispatchEvent(new Event("input", { bubbles: true }));
    return;
  }
  const details = focus?.closest<HTMLDetailsElement>(
    "main td details[open],main details.install[open]",
  );
  if (e.key === "Escape" && details) {
    e.preventDefault();
    details.open = false;
    details.querySelector("summary")?.focus();
    return;
  }
  if (!focus?.matches("main td details summary")) return;
  if (e.key === "Enter" && focus instanceof HTMLElement) {
    e.preventDefault();
    if (!e.repeat) focus.click();
    return;
  }
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    const list = Array.from(
      document.querySelectorAll<HTMLElement>("main td details summary"),
    );
    const index = list.findIndex((node) => node === focus);
    e.preventDefault();
    list[index + (e.key === "ArrowUp" ? -1 : 1)]?.focus();
  }
}
function visibilityChanged() {
  store.invalidateSnapshot();
  if (!document.hidden) void store.refresh(true);
}
const visibleGrowth = computed(() => store.stale ? [] : store.state.patrol_growth ?? []);
const patrolAlert = computed(() => !store.stale && !store.state.patrol_snoozed &&
  (store.state.capacity_notice || visibleGrowth.value.length || store.state.patrol_trends?.length));
const trayFailed = ref(false);
async function showTray() {
  trayFailed.value = false;
  try {
    await invoke("show_tray_menu");
  } catch {
    trayFailed.value = true;
  }
}
watch(() => store.state.paused, () => { trayFailed.value = false; });
const startupText = computed(() => {
  const phase = store.state.startup_check;
  return phase ? (masked.value ? startupChecks.unavailable : startupChecks[phase]) : "";
});
const blockingText = computed(() => store.error ||
  (store.state.failure ? "扫描中断，请检查目录权限和文件组件。上次完成的结果已保留。"
    : !store.state.ready && store.state.sequence >= 0 ? "文件组件未验证，扫描暂不可用。请使用原安装包修复后重新启动。" : ""));
function openProjectProcesses() {
  if (document.querySelector("dialog[open]")) return;
  settings.value=false;
  section.value="processes";
}
function openPatrol() {
  clearOrigins();
  settings.value=false;
  section.value="report";
  void store.refresh();
  nextTick(()=>document.querySelector<HTMLElement>(".patrol-growth, [data-patrol-title]")?.scrollIntoView?.({block:"start"}));
}
function trayScan() {
  if (!document.querySelector("dialog[open]")) void store.start(false, false);
}
onMounted(() => {
  window.addEventListener("wumode-show-task", workspaceTask);
  window.addEventListener("offline", connectionChanged);
  window.addEventListener("online", connectionChanged);
  if (offline.value) void connectionChanged();
  document.addEventListener("visibilitychange", visibilityChanged);
  window.addEventListener("wumode-tray-scan", trayScan);
  window.addEventListener("wumode-patrol", openPatrol);
  window.addEventListener("wumode-project-processes", openProjectProcesses);
  void tick();
  window.addEventListener("keydown", keys);
});
onUnmounted(() => {
  window.removeEventListener("wumode-show-task", workspaceTask);
  document.removeEventListener("visibilitychange", visibilityChanged);
  active = false;
  window.removeEventListener("offline", connectionChanged);
  window.removeEventListener("online", connectionChanged);
  clearTimeout(timer);
  clearTimeout(debounce);
  window.removeEventListener("keydown", keys);
  window.removeEventListener("wumode-tray-scan", trayScan);
  window.removeEventListener("wumode-patrol", openPatrol);
  window.removeEventListener("wumode-project-processes", openProjectProcesses);
});
</script>
<template>
  <button class="skip-main" @click="skipToContent">{{ ui.skip }}</button>
  <aside
    class="wu-rail" :aria-label="ui.nav"
    :class="{ configuring: settings }"
    @click.capture="navigateRail"
  >
    <div class="brand"><span>WuMode <span>Deck</span></span></div>
    <p>{{ ui.storage }}</p>
    <button
      data-files
      :aria-current="!settings && section === 'files' ? 'page' : undefined"
      :class="{ selected: !settings && section === 'files' }"
      @click="section = 'files'"
    >
      <HardDrive />{{ ui.files }}
    </button>
    <button
      data-monitor
      :aria-current="!settings && section === 'monitor' ? 'page' : undefined"
      :class="{ selected: !settings && section === 'monitor' }"
      @click="openMonitor()"
    >
      <Activity />{{ ui.monitor }}
    </button>
    <button
      data-stop-monitor
      v-if="monitorActive && !monitoring"
      :disabled="!!stopStatus && !retryStop"
      @click="monitor?.stop()"
    >
      <Square />{{
        retryStop ? ui.retryStop : stopStatus || ui.stop
      }}
    </button>
    <small v-if="stopStatus && !monitoring" role="alert">{{
      stopStatus
    }}</small>
    <button
      data-cleanup
      :aria-current="!settings && section === 'cleanup' ? 'page' : undefined"
      :class="{ selected: !settings && section === 'cleanup' }"
      @click="section = 'cleanup'"
    >
      <Brush />{{ ui.cleanup }}
    </button>
    <button
      class="inv-protection"
      :aria-current="!settings && section === 'protection' ? 'page' : undefined"
      :class="{ selected: !settings && section === 'protection' }"
      @click="section = 'protection'">
      <ShieldCheck />{{ ui.protection }}
    </button>
    <button
      data-history
      :aria-current="!settings && section === 'history' ? 'page' : undefined"
      :class="{ selected: !settings && section === 'history' }"
      @click="section = 'history'"
    >
      <History />{{ ui.history }}
    </button>
    <button
      data-processes
      :aria-current="!settings && section === 'processes' ? 'page' : undefined"
      :class="{ selected: !settings && section === 'processes' }"
      @click="section = 'processes'"
    >
      <Cpu />{{ ui.processes }}
    </button>
    <button
      data-report
      :aria-current="!settings && section === 'report' ? 'page' : undefined"
      :class="{ selected: !settings && section === 'report' }"
      @click="section = 'report'"
    >
      <Clock3 />{{ ui.reports }}<span v-if="patrolAlert" class="patrol-badge">{{ ui.alert }}</span>
    </button>
    <p>{{ ui.tools }}</p>
    <button data-workspace class="workspace-link" :title="ui.openWorkspace" @click="openWorkspace">
      <PanelsTopLeft />{{ ui.workspace }}<ExternalLink aria-hidden="true" />
    </button>
    <small v-if="workspaceError" role="alert">{{ ui.openFailed }}</small>
    <button
      data-tasks
      :aria-current="!settings && section === 'tasks' ? 'page' : undefined"
      :class="{ selected: !settings && section === 'tasks' }"
      @click="section = 'tasks'"
    >
      <ListChecks />{{ ui.tasks }}{{ (store.state.batch?.length || 0) + development.active.length + development.pending.length ? " · " + ((store.state.batch?.length || 0) + development.active.length + development.pending.length) : "" }}
    </button>
    <SavedAnswer ref="saved" />
    <button
      data-access
      :aria-current="settings ? 'page' : undefined"
      :class="{ selected: settings }"
      @click="configure()"
    >
      <Settings />{{ ui.settings }}
    </button>
    <button data-access class="device-foot" @click="configure(2)">
      <HardDrive /><span
        >{{ ui.computer }}<small
          ><i :class="{ online: connected && canReceive && !store.state.paused }" />{{ store.state.paused ? ui.paused : connected === undefined ? ui.pending : connected ? canReceive ? ui.ready : ui.notReady : pendingDevice ? ui[pendingDevice] : ui.offline }}</small
        ></span
      >
    </button>
    <div class="rail-tools" role="group" :aria-label="ui.actions">
      <button class="panel-link" :title="ui.inbox + ' (Alt + Home)'" aria-keyshortcuts="Alt+Home" @click="panel?.open('inbox')">
        <Inbox aria-hidden="true" /><span>{{ ui.inbox }}</span>
      </button>
      <button :title="ui.keys + ' (F1)'" :aria-label="ui.keys" aria-keyshortcuts="F1" @click="panel?.open('help')">
        <Keyboard aria-hidden="true" /><span class="rail-long">{{ ui.keys }} · F1</span>
        <span class="rail-short">{{ ui.compactKeys }}</span>
      </button>
      <ProjectStar />
      <button :title="ui.quitTitle" @click="invoke('quit_desktop')">
        <Power aria-hidden="true" /><span>{{ ui.quit }}<span class="rail-long">{{ ui.quitSuffix }}</span></span>
      </button>
    </div>
  </aside>
  <AccessSettings
    ref="access" :start-tab="modelSettings ? 1 : settingsTab" :models="modelSettings"
    :project-label="projectScope"
    v-if="settings"
    :offline="offline"
    :binding-floor="bindingFloor"
    @retry="connectionChanged()"
    :paused="store.state.paused"
    @tasks="
      settings = false;
      showTasks();
    "
    @close="settings = false"
    @refresh="store.refresh"
  />
  <Proposal
    v-if="store.state.proposal"
    :key="store.state.proposal.request"
    :stale="masked"
    :card="store.state.proposal"
    :paused="store.state.paused"
    @refresh="store.refresh"
  />
  <LocalMonitor
    v-if="monitoring || monitorActive"
    v-show="monitoring"
    ref="monitor"
    :hub="store.state.paused ? 'paused' : monitorLink"
    @connect="configure(2)"
    v-model:metric="metric"
    v-model:limit="historyLimit"
    :visible="monitoring"
    @active="monitorActive = $event"
    @stopping="updateStop"
    @inventory="openInventory"
    :busy="!store.stale && store.state.busy"
    :files="store.state.progress?.files"
    :phase="store.stale ? undefined : store.state.proposal?.phase"
    :native="store.state.proposal?.native"
    :last="store.last"
  />
  <Cleanup ref="cleanupPanel" v-if="section === 'cleanup' || cleanupOrigin"
    v-show="section === 'cleanup'"
    @tools="leaveCleanup('tools')" @inventory="leaveCleanup('disk')"
    @protection="leaveCleanup('protection')" @prepare="prepareCleanup" />
  <Cleanup v-if="section === 'protection'" protection-only
    :from-cleanup="!!cleanupOrigin" @changed="cleanupPanel?.rulesChanged()" @back="backToCleanup" />
  <LocalEdits v-if="section === 'edits'" />
  <Report
    v-else-if="section === 'report'"
    @manage="section = 'files'; scopePanel()"
    :size="size"
    :stale="store.stale || store.state.sequence < 0"
    :notice="store.state.capacity_notice"
    :has-alert="!!patrolAlert"
    :snoozed="store.state.patrol_snoozed"
    :message="store.state.patrol_message"
    :trends="store.state.patrol_trends"
    @refresh="store.refresh()"
  >
    <PatrolGrowth v-for="alert in visibleGrowth" :key="alert.scan" :alert="alert" @cleanup="section = 'cleanup'" :history="store.history" :size="size" />
  </Report>
  <Processes v-else-if="section === 'processes'" :size="size" />
  <TaskHistory
    ref="historyPanel"
    :connected="connected"
    @settings="configure(2)"
    v-else-if="section === 'tasks'"
    @open="saved?.select($event)"
  />
  <main v-else-if="!monitoring && section !== 'cleanup' && section !== 'protection'" class="inventory-view">
    <button v-if="cleanupOrigin" data-back-cleanup @click="backToCleanup"><ChevronLeft />{{ tr('返回清理与恢复') }}</button>
    <button v-if="historyPoint && !historyView" data-back-history @click="backToHistory">
      <ChevronLeft />{{ tr('返回扫描历史 ') }}</button>
    <p
      v-if="!historyView && historyPoint && historyPoint.id !== store.last?.id"
      role="status"
      class="notice"
    >{{ tr(' 所选记录的明细已被更新，以下显示最近可查的盘点。 ') }}</p>
    <button v-if="returnPoint && !historyPoint" data-return @click="openMonitor">
      <ChevronLeft />{{ tr('返回本机监控 ') }}</button>
    <header>
      <div>
        <h1>{{ historyView ? tr('扫描历史') : tr('文件盘点') }}</h1>
        <span :title="!historyView && shownScan ? date(shownScan.started) : undefined">{{ displayMessage(scanCaption) }}</span>
      </div>
      <button
        v-if="store.state.busy"
        class="outline"
        :disabled="!store.state.scan_generation"
        @click="store.cancel"
      >
        <Square />{{ store.state.scan_generation ? tr('取消扫描') : tr('正在取消') }}
      </button>
      <button
        v-else-if="historyView"
        class="primary"
        :disabled="
          store.stale || store.busy || store.state.paused || !store.state.ready
        "
        @click="store.start(hash, hash && reconcile, excludePrivate)"
      >
        <FolderOpen />{{ store.pending ? tr('等待选择…') : tr('选目录并扫描一次') }}
      </button>
      <div v-else-if="store.last" class="inv-buttons">
        <button class="outline" @click="toolsPage"><Package />{{ tr('工具缓存') }}</button>
        <button class="primary" @click="section = 'cleanup'">
          <Brush />{{ tr('清理与恢复 ') }}</button>
      </div>
    </header>
    <div v-if="historyView || activePane === 'scope'" class="once-scope">
    <label class="once-option">
      <input type="checkbox" v-model="excludePrivate" :disabled="store.busy" data-exclude-private />{{ tr(' 单次扫描时排除子目录 ') }}<span>{{ excludePrivate ? tr('先选扫描目录，再选要跳过的子目录，核对后开始。') : tr('不影响常用目录或磁盘扫描。') }}</span>
    </label>
    <button v-if="!historyView" class="outline" :disabled="store.busy || store.stale || !store.state.ready || store.state.paused" @click="store.start(hash, hash && reconcile, excludePrivate)">
      <FolderOpen />{{ tr('选目录并扫描一次 ') }}</button>
    </div>
    <Feedback v-if="blockingText" tone="error" urgent class="inventory-feedback"
      :title="blockingText" />
    <Feedback v-if="store.state.paused" tone="warning" class="inventory-feedback"
      :title="tr('已暂停新任务')" :detail="trayFailed ? tr('无法打开菜单，请右键点击系统托盘中的 WuMode 图标。') : tr('从托盘菜单恢复后即可扫描。')">
      <button @click="showTray">{{ tr('打开托盘菜单') }}</button>
    </Feedback>
    <div v-if="startupText || patrolAlert || (!store.stale && store.state.inventory_maintenance)" class="inventory-reminders">
      <div v-if="!store.stale && store.state.inventory_maintenance" class="reminder-row">
        <HardDrive aria-hidden="true" />
        <div role="status">
          <template v-if="store.state.inventory_maintenance === 'deferred'">{{ tr('旧索引整理未完成，下次启动时会重试。可以继续使用。') }}</template>
          <template v-else-if="store.state.busy || store.state.paused">{{ tr('旧索引整理已暂停，空闲后继续。') }}</template>
          <template v-else>{{ tr('正在后台整理旧盘点索引，可以继续扫描和查看历史。') }}</template>
        </div>
      </div>
      <div v-if="startupText" class="reminder-row">
        <ShieldCheck aria-hidden="true" />
        <div role="status">{{ displayMessage(startupText) }}</div>
        <button class="inv-link" v-if="masked || !['matched', 'checking'].includes(store.state.startup_check ?? '')"
          @click="configure(2)">{{ tr('检查连接') }}</button>
      </div>
      <div v-if="patrolAlert" class="reminder-row">
        <HardDrive aria-hidden="true" />
        <div role="status">{{ store.state.capacity_notice || tr('巡检发现目录增长') }}</div>
        <button class="inv-link" @click="openPatrol">{{ tr('查看变化和处理选项') }}</button>
      </div>
    </div>
    <div class="notice" v-if="store.stale" role="status">{{ tr(' 本机任务状态未知，等待重新核对。历史记录仍可查看。 ') }}</div>
    <div class="notice" v-else-if="store.state.busy" role="status">
      <progress :aria-label="tr('扫描进度')" />{{ tr('正在扫描 · ') }}{{ store.state.progress?.files || 0 }}{{ tr(' 个文件 · ') }}{{ size(store.state.progress?.bytes || 0) }}
    </div>
    <nav class="inv-tabs" v-if="!historyView" :aria-label="tr('文件盘点')">
      <button
        v-if="store.last"
        :aria-pressed="activePane === 'results'"
        @click="pane = 'results'"
      >{{ tr(' 扫描结果 ') }}</button>
      <button
        v-else
        :aria-pressed="activePane === 'disk'"
        @click="pane = 'disk'"
      >
        {{ specialPreset || tr('选择磁盘') }}
      </button>
      <button data-folder-scope :aria-pressed="activePane === 'scope'" @click="scopePanel">{{ tr(' 常用目录 ') }}</button>
      <button
        v-if="store.last"
        :aria-pressed="activePane === 'disk'"
        @click="pane = 'disk'"
      >
        {{ specialPreset || tr('磁盘扫描') }}
      </button>
    </nav>
    <div
      class="inv-hero"
      v-if="!historyView && !store.state.busy && activePane === 'disk' && !specialPreset"
    >
      <div>
        <h2>{{ store.last ? tr('重新发现磁盘上的内容') : tr('选择从哪里开始') }}</h2>
        <label class="once-option">
          <input type="checkbox" v-model="excludePrivate" :disabled="store.busy" data-exclude-private />{{ tr(' 单次扫描时排除子目录 ') }}<span>{{ excludePrivate ? tr('先选扫描目录，再选排除项，核对后开始。') : tr('不影响下方磁盘扫描。') }}</span>
        </label>
        <div class="inv-buttons">
          <button
            class="outline"
            :disabled="
              store.busy ||
              store.stale ||
              !store.state.ready ||
              store.state.paused
            "
            @click="store.start(hash, hash && reconcile, excludePrivate)"
          >
            <FolderOpen />{{ tr('选目录并扫描一次 ') }}</button>
          <button
            class="outline"
            @click="
              pane = 'scope';
              savedPanel?.importFolders();
            "
          >
            <FileText />{{ tr('导入目录 ') }}</button>
        </div>
      </div>
      <img src="./scan-folder.svg" alt="" width="210" height="140" />
    </div>
    <dialog class="inv-dialog scope-info" ref="rules" aria-labelledby="ai-scope-title">
      <h2 id="ai-scope-title">{{ tr('AI 目录发现范围') }}</h2>
      <p>{{ tr(' 只在本次选择的磁盘和文件夹内识别。发现以下工具目录时，仅记录目录存在，不进入私密目录。 ') }}</p>
      <p class="tool-names">
        Codex、DSH、Claude、Gemini、OpenCode、Antigravity、Hermes、Cursor、Windsurf、Cline、Roo、Aider、Continue、Kiro、Qwen、Trae、Kilo、Copilot、OpenClaw
      </p>
      <p>{{ tr(' 另按可见的名称归纳模型、工作流、Skills、MCP 和插件，不读取会话正文与凭据。 ') }}</p>
      <button class="primary" autofocus @click="rules?.close()">{{ tr('知道了') }}</button>
    </dialog>
    <div v-show="activePane !== 'results'">
      <DiskScan
        v-show="activePane === 'disk'"
        ref="diskPanel"
        @rules="rules?.showModal()"
        v-if="!historyView"
        :hash="hash"
        :reconcile="reconcile"
        :size="size"
      />
      <ScanChoices
        v-if="!historyView"
        v-show="activePane === 'scope'"
        ref="savedPanel"
        :size="size"
        @started="pane='results';category='map';windowToTop()"
        :catalog="catalogPanel"
        :scan-id="catalogId"
        @changed="diskPanel?.reconcileChoices($event);projectPanel?.updateChoices($event)"
        :hash="hash"
        :reconcile="reconcile"
      >
        <template #patrol="{ folders, pending }">
          <Report
            v-if="activePane === 'scope'"
            :folders="folders"
            :pending="pending"
            compact
            :size="size"
            :enabled="store.state.patrol_enabled"
            :stale="store.stale || store.state.sequence < 0"
            :paused="store.state.paused"
            :notice="store.state.capacity_notice"
            :has-alert="!!patrolAlert"
            :snoozed="store.state.patrol_snoozed"
            :message="store.state.patrol_message"
            :trends="store.state.patrol_trends"
            @refresh="store.refresh()"
          >
            <PatrolGrowth v-for="alert in visibleGrowth" :key="alert.scan" :alert="alert" @cleanup="section = 'cleanup'" :history="store.history" :size="size" />
          </Report>
        </template>
      </ScanChoices>

    </div>
    <Projects
      v-show="activePane === 'scope'"
      v-if="!historyView && !store.archived"
      ref="projectPanel"
      :scanning="store.busy"
      @added="savedPanel?.show()"
      :partial="store.latest?.status==='partial'"
      :content="store.latest?.content_check"
      @refresh="store.refresh()"
      :scan="store.latest?.id ?? null"
    />

    <p
      class="notice"
      v-if="!historyView && store.history[0]?.status === 'cancelled'"
    >{{ tr(' 上次扫描已取消。{0}', store.last ? store.last.id < 0 ? tr('已保留各盘上次的结果。') : tr('下方保留的是第 {0} 次扫描的结果。', store.last.id) : tr('尚无可用结果。')) }}
    </p>
    <p role="status" v-if="store.history[0]?.status === 'offline'">{{ tr(' 卷离线，本次未更新盘点。恢复后请重新选择目录。 ') }}</p>
    <template v-if="historyView">
      <ScanHistory
        v-if="store.history.length"
        :rows="store.history"
        :current="store.last?.id"
        :date="date"
        :size="size"
        :labels="labels"
        :scope="rangeSummary"
        @open="openResult"
      />
      <section v-else class="empty page-empty">
        <Clock3 aria-hidden="true" />
        <h2>{{ tr('暂无扫描记录') }}</h2>
        <span>{{ tr('完成或取消一次扫描后，记录会显示在这里。') }}</span>
      </section>
    </template>
    <div v-else-if="store.last" v-show="activePane === 'results'">
      <div class="result-summary">
        <div class="drive-history" v-if="drives.length" role="group" :aria-label="tr('磁盘')">
          <button :aria-pressed="store.last.id < 0 && !currentDrive" @click="store.reopen(null)">{{ tr('全部') }}</button>
          <button v-for="d in drives" :key="d.range" :aria-pressed="currentDrive?.range===d.range"
            :title="d.name + ' · ' + date(d.scan.started) + ' · ' + displayMessage(labels[d.scan.status]) + (d.stale ? tr(' · 已超过一周，建议重新扫描') : '')"
            @click="browseDrive(d.range)">{{ displayMessage(d.caption) }}<i v-if="d.stale" :aria-label="tr('已超过一周')"></i></button>
        </div>
        <span v-if="!currentDrive">{{ store.last.id<0 ? tr('{0} 个磁盘', drives.length) : displayMessage(rangeSummary(store.last.ranges)) }} · {{size(store.last.bytes)}}</span>
        <span v-if="shownScan" :title="currentDrive ? tr('状态按来源扫描统计') : undefined">{{ displayMessage(labels[shownScan.status]) }}</span>
        <button class="inv-link" @click="rangeSearch='';rangeDialog?.showModal()">{{ tr('本次范围') }}</button>
        <button v-if="store.archived" class="outline" @click="historyPoint=undefined;store.reopen(null)">{{ tr('返回最新结果') }}</button>
        <details class="result-more">
          <summary :aria-label="tr('更多扫描选项')">{{ tr('更多') }}</summary>
          <button class="inv-link" @click="rules?.showModal()">{{ tr('AI 目录发现范围') }}</button>
        </details>
      </div>
      <details class="changes-summary" :key="currentDrive?.name ?? store.last.id">
        <summary>{{ tr('空间变化与扫描统计') }}</summary>
      <ScanChanges
        v-if="store.last.id > 0"
        :key="store.last.id"
        :scan="store.last"
        :size="size"
        :label="displayMessage(rangeSummary(store.last.ranges)) || tr('扫描范围')"
      />
      <template v-else>
        <ScanChanges
          v-for="{ scan, roots } in combinedSources"
          :key="scan.id"
          :scan="scan"
          :size="size"
          :label="displayMessage(rangeSummary(scan.ranges)) || tr('扫描范围')"
          :roots="roots"
        />
      </template>
        <p v-if="shownScan">
          {{ tr('{0}排除 {1} · 跳过链接 {2} · 离线 {3} · 无法读取 {4}', store.last.id < 0 ? tr('来源扫描 · ') : "", shownScan.excluded, shownScan.links, shownScan.offline, shownScan.errors) }}
        </p>
        <small>{{ tr('逻辑大小按路径累计，硬链接可能重复计入。') }}</small>
        <p v-if="!currentDrive">{{ tr('扫描文件总数 ') }}{{store.last.files.toLocaleString(language())}}{{ tr(' · 扫描逻辑总量 ') }}{{size(store.last.bytes)}} <span v-if="store.last.allocated!=null">{{ tr(' · 扫描分配空间 {0}', size(store.last.allocated)) }}</span></p>
      </details>
      <dialog
        ref="rangeDialog"
        class="inv-dialog range-detail"
        aria-labelledby="range-title"
      >
        <h2 id="range-title">{{ tr('本次扫描范围') }}</h2>
        <input
          v-if="(store.last.ranges?.length ?? 0) > 5"
          type="search"
          v-model="rangeSearch"
          :placeholder="tr('搜索目录名称或路径')"
          :aria-label="tr('搜索扫描范围')"
        />
        <ul v-if="visibleRanges.length">
          <li v-for="r in visibleRanges" :key="r"><FolderOpen />{{ r }}</li>
        </ul>
        <p v-else>{{ rangeSearch ? tr('没有匹配的路径') : tr('未记录范围') }}</p>
        <p>
          {{ tr('{0}排除 {1} · 跳过链接 {2} · 离线 {3} · 无法读取 {4}', currentDrive ? tr('来源扫描 · ') : "", shownScan?.excluded, shownScan?.links, shownScan?.offline, shownScan?.errors) }}
        </p>
        <p v-if="store.last.quick">{{ tr('未读取文件内容，未核实分配空间。') }}</p>
        <button class="primary" @click="rangeDialog?.close()">{{ tr('知道了') }}</button>
      </dialog>
      <ScanCatalog
        ref="catalogPanel"
        :issue="resultIssue"
        :key="catalogId"
        :id="catalogId ?? store.last.id"
        :size="size"
        @settings="
          modelSettings = true;
          settings = true;
        "
        @tab="category = $event"
        @quick="section = 'cleanup'"
        @models="modelFiles"
        @scope="scopePanel"
        @saved="scopePanel"
      />
      <div v-show="category === 'map'">
        <section class="inventory-results">
          <p v-if="store.modelsOnly" class="meta">{{ tr(' 按相对路径、扩展名和大小筛选，包含下载片段、停用文件和缓存候选。精度来自文件名，未解析模型张量。模型驻留和推理活动未知。 ') }}</p>
          <ScanTreemap
            :key="store.last.id"
            :id="store.last.id"
            :size="size"
            v-model:ranking="ranking"
            @select="selection = $event"
          >
            <template #controls>
              <div class="result-controls">
                <button
                  class="model-filter"
                  data-model-filter
                  :aria-pressed="store.modelsOnly"
                  @click="store.showModels(!store.modelsOnly)"
                >
                  <ListFilter />{{ tr('只看模型候选 ') }}</button>
                <button
                  v-if="!store.archived && store.last.available !== false"
                  class="model-filter"
                  data-check-files
                  :aria-expanded="duplicatePanel"
                  @click="duplicatePanel = !duplicatePanel"
                >
                  <CopyCheck />{{ tr('查重复文件 ') }}</button>
                <div class="search">
                  <Search /><input
                    data-filter
                    v-model="store.filter"
                    type="search"
                    :placeholder="tr('搜索当前目录')"
                    :aria-label="tr('搜索文件')"
                  /><button
                    v-if="store.filter"
                    type="button"
                    class="inv-link"
                    :aria-label="tr('清除搜索')"
                    @click="store.filter = ''"
                  >
                    <X />
                  </button>
                </div>
              </div>
            </template>
            <template #duplicates>
              <DuplicateCheck
                v-if="duplicatePanel && !store.archived"
                :id="store.last.id"
                :folder="store.mapDirs.join('\\')"
                :models="store.modelsOnly"
                :partial="store.last.status === 'partial'"
                :size="size"
                @close="duplicatePanel = false"
              />
            </template>
          </ScanTreemap>
          <details class="scan-extra" v-if="!store.archived && store.latest"><summary>{{ tr('分析最近一次扫描') }}</summary>
        <small v-if="store.last.id < 0"
          >{{ tr('以下整次扫描分析仅针对最近扫描的范围 {0}。', displayMessage(rangeSummary(store.latest?.ranges))) }}</small
        >
        <ExplainScan
          v-if="!store.archived && store.latest"
          :key="store.last.id"
          :id="store.latest.id"
          :started="store.latest.started"
          :status="store.latest.status"
        />
        <p class="meta" v-if="store.last.mft_directories != null">
          <template v-if="store.last.mft_directories">{{ tr(' MFT 索引覆盖 {0} 个目录 ', store.last.mft_directories) }}</template>
          <template v-else-if="store.last.journal_directories != null">{{ tr(' 已用 USN 更新本地索引 ') }}</template>
          <template v-else>{{ tr('未使用 MFT，已按普通权限盘点') }}</template>
        </p>
        <p class="meta" v-if="store.last.journal_directories != null">{{ tr(' NTFS 变更日志 · 本次枚举 {0} 个目录 ', store.last.journal_directories) }}</p>
        <p class="meta" v-if="store.last.usn_checked">{{ tr(' 已核对 {0} 个文件的 USN，复用 {1} 个哈希 ', store.last.usn_checked, store.last.reused) }}</p>
          </details>
          <SpaceDetails
            :key="selection?.path"
            v-if="selection"
            v-bind="selection"
            :id="store.last.id"
            :size="size"
            @close="selection = undefined"
            @scope="
              selection = undefined;
              scopePanel();
            "
            @settings="
              selection = undefined;
              modelSettings = true;
              settings = true;
            "
          />
          <div class="space-files" v-show="!ranking">
            <ModelReview
              v-if="store.modelsOnly && !store.archived"
              :key="
                [store.last.id, store.files.map((f) => f.entry).join(',')].join(
                  ':',
                )
              "
              :id="store.last.id"
              :files="store.files"
            />
            <p v-if="store.modelsOnly" class="meta">{{ tr(' 按当前扫描的相对路径、扩展名和大小筛选。精度来自文件名，未解析模型张量。 ') }}</p>
            <table>
              <thead>
                <tr>
                  <th>{{ tr('相对路径') }}</th>
                  <th>{{ tr('分类') }}</th>
                  <th v-if="store.modelsOnly">{{ tr('标注精度') }}</th>
                  <th>{{ tr('逻辑大小') }}</th>
                  <th v-if="!store.last.quick">{{ tr('分配空间') }}</th>
                  <th>{{ tr('操作') }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="file in store.files" :key="file.path">
                  <td :title="file.path">
                    <div class="name">
                      <Files /><span>{{ file.path }}</span>
                    </div>
                  </td>
                  <td>
                    {{ displayMessage(labels[file.category]) }}
                  </td>
                  <td v-if="store.modelsOnly">
                    {{ file.precision || tr('未知') }}
                  </td>
                  <td>{{ size(file.bytes) }}</td>
                  <td v-if="!store.last.quick">{{ size(file.allocated) }}</td>
                  <td>
                    <div class="result-actions">
                      <button
                        :title="tr('详情')"
                        :aria-label="tr('详情')"
                        @click="
                          selection = {
                            path: file.path,
                            bytes: file.bytes,
                            folder: false,
                            ask: false,
                          }
                        "
                      >
                        <Info />
                      </button>
                      <AskIcon
                        v-if="!store.archived"
                        @click="
                          selection = {
                            path: file.path,
                            bytes: file.bytes,
                            folder: false,
                            ask: true,
                          }
                        "
                      />
                      <FolderButton
                        :id="store.last.id"
                        :path="file.path"
                        :folder="false"
                      />
                    </div>
                    <FileReview
                      :id="store.last.id"
                      :file="file"
                      :readonly="
                        !!store.last.quick ||
                        store.archived ||
                        (store.last.ranges?.length ?? 0) > 1
                      "
                    />
                  </td>
                </tr>
              </tbody>
            </table>
            <p class="meta" v-if="!store.files.length">{{ tr('当前页没有匹配文件。') }}</p>
            <footer>
              <button
                :aria-label="tr('上一页')"
                :disabled="!store.offset"
                @click="store.load(store.offset - 50)"
              >
                <ChevronLeft /></button
              >{{ tr('第 ') }}{{ 1 + store.offset / 50 }}{{ tr(' 页') }}<button
                :aria-label="tr('下一页')"
                :disabled="!store.more"
                @click="store.load(store.offset + 50)"
              >
                <ChevronRight />
              </button>
            </footer>
          </div>
        </section>
      </div>
    </div>
    <section class="empty" v-else-if="store.state.busy">
      <FolderSearch />
      <h2>{{ store.state.busy ? tr('等待扫描完成') : tr('还没有盘点结果') }}</h2>
      <span>{{ tr('文件保留在原位置。关闭窗口后，扫描会在托盘中继续。') }}</span>
    </section>
  </main>
  <DeskPanel ref="panel" @tasks="showTasks" />
</template>

<style scoped>
main.inventory-view:has(.inv-tabs){padding-top:24px}
main.inventory-view:has(.inv-tabs)>header{margin-bottom:10px;min-height:60px}
main.inventory-view .inv-tabs{margin-bottom:14px}
.result-summary,.drive-history{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.result-summary{font-size:14px;gap:12px;color:#625b72}
.drive-history{background:#ece8f5;padding:4px;border-radius:12px;gap:2px;max-width:100%}
.drive-history button{min-width:46px;justify-content:center;padding:6px 12px;color:#42395b;gap:5px}
.drive-history button[aria-pressed=false]:hover{background:#fff9}
.drive-history button[aria-pressed="true"] {background:#6242b5;color:white}
.drive-history i{width:7px;height:7px;background:#f39227;border-radius:50%}
.changes-summary,.result-more,.scan-extra{font-size:14px;color:#574b72}
.changes-summary{margin:8px 0 12px}
.scan-extra{margin:14px 0}
.result-summary summary,.changes-summary summary,.scan-extra summary{cursor:pointer}
.result-summary .inv-link {padding:5px}
</style>
