<script setup lang="ts">
import Feedback from "./Feedback.vue";
import {cacheError,cacheResult} from "./cacheFeedback";
import CleanupResult, {
  fileReceipt,
  type Outcome,
  type Receipt,
} from "./CleanupResult.vue";
const receipt = ref<Receipt>();
import {
  computed,
  ref,
  watch,
  onBeforeUnmount,
  onMounted,
  reactive,
} from "vue";
import { invoke, Channel } from "@tauri-apps/api/core";
import { ChevronRight, ShieldCheck, CheckCircle, RefreshCw } from "@lucide/vue";
const props = defineProps<{
  recent: boolean;
  days: number;
  disabled: boolean;
  scanId?: number;
  project?: { id: number; index: number; path: string };
  draft?: {
    wanted: string[];
    choices: Record<string, boolean>;
    tickets: Record<string, string>;
    expanded: Record<string, boolean>;
  };
}>();
const emit = defineEmits<{
  lock: [boolean];
  unfocus: [];
  finished: [];
  prepare: [];
}>();
type FileRow = {
  relative: string;
  entry: number;
  bytes: number;
  kind: string;
  created_seconds: number | null;
  idle_seconds: number | null;
};
type Cache = {
  files: number;
  bytes: number;
  tool_found: boolean;
  unavailable: boolean;
  skipped: number;
  truncated: boolean;
};
type Preview = {
  files: { number: number; rows: FileRow[] } | null;
  page?: {
    more: boolean;
    visited: number;
    skipped: [string, string, number | null][];
  } | null;
  caches: [string, Cache | null, boolean][];
};
type Resource = {
  kind: string;
  name: string;
  id: string;
  eligible: boolean;
  protected: boolean;
  size: string;
};
type Docker = [number, { rows: Resource[]; totals: string[][] }];
const eraseTrees = ref(false);
const targetIds = ref<number[]>([]);
type Batch = {
  targets?: {
    path: string;
    bytes: number;
    partial: boolean;
    selectable: boolean;
  }[];
  docker?: Docker;
  revision: number;
  partial: boolean;
  outputs: (Omit<FileRow, "relative" | "entry"> & {
    path: string;
    root: string;
  })[];
  trees: {
    path: string;
    main: string;
    branch: string;
    bytes?: number | null;
    incomplete?: boolean;
    locked: boolean;
  }[];
};
const batch = ref<Batch>();
const allowUnmerged = ref(false);
const draft = reactive(
  props.draft ?? {
    wanted: ["files"],
    choices: {} as Record<string, boolean>,
    tickets: {} as Record<string, string>,
    expanded: {} as Record<string, boolean>,
  },
);
const groups = [
  {
    id: "files",
    name: "临时文件与日志",
    help: "当前用户 Temp 顶层 · 按时间筛选，默认隔离，可恢复",
  },
  {
    id: "artifacts",
    name: "项目构建产物",
    help: "按目录删除 target 构建产物，或按时间隔离零散文件",
  },
  {
    id: "custom",
    name: "自定义临时文件",
    help: "仅检查清理白名单目录顶层，常用扫描目录不会自动加入",
  },
  {
    id: "ai",
    name: "AI 遗留文件",
    help: "本机 AI 工具临时与缓存目录中的日志和临时文件 · 不含会话和配置",
  },
  {
    id: "build",
    name: "Docker 构建缓存",
    help: "仅清理超过所选天数未使用的构建缓存",
  },
  {
    id: "trees",
    name: "Git 工作树",
    help: "汇总已扫描仓库的当前登记 · 按占用排序，可永久删除或暂存",
  },
  {
    id: "tools",
    name: "开发工具缓存",
    help: "uv、pip、npm、pnpm · 按工具维护整个默认缓存，不限时间",
  },
  {
    id: "images",
    name: "未引用的 Docker 镜像",
    help: "不限时间 · 跳过有引用、受保护或身份不明确的镜像",
  },
];
const tools: Record<string, string> = {
  uv: "清理未使用项",
  pip: "清空整个默认缓存",
  npm: "校验并回收",
  pnpm: "清理未引用项",
};
const wanted = computed({
    get: () => draft.wanted,
    set: (v: string[]) => (draft.wanted = v),
  }),
  pending = ref(false),
  review = ref(false),
  running = ref(false);
const report = ref<Preview>(),
  docker = ref<Docker>(),
  issues = ref<string[]>([]),
  results = ref<string[]>([]);
const filePage = ref(0),
  skipPage = ref(0);
const pageSize = 50;
const reasonNames: Record<string, string> = {
  busy: "正被占用",
  denied: "无访问权限",
  missing: "已移走或不存在",
  unreadable: "无法读取",
};
const skipped = computed(() => report.value?.page?.skipped ?? []);
const skippedSummary = computed(() => {
  const counts = new Map<string, number>();
  let bytes = 0,
    unknown = 0;
  for (const [, reason, n] of skipped.value) {
    counts.set(reason, (counts.get(reason) ?? 0) + 1);
    if (n == null) unknown++;
    else bytes += n;
  }
  return (
    [...counts]
      .map(([key, n]) => reasonNames[key] + " " + n + " 项")
      .join("、") +
    " · 已知大小 " +
    size(bytes) +
    (unknown ? "，另有 " + unknown + " 项大小未知" : "")
  );
});
const selected = ref<string[]>([]),
  permanent = ref(false),
  expired = ref(false);
const size = (n: number) =>
  n >= 1073741824
    ? (n / 1073741824).toFixed(2) + " GiB"
    : n >= 1048576
      ? (n / 1048576).toFixed(1) + " MiB"
      : n >= 1024
        ? (n / 1024).toFixed(1) + " KiB"
        : n + " B";
const matches = (f: Pick<FileRow, "idle_seconds" | "created_seconds">) =>
  !props.days ||
  (props.recent
    ? !props.days ||
      (f.created_seconds != null && f.created_seconds <= props.days * 86400)
    : f.idle_seconds != null && f.idle_seconds > props.days * 86400);
type Item = {
  key: string;
  label: string;
  note: string;
  bytes?: number;
  index?: number;
  low?: boolean;
  blocked?: boolean;
  tree?: boolean;
};
const sections = computed(() =>
  groups
    .filter(
      (g) =>
        wanted.value.includes(g.id) &&
        !(g.id === "build" && (props.recent || !props.days)),
    )
    .map((g) => {
      const items: Item[] = [];
      const rows = docker.value?.[1].rows ?? [];
      let empty = "没有符合条件的项目";
      if (g.id === "files") {
        if (!report.value?.files) empty = "未完成检查，未选入";
        for (const f of report.value?.files?.rows ?? [])
          if (matches(f))
            items.push({
              key: "f:" + f.relative,
              index: f.entry,
              label: f.relative,
              note:
                size(f.bytes) +
                (f.bytes === 0
                  ? " · 空文件，默认不选"
                  : f.bytes >= 64 * 1024 * 1024
                    ? " · 大文件"
                    : "") +
                (f.kind === "low" ? " · 可选永久清除" : " · 仅可隔离"),
              bytes: f.bytes,
              low: f.kind === "low",
            });
      } else if (g.id === "artifacts" || g.id === "ai" || g.id === "custom") {
        if (g.id === "custom")
          empty = "没有符合条件的文件，可在保护清单中添加白名单";
        if (!batch.value) empty = "尚未核对，请检查项目或指定仓库";
        batch.value?.outputs.forEach((f, index) => {
          if (f.kind === g.id && matches(f))
            items.push({
              index,
              key: "o:" + f.path,
              label: f.path,
              note: size(f.bytes) + " · 隔离后恢复根目录 " + f.root,
              bytes: f.bytes,
            });
        });
      } else if (g.id === "trees") {
        empty = "未发现附加工作树，可指定 Git 主仓库重新检查";
        batch.value?.trees.forEach((t, index) =>
          items.push({
            index,
            key: "w:" + t.path,
            label: t.path,
            bytes: t.bytes ?? 0,
            note:
              (t.bytes == null
                ? "未能核实位置"
                : size(t.bytes) + (t.incomplete ? "（部分统计）" : "")) +
              " · " +
              t.branch +
              " · " +
              (t.locked
                ? "Git 已锁定"
                : "仅限已停用的干净工作树，执行前逐棵核验"),
            tree: true,
            blocked: t.locked || t.bytes === null,
          }),
        );
      } else if (g.id === "tools") {
        for (const [name, p, allowed] of report.value?.caches ?? []) {
          const reason = !p
            ? "无法核对"
            : p.unavailable
              ? "默认目录不可用"
              : !allowed
                ? "保护或排除规则限制"
                : !p.tool_found
                  ? "未找到工具"
                  : p.skipped || p.truncated
                    ? "仅部分可读"
                    : !p.files
                      ? "缓存为空"
                      : "";
          items.push({
            key: "t" + name,
            label: name + " · " + tools[name],
            note:
              (p && !p.unavailable
                ? "约 " + size(p.bytes) + " · " + p.files + " 个文件"
                : "") + (reason ? " · " + reason : ""),
            bytes: p?.bytes,
            blocked: !!reason,
          });
        }
      } else if (!docker.value) empty = "未读取 Docker，未选入";
      else if (g.id === "build") {
        const line = docker.value[1].totals.find((t) => t[0] === "Build Cache");
        if (line && Number(line[1]) > 0)
          items.push({
            key: "build:" + props.days,
            label: "超过 " + props.days + " 天未使用",
            note: "缓存总量 " + line[2] + " · 实际回收量由 Docker 决定",
          });
      } else {
        rows.forEach((r, index) => {
          if (
            r.kind === "image" &&
            r.eligible &&
            !r.protected &&
            rows.filter((x) => x.kind === "image" && x.id === r.id).length === 1
          )
            items.push({
              key: "i:" + r.id,
              index,
              label: r.name,
              note: r.size + " · " + r.id.slice(0, 19),
            });
        });
      }
      return {
        ...g,
        items,
        empty,
        hint:
          g.id === "build"
            ? items[0]?.label
            : g.id === "trees"
              ? "已统计占用 " +
                size(items.reduce((n, i) => n + (i.bytes ?? 0), 0))
              : g.id === "images"
                ? items.length + " 个无引用镜像"
                : (g.id === "tools" ? "缓存占用（非预计释放）" : "可隔离 ") +
                  size(
                    items
                      .filter((i) => !i.blocked)
                      .reduce((n, i) => n + (i.bytes ?? 0), 0),
                  ),
        available: items.filter((i) => !i.blocked),
      };
    }),
);
const selectedKeys = computed(() => new Set(selected.value));
const chosen = computed(() =>
  sections.value.flatMap((g) =>
    g.items.filter((i) => !i.blocked && selectedKeys.value.has(i.key)),
  ),
);
const targets = computed(() => batch.value?.targets ?? []);
const targetProjects = computed(() => {
  const projects = new Map<
    string,
    {
      path: string;
      bytes: number;
      items: { row: (typeof targets.value)[number]; id: number }[];
    }
  >();
  targets.value.forEach((row, id) => {
    const path = row.path
      .replace(/^\\\\\?\\/, "")
      .replace(/\\target(?:\\.*| · 顶层文件)$/i, "");
    const project = projects.get(path) ?? {
      path,
      bytes: 0,
      items: [] as { row: typeof row; id: number }[],
    };
    project.bytes += row.bytes;
    project.items.push({ row, id });
    projects.set(path, project);
  });
  return [...projects.values()].sort((a, b) => b.bytes - a.bytes);
});
const targetSize = computed(() =>
  targets.value.reduce((sum, r) => sum + r.bytes, 0),
);
const overlap = computed(() =>
  chosen.value.some(
    (i) =>
      i.key.startsWith("o:") &&
      targetIds.value.some((id) =>
        i.label
          .toLowerCase()
          .replace(/^\\\\\?\\/, "")
          .startsWith(
            targets.value[id].path.toLowerCase().replace(/^\\\\\?\\/, "") +
              "\\",
          ),
      ),
  ),
);
const countSelected = computed(
  () => chosen.value.length + targetIds.value.length,
);
const outputs = computed(() =>
  chosen.value.filter((i) => i.key.startsWith("o:")),
);
const trees = computed(() => chosen.value.filter((i) => i.tree));

const files = computed(() => chosen.value.filter((i) => i.key.startsWith("f")));
const canDelete = computed(
  () => files.value.length > 0 && files.value.every((i) => i.low),
);
const irreversible = computed(
  () =>
    permanent.value ||
    chosen.value.length >
      files.value.length + outputs.value.length + trees.value.length,
);
const amount = computed(() =>
  size(files.value.reduce((n, i) => n + (i.bytes ?? 0), 0)),
);
const resultDetails = ref<HTMLElement>();
const previewFailed = computed(() => !pending.value && !review.value && issues.value.length > 0);
const completed = ref(false);
const resultSummary = computed(() => {
  const r = receipt.value;
  if (r && (r.skipped || r.failed))
    return "跳过 " + r.skipped + " 项，失败或未确认 " + r.failed + " 项。请核对明细。";
  return completed.value ? undefined : "请先查看明细，确认已执行和未完成的项目。";
});
function showDetails() {
  const el = resultDetails.value;
  const log = el?.parentElement?.querySelector<HTMLDetailsElement>(".result-log");
  if (log) log.open = true;
  el?.focus({ preventScroll: true });
  el?.scrollIntoView?.({ block: "center" });
}
const step = ref("");
const progress = ref("");
let touchedFiles = false;
let epoch = 0,
  timer = 0;
function cancelRead() {
  if (!pending.value || running.value) return;
  clear();
  pending.value = false;
  emit("lock", false);
  issues.value = ["已取消预览，没有执行清理。"];
}
function clear() {
  if (pending.value) {
    void invoke("clear_installed").catch(() => {});
    void invoke("close_docker").catch(() => {});
  }
  epoch++;
  clearTimeout(timer);
  clearTimeout(debounce);
  if (report.value?.files)
    void invoke("cleanup_discard", { number: report.value.files.number }).catch(
      () => {},
    );
  if (docker.value) void invoke("close_docker").catch(() => {});
  touchedFiles = false;
  filePage.value = skipPage.value = 0;
  report.value = undefined;
  docker.value = undefined;
  targetIds.value = [];
  batch.value = undefined;
  review.value = false;
  selected.value = [];
  expired.value = false;
  eraseTrees.value = false;
  allowUnmerged.value = false;
  permanent.value = false;
  issues.value = [];
}
defineExpose({
  reset: clear,
  // Leaving the preview path should not discard a completed review or interrupt an active operation.
  cancelScheduledPreview: () => clearTimeout(debounce),
});
function hide() {
  if (document.hidden && !running.value) {
    const interrupted = pending.value || review.value;
    const previous = issues.value;
    clear();
    issues.value = interrupted ? ["已取消预览。返回窗口后请重新检查。"] : previous;
    pending.value = false;
    emit("lock", false);
  }
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", hide);
  clear();
});
const whole = (id: string) => ["trees", "tools", "images"].includes(id);
function restoreSelection(complete = false) {
  eraseTrees.value = false;
  allowUnmerged.value = false;
  permanent.value = false;
  selected.value = sections.value.flatMap((g) =>
    g.items
      .filter(
        (i) =>
          !i.blocked &&
          (draft.choices[i.key] ??
            (g.id === "files" &&
              g.items.length <= pageSize &&
              (complete || !pending.value) &&
              !touchedFiles &&
              !!i.bytes)),
      )
      .slice(0, g.id === "files" ? undefined : 20)
      .map((i) => i.key),
  );
}
function pick(items: Item[], on: boolean) {
  if (items[0]?.key.startsWith("f:")) touchedFiles = true;
  let count = 0;
  for (const i of items)
    if (!i.blocked)
      draft.choices[i.key] =
        on &&
        (i.key.startsWith("f:") ||
          count++ < 20 - (i.tree ? targetIds.value.length : 0));
  restoreSelection();
}
function toggleItem(i: Item, on: boolean) {
  if (i.key.startsWith("f:") && !touchedFiles) {
    touchedFiles = true;
    for (const key of selected.value)
      if (key.startsWith("f:")) draft.choices[key] = true;
  }
  draft.choices[i.key] = on;
  eraseTrees.value = false;
  allowUnmerged.value = false;
  permanent.value = false;
  selected.value = on
    ? [...selected.value, i.key]
    : selected.value.filter((k) => k !== i.key);
}
function reset() {
  emit("unfocus");
  draft.choices = {};
  draft.wanted = ["files"];
  draft.tickets = {};
  draft.expanded = {};
  clear();
  void preview();
}
watch(
  () => [props.recent, props.days],
  () => {
    if (running.value) return;
    filePage.value = 0;
    for (const key in draft.choices)
      if (!key.startsWith("f:") && !key.startsWith("o:"))
        delete draft.choices[key];
    restoreSelection();
  },
);
let debounce = 0;
function schedule() {
  clearTimeout(debounce);
  if (!wanted.value.length) {
    clear();
    return;
  }
  debounce = window.setTimeout(() => void preview(), 250);
}
onBeforeUnmount(() => clearTimeout(debounce));
onMounted(() => {
  if (props.draft && wanted.value.every((k) => k === "files" || k === "tools"))
    schedule();
});
function changeGroup(id: string, on: boolean) {
  wanted.value = on
    ? [...wanted.value, id]
    : wanted.value.filter((k) => k !== id);
  if (!on) {
    restoreSelection();
    if (
      !review.value &&
      wanted.value.every((k) => k === "files" || k === "tools")
    )
      schedule();
    return;
  }
  if (
    review.value &&
    ((id === "files" && report.value?.files) ||
      (id === "tools" && report.value?.caches.length) ||
      (id === "images" && docker.value) ||
      (id === "build" && docker.value))
  ) {
    restoreSelection();
    return;
  }
  if (wanted.value.some((k) => !["files", "tools"].includes(k))) {
    clear();
    return;
  }
  schedule();
}
async function preview(pickRepo = false) {
  clearTimeout(debounce);
  if (pickRepo) emit("unfocus");
  if (
    pickRepo &&
    !wanted.value.includes("artifacts") &&
    !wanted.value.includes("trees")
  )
    wanted.value = [...wanted.value, "artifacts", "trees"];
  if (pending.value || running.value || props.disabled || !wanted.value.length)
    return;
  clear();
  results.value = [];
  receipt.value = undefined;
  emit("prepare");
  emit("lock", true);
  pending.value = true;
  const n = epoch,
    has = (key: string) => wanted.value.includes(key);
  try {
    if (has("files") || has("tools")) {
      try {
        step.value = "正在检查本机文件和缓存…";
        const p = await invoke<Preview | null>("quick_inventory", {
          files: has("files"),
          tools: has("tools"),
        });
        if (n !== epoch) {
          if (p?.files)
            void invoke("cleanup_discard", { number: p.files.number });
          return;
        }
        if (!p) {
          issues.value.push("已取消本机检查。");
          return;
        }
        report.value = p;
        if (has("files") && !p.files)
          issues.value.push("无法读取当前用户的 Temp 目录，未检查临时文件。");
        while (report.value?.page?.more && p.files) {
          review.value = true;
          if (!touchedFiles) restoreSelection();
          step.value =
            "已检查 " +
            report.value.page.visited.toLocaleString() +
            " 个目录项";
          const number = p.files.number;
          const next = await invoke<Preview>("quick_inventory", {
            files: true,
            tools: false,
            resume: number,
          });
          if (n !== epoch) {
            void invoke("cleanup_discard", { number }).catch(() => {});
            return;
          }
          if (
            !next?.page ||
            next.files?.number !== number ||
            !report.value?.files
          )
            throw Error("expired");
          report.value.files.rows.push(...next.files.rows);
          report.value.page.skipped.push(...next.page.skipped);
          report.value.page.visited = next.page.visited;
          report.value.page.more = next.page.more;
        }
      } catch {
        if (n !== epoch) return;
        if (report.value?.page?.more) {
          cancelRead();
          issues.value = [];
          issues.value.push("临时文件检查中断，请重新检查。");
          return;
        }
        issues.value.push("本机检查未完成，请确认没有其他扫描正在运行。");
      }
    }
    const sources =
      has("artifacts") || has("ai") || has("custom") || has("trees");
    const includeDocker = !!(
      has("images") ||
      (has("build") && !props.recent && props.days)
    );
    if (sources) {
      step.value = "正在检查项目与 AI 遗留文件…";
      try {
        const data = await invoke<Batch | null>("quick_sources", {
          id: props.project?.id ?? props.scanId ?? null,
          position: pickRepo ? null : (props.project?.index ?? null),
          projects: has("artifacts"),
          agents: has("ai"),
          custom: has("custom"),
          trees: has("trees"),
          pick: pickRepo,
          docker: includeDocker,
        });
        if (n !== epoch) return;
        if (data) {
          batch.value = data;
          if (includeDocker) {
            docker.value = data.docker;
            if (!docker.value)
              issues.value.push(
                "Docker 未读取，请检查 Docker Desktop 是否已启动。",
              );
          }
          if (data.partial)
            issues.value.push("部分位置不可读或已达检查上限，结果不完整。");
        } else issues.value.push("已取消项目与 AI 检查。");
      } catch {
        if (n !== epoch) return;
        issues.value.push("未能核对项目，请指定主仓库重试。");
      }
    }
    if (includeDocker && !sources) {
      try {
        step.value = "正在核对本机 Docker 资源…";
        const d = await invoke<Docker | null>("read_docker");
        if (n !== epoch) return;
        if (d) docker.value = d;
        else issues.value.push("未读取 Docker。");
      } catch {
        if (n !== epoch) return;
        issues.value.push(
          "无法读取 Docker，请检查 Docker Desktop 是否已启动。",
        );
      }
    }
    if (!report.value && !docker.value && !batch.value) return;
    review.value = true;
    restoreSelection(true);
    timer = window.setTimeout(
      () => (expired.value = true),
      docker.value ? 115000 : 270000,
    );
  } finally {
    if (n === epoch) {
      pending.value = false;
      emit("lock", false);
    }
  }
}
async function execute() {
  if (
    !review.value ||
    pending.value ||
    overlap.value ||
    !countSelected.value ||
    expired.value ||
    running.value ||
    props.disabled ||
    (permanent.value && !canDelete.value)
  )
    return;
  clearTimeout(debounce);
  const n = epoch;
  running.value = true;
  completed.value = false;
  emit("lock", true);
  results.value = [];
  receipt.value = undefined;
  const log = (s: string) => {
    if (n === epoch) results.value.push(s);
  };
  clearTimeout(timer);
  const live = () => n === epoch && !document.hidden && !expired.value;
  progress.value = "";
  try {
    const channel =
      files.value.length > pageSize
        ? new Channel<[number, number]>()
        : undefined;
    if (channel)
      channel.onmessage = ([done, total]) => {
        if (n === epoch)
          progress.value =
            done === total ? "" : "正在处理临时文件 " + done + " / " + total;
      };
    const local = trees.value.filter((t) => !draft.tickets[t.key]?.trim());
    const combined =
      permanent.value && (local.length > 0 || targetIds.value.length > 0);
    if (!combined && files.value.length && live()) {
      const entries = files.value.map((i) => i.index);
      const outcome = await invoke<Outcome<number> | null>("cleanup_hold", {
        number: report.value!.files!.number,
        entries,
        ...(channel ? { progress: channel } : {}),
        ...(permanent.value ? { permanent: true } : {}),
      });
      if (!outcome) {
        log("临时文件操作已取消。");
        return;
      }
      const blocked = outcome.items;
      if (permanent.value) receipt.value = fileReceipt(entries.length, outcome);
      else
        log(
          "已隔离" +
            " " +
            (entries.length - blocked.length) +
            " 项 · 未确认 " +
            blocked.length +
            " 项",
        );
      if (blocked.length) {
        const failed = new Set(blocked);
        for (const file of files.value)
          if (failed.has(file.index!)) log("未确认 · " + file.label);
        return;
      }
    }
    if (outputs.value.length && live() && batch.value) {
      const failed = await invoke<number[] | null>("quick_outputs", {
        revision: batch.value.revision,
        indices: outputs.value.map((i) => i.index),
      });
      if (!failed) {
        log("已取消文件隔离");
        return;
      }
      log(
        "所选文件 · 已隔离 " + (outputs.value.length - failed.length) + " 项",
      );
      if (failed.length) {
        for (const i of outputs.value)
          if (failed.includes(i.index!))
            log("未隔离，文件已变化、受保护或被占用 · " + i.label);
        return;
      }
    }

    if ((local.length || targetIds.value.length) && batch.value && live()) {
      const outcome = await invoke<Outcome<boolean> | null>(
        "quick_local_trees",
        {
          revision: batch.value.revision,
          indices: local.map((t) => t.index),
          allowUnmerged: allowUnmerged.value,
          ...(combined
            ? {
                ...(channel ? { progress: channel } : {}),
                lowFiles: [
                  report.value!.files!.number,
                  files.value.map((i) => i.index),
                ],
              }
            : {}),
          ...(eraseTrees.value ? { permanent: true } : {}),
          ...(targetIds.value.length ? { targets: targetIds.value } : {}),
        },
      );
      if (!outcome) {
        log("已取消目录操作");
        return;
      }
      const done = outcome.items;
      const end = local.length + targetIds.value.length;
      if (eraseTrees.value || targetIds.value.length || combined) {
        receipt.value = {
          files: done.slice(end).filter(Boolean).length,
          folders: done
            .slice(eraseTrees.value ? 0 : local.length, end)
            .filter(Boolean).length,
          skipped: outcome.skipped,
          failed: done.filter((v) => !v).length - outcome.skipped,
          delta: outcome.free_delta,
        };
      }
      local.forEach((t, i) =>
        log(
          t.label +
            (done[i]
              ? eraseTrees.value
                ? " · 已永久删除，分支已保留"
                : " · 已暂存"
              : " · 操作未完成，请核对修改、分支、保护及委托状态"),
        ),
      );
      targetIds.value.forEach((id, i) =>
        log(
          targets.value[id].path +
            (done[local.length + i]
              ? " · 已永久删除"
              : " · 删除未完成，请复查目录变化或占用"),
        ),
      );
      if (combined)
        files.value.forEach((f, i) =>
          log(
            f.label +
              (done[local.length + targetIds.value.length + i]
                ? " · 已永久删除"
                : " · 未确认删除"),
          ),
        );
      if (
        done.length !==
          local.length +
            targetIds.value.length +
            (combined ? files.value.length : 0) ||
        done.some((v) => !v)
      )
        return;
    }
    for (const t of trees.value.filter((t) => draft.tickets[t.key]?.trim())) {
      if (!live() || !batch.value) return;
      const result = await invoke<number[] | null>("quick_tree", {
        revision: batch.value.revision,
        index: t.index,
        ticket: draft.tickets[t.key]?.trim() ?? "",
      }).catch(() => undefined);
      if (!result) {
        log(
          t.label +
            (result === null
              ? " · 已取消"
              : " · 未确认，请在工作树与依赖中核对交付、占用和修改状态"),
        );
        return;
      }
      log(
        t.label + " · 已暂存 " + result[0] + " 个文件，可在工作树与依赖中恢复",
      );
    }
    if (docker.value && live()) {
      const images = chosen.value.filter((i) => i.key.startsWith("i")),
        build = selected.value.includes("build:" + props.days);
      const labels = [
        ...(build ? ["构建缓存"] : []),
        ...images.map((i) => i.label),
      ];
      if (labels.length) {
        const done = await invoke<string[]>("quick_docker", {
          generation: docker.value[0],
          images: images.map((i) => i.index),
          days: build ? props.days : null,
        });
        for (const [i, label] of labels.entries()) {
          const ok = done[i] === (build && i === 0 ? "pruned" : "removed");
          log(
            label +
              " · " +
              (ok ? "已处理" : done[i] === "cancelled" ? "已取消" : "未确认"),
          );
          if (!ok) return;
        }
      }
    }
    for (const item of chosen.value.filter((i) => i.key.startsWith("t"))) {
      if (!live()) return;
      const kind = item.key.slice(1);
      const r = await invoke<{
        code: number;
        before: number;
        after: number | null;
      } | null>("cache_apply", { kind }).catch((e)=>{log(kind+" · "+cacheError(e));return undefined});
      if(r===undefined)return;
      log(kind+" · "+cacheResult(r));
      if (!r || r.code !== 0 || r.after == null) return;
    }
    if (live()) {
      completed.value = true;
      log(
        receipt.value
          ? "已处理选中内容。"
          : "已处理选中内容。隔离文件可在清理记录中恢复。",
      );
    }
  } catch {
    log("操作未确认。请先核对清理记录和本机状态。");
  } finally {
    progress.value = "";
    if (n === epoch) {
      if (!completed.value)
        log("已停止，后续操作未继续。");
      for (const i of chosen.value) draft.choices[i.key] = false;
      clear();
      running.value = false;
      emit("lock", false);
      emit("finished");
    }
  }
}
</script>
<template>
  <div class="plan">
    <p v-if="project" style="overflow-wrap: anywhere">
      项目范围 · {{ project.path
      }}<button
        :disabled="running || pending"
        class="inv-link"
        @click="
          clear();
          emit('unfocus');
        "
      >
        返回扫描范围
      </button>
    </p>
    <p v-if="review" class="lead">
      <ShieldCheck />清理预览 · 查看明细可逐项选择。容器和卷不会被移除。<span
        v-if="docker"
        >受保护容器
        {{
          docker[1].rows.filter((r) => r.kind === "container" && r.protected)
            .length
        }}
        个</span
      >
    </p>
    <template v-for="group in groups" :key="group.id">
      <p v-if="group.id === 'trees'" class="separate">
        单独维护 · 以下操作不受时间范围限制，需手动选择具体项目
      </p>
      <div
        class="part"
        :class="{ muted: group.id === 'build' && (recent || !days) }"
      >
        <label>
          <input
            type="checkbox"
            :data-want="group.id"
            :disabled="
              running ||
              pending ||
              disabled ||
              (group.id === 'build' && (recent || !days))
            "
            :checked="
              wanted.includes(group.id) &&
              !(group.id === 'build' && (recent || !days))
            "
            @change="
              changeGroup(group.id, ($event.target as HTMLInputElement).checked)
            "
          />
          <span
            ><b>{{ group.name }}</b
            ><small>{{
              group.id === "build" && (recent || !days)
                ? "请在长期未用中选择具体天数"
                : group.help
            }}</small></span
          >
        </label>
        <template v-if="review">
          <div
            v-for="g in sections.filter((v) => v.id === group.id)"
            :key="g.id"
            class="choices"
          >
            <template v-if="g.id === 'files' && report?.page">
              <div class="temp-info" role="status">
                {{ report.page.more ? "正在检查" : "已检查" }}
                {{ report.page.visited.toLocaleString() }} 个目录项 ·
                符合时间范围 {{ g.items.length }} 个文件，共
                {{ size(g.items.reduce((sum, i) => sum + (i.bytes ?? 0), 0)) }}
              </div>
              <details v-if="skipped.length">
                <summary>
                  <ChevronRight />跳过 {{ skipped.length }} 项（全部时间） ·
                  {{ skippedSummary }}
                </summary>
                <div class="pager" v-if="skipped.length > pageSize">
                  <button
                    class="inv-link"
                    :disabled="!skipPage"
                    @click="skipPage--"
                  >
                    上一页
                  </button>
                  {{ skipPage + 1 }} /
                  {{ Math.ceil(skipped.length / pageSize) }}
                  <button
                    class="inv-link"
                    :disabled="(skipPage + 1) * pageSize >= skipped.length"
                    @click="skipPage++"
                  >
                    下一页
                  </button>
                </div>
                <div class="scroll" :key="skipPage">
                  <div
                    class="temp-info"
                    v-for="([name, reason, n], idx) in skipped.slice(
                      skipPage * pageSize,
                      (skipPage + 1) * pageSize,
                    )"
                    :key="idx"
                  >
                    {{ name }} · {{ reasonNames[reason] }} ·
                    {{ n == null ? "大小未知" : size(n) }}
                  </div>
                </div>
              </details>
            </template>
            <template v-if="g.id === 'artifacts' && targets.length">
              <div class="summary">
                <strong
                  >target 占用 {{ size(targetSize)
                  }}{{
                    targets.some((t) => t.partial) ? "（部分统计）" : ""
                  }}</strong
                ><span>整目录永久删除 · 不限时间</span>
              </div>
              <div class="scroll">
                <details
                  v-for="(project, pos) in targetProjects"
                  :key="project.path"
                  :open="pos === 0"
                >
                  <summary style="padding: 12px 16px; overflow-wrap: anywhere">
                    {{ size(project.bytes) }} · {{ project.path }}\target
                  </summary>
                  <label v-for="{ row, id } in project.items" :key="row.path">
                    <input
                      type="checkbox"
                      v-model="targetIds"
                      :value="id"
                      :data-target="id"
                      :disabled="
                        running ||
                        !row.selectable ||
                        (!targetIds.includes(id) &&
                          targetIds.length + trees.length >= 20)
                      "
                    />
                    <span style="overflow-wrap: anywhere"
                      >{{ size(row.bytes) }} ·
                      {{ row.path.replace(/^\\\\\?\\/, "")
                      }}<small v-if="!row.selectable">{{
                        row.partial
                          ? "部分统计，含受保护或不可读内容"
                          : "仅统计，未识别为独立构建目录"
                      }}</small></span
                    >
                  </label>
                </details>
              </div>
              <small>以下是按时间筛选的零散文件，可能已计入目录占用。</small>
            </template>
            <small
              v-if="
                !g.items.length && !(g.id === 'files' && report?.page?.more)
              "
              >{{
                g.id === "artifacts" && targets.length
                  ? "没有符合时间条件的零散文件"
                  : g.empty
              }}</small
            >
            <template v-else>
              <div class="summary">
                <span
                  >{{ g.items.filter((i) => selectedKeys.has(i.key)).length }} /
                  {{ g.items.length }} 项 ·
                  {{
                    g.id === "files" && g.items.every((i) => i.bytes === 0)
                      ? "均为空文件，默认不选"
                      : g.hint
                  }}</span
                >
                <button
                  class="inv-link"
                  v-if="g.id === 'files'"
                  data-all-files
                  :disabled="running || pending || !g.available.length"
                  @click="
                    pick(
                      g.available,
                      !g.available.every((i) => selectedKeys.has(i.key)),
                    )
                  "
                >
                  {{
                    g.available.every((i) => selectedKeys.has(i.key))
                      ? "取消全选"
                      : "全选 " +
                        g.available.length +
                        " 项" +
                        (g.available.length > pageSize ? "（跨页）" : "")
                  }}
                </button>
                <button
                  v-else
                  class="inv-link"
                  :disabled="running || !g.available.length"
                  @click="
                    pick(g.items, !g.items.some((i) => selectedKeys.has(i.key)))
                  "
                >
                  {{
                    g.items.some((i) => selectedKeys.has(i.key))
                      ? "取消本类"
                      : g.items.length > 20
                        ? "选择前 20 项"
                        : "选择本类"
                  }}
                </button>
              </div>
              <details
                :open="
                  draft.expanded[g.id] ?? (whole(g.id) || g.id !== 'files')
                "
                @toggle="
                  draft.expanded[g.id] = (
                    $event.target as HTMLDetailsElement
                  ).open
                "
              >
                <summary>
                  <ChevronRight />查看明细{{
                    g.id === "files"
                      ? g.items.length > pageSize
                        ? " · 每页 50 项"
                        : ""
                      : g.items.length > 20
                        ? " · 每次清理最多 20 项"
                        : ""
                  }}
                </summary>
                <div
                  class="pager"
                  v-if="g.id === 'files' && g.items.length > pageSize"
                >
                  <button
                    class="inv-link"
                    :disabled="!filePage"
                    @click="filePage--"
                  >
                    上一页
                  </button>
                  {{ filePage + 1 }} /
                  {{ Math.ceil(g.items.length / pageSize) }}
                  <button
                    class="inv-link"
                    data-next-files
                    :disabled="(filePage + 1) * pageSize >= g.items.length"
                    @click="filePage++"
                  >
                    下一页
                  </button>
                </div>
                <div class="scroll" :key="g.id === 'files' ? filePage : g.id">
                  <div
                    v-for="i in g.id === 'files'
                      ? g.items.slice(
                          filePage * pageSize,
                          (filePage + 1) * pageSize,
                        )
                      : g.items"
                    :key="i.key"
                  >
                    <label
                      ><input
                        type="checkbox"
                        :checked="selectedKeys.has(i.key)"
                        :data-item="i.key"
                        :disabled="
                          running ||
                          i.blocked ||
                          (g.id !== 'files' &&
                            !selectedKeys.has(i.key) &&
                            g.items.filter((x) => selectedKeys.has(x.key))
                              .length +
                              (i.tree ? targetIds.length : 0) >=
                              20)
                        "
                        @change="
                          toggleItem(
                            i,
                            ($event.target as HTMLInputElement).checked,
                          )
                        "
                      />
                      <span
                        >{{ i.label }}<small>{{ i.note }}</small></span
                      ></label
                    >
                    <input
                      v-if="i.tree && selectedKeys.has(i.key)"
                      class="ticket"
                      :disabled="running"
                      v-model="draft.tickets[i.key]"
                      placeholder="仅受托工作树填写工单号"
                      aria-label="工作树工单号"
                      maxlength="60"
                    />
                  </div>
                </div>
              </details>
            </template>
          </div>
        </template></div
    ></template>
    <div class="extras">
      <button
        class="inv-link"
        :disabled="pending || running || disabled"
        @click="preview(true)"
      >
        指定项目或 Git 主仓库…
      </button>
      <button class="inv-link" :disabled="pending || running" @click="reset">
        重置选择
      </button>
    </div>
    <label v-if="trees.some((t) => !draft.tickets[t.key]?.trim())" class="hard"
      ><input
        type="checkbox"
        v-model="eraseTrees"
        :disabled="running"
        data-erase-trees
      />永久删除所选本地工作树，保留分支（不勾选则暂存，不释放空间）</label
    >
    <label v-if="trees.some((t) => !draft.tickets[t.key]?.trim())" class="hard"
      ><input
        type="checkbox"
        v-model="allowUnmerged"
        :disabled="running"
      />包括未合入 main
      的干净工作树（永久删除时也包括合并状态未知的分支）</label
    >
    <label v-if="canDelete" class="hard"
      ><input
        type="checkbox"
        v-model="permanent"
        :disabled="running"
      />永久清除所选低风险临时文件，无法恢复</label
    >
    <div v-if="!pending && (issues.length > 1 || results.length)" ref="resultDetails" tabindex="-1">
      <p v-for="s in issues" :key="s">{{ s }}</p>
      <b v-if="results.length">处理结果</b>
    </div>
    <CleanupResult v-if="receipt" :value="receipt" />
    <component
      :is="receipt && !running ? 'details' : 'div'"
      :class="{ 'result-log': receipt && !running }"
      v-if="results.length"
    >
      <summary v-if="receipt && !running">查看操作明细</summary>
      <p v-for="(s, i) in results" :key="i">
        <CheckCircle v-if="s.startsWith('已处理选中')" />{{ s }}
      </p>
    </component>
    <p v-if="overlap" class="hard">
      已选整个目录，请取消其中重复勾选的零散文件。
    </p>
    <div class="actions">
      <Feedback v-if="!pending && !running && results.length" class="plan-result"
        :tone="completed ? 'success' : 'warning'"
        :title="completed ? '已处理选中内容' : '操作已停止，请核对处理结果'"
        :detail="resultSummary">
        <button @click="showDetails">查看明细</button>
      </Feedback>
      <Feedback v-else-if="!pending && !running && issues.length" class="plan-result"
        :tone="review ? 'warning' : issues[0].startsWith('已取消') ? 'info' : 'error'"
        :urgent="previewFailed && !issues[0].startsWith('已取消')"
        :title="review ? '部分内容未能检查' : issues[0].startsWith('已取消') ? '预览已取消' : '未能生成预览，尚未清理文件'"
        :detail="issues[0]">
        <button v-if="issues.length > 1" @click="showDetails">查看 {{ issues.length }} 条详情</button>
      </Feedback>
      <div v-if="!review || pending">
        <b>{{
          pending
            ? step
            : "已选 " +
              wanted.filter((k) => k !== "build" || (!recent && !!days))
                .length +
              " 类"
        }}</b><small>只读预览，可逐项取消。</small>
      </div>
      <div v-else>
        <b>{{
          expired ? "预览已过期" : "已选 " + countSelected + " 项"
        }}</b><small v-if="files.length"
          >{{ permanent ? "永久清除" : "可恢复隔离" }} {{ amount
          }}{{ permanent ? "" : " · 不释放空间" }}</small
        ><small v-if="outputs.length"
          >其他文件隔离
          {{ size(outputs.reduce((n, i) => n + (i.bytes ?? 0), 0)) }} ·
          不释放空间</small
        >

        <small v-if="targetIds.length || eraseTrees" class="hard"
          >永久删除所选目录 ·
          请确认所选内容可以安全删除，删除后将无法恢复。</small
        >
        <small v-else-if="irreversible" class="hard"
          >缓存维护和永久移除无法撤销，实际释放量以执行结果为准。</small
        >
      </div>
      <button class="outline" v-if="pending" @click="cancelRead">
        取消检查
      </button>

      <button
        :class="review ? 'outline' : 'primary'"
        data-quick-preview
        :disabled="
          disabled ||
          running ||
          pending ||
          !wanted.some((k) => k !== 'build' || (!recent && !!days))
        "
        @click="preview()"
      >
        <RefreshCw v-if="expired" />{{
          expired || review ? "重新检查" : previewFailed ? "重新预览" : "预览清理"
        }}
      </button>
      <button
        v-if="review && !expired && !pending"
        class="primary"
        data-quick-run
        :disabled="overlap || running || disabled || !countSelected"
        @click="execute"
      >
        {{ running ? progress || "处理中…" : "继续确认" }}
      </button>
    </div>
  </div>
</template>
<style scoped>
.temp-info {
  padding: 10px 16px;
  overflow-wrap: anywhere;
  font-size: 14px;
  color: #534d61;
}
.pager {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 14px;
  padding: 8px 16px;
  font-size: 14px;
}

.plan {
  font-size: 15px;
  line-height: 1.55;
  min-width: 0;
}
fieldset {
  border: 0;
  min-width: 0;
  margin: 0;
  padding: 0;
}
label,
.actions,
.part,
p {
  padding: 13px 20px;
  margin: 0;
  border-top: 1px solid #eeebf4;
}
label {
  display: flex;
  flex-wrap: nowrap;
  align-items: center;
  gap: 15px;
  cursor: pointer;
  font-size: 15px;
}
label span {
  min-width: 0;
  overflow-wrap: anywhere;
}
label input {
  flex: none;
}
.muted {
  color: #766e87;
}
.part > label {
  padding: 4px 2px;
  border: 0;
}
details {
  margin: 8px 0 0 32px;
}
summary {
  cursor: pointer;
  display: flex;
  align-items: center;
  gap: 5px;
  color: #6042b3;
  font-size: 14px;
  padding: 6px 0;
}
details[open] summary svg {
  transform: rotate(90deg);
}
.scroll {
  max-height: 245px;
  overflow: auto;
  background: #faf9fd;
  border: 1px solid #e9e5f2;
  border-radius: 10px;
  margin-top: 8px;
}
.scroll label {
  font-size: 14px;
  padding: 12px 16px;
}
.actions,
.lead,
p {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
.actions {
  position: sticky;
  bottom: 0;
  z-index: 3;
  box-shadow: 0 -4px 14px #2c16500a;
  background: #fbfaff;
}
.actions > div { flex: 1 1 200px; }
.actions > .plan-result {
  flex-basis: 100%;
  max-height: 23vh;
  overflow: auto;
}
.actions:has(.plan-result) { gap: 8px; padding-block: 10px; }
.plan [tabindex="-1"] { scroll-margin-block-end: 220px; }
.actions button {
  display: inline-flex;
  gap: 6px;
}
.lead,
p {
  color: #523892;
  background: #f6f3ff;
  font-size: 14px;
}
svg {
  width: 17px;
  height: 17px;
}
.plan .hard {
  color: #a63634;
}
.choices {
  margin: 8px 0 0 30px;
  padding: 8px 12px;
  background: #faf9fd;
  border-radius: 10px;
}
.summary,
.extras {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 14px;
}
.extras {
  padding: 10px 24px;
}
.choices details {
  margin: 0;
}
.ticket {
  margin: 4px 16px 14px 46px;
  padding: 10px 14px;
  border: 1px solid #dcd5ed;
  border-radius: 8px;
  max-width: 75%;
}
.plan small {
  display: block;
  color: var(--wu-muted);
  padding: 0;
  margin-top: 2px;
}
.separate {
  font-weight: 600;
}
.part:has(> label:first-child input:enabled):hover { background: #f9f7fe; }
.part:has(> label:first-child input:checked) { background: #f7f4ff; }
.part:focus-within { scroll-margin-block-end: 155px; }
.part input { scroll-margin-block-end: 185px; }
.actions { border-radius: 0 0 10px 10px; }
@media (max-height: 640px) {
  .part, .actions { padding: 10px 16px; }
  .part > label { gap: 12px; padding: 1px 0; }
}
</style>
