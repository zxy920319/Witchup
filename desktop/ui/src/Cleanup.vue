<script setup lang="ts">
import Feedback from "./Feedback.vue";
import CleanupResult,{fileReceipt,type Outcome,type Receipt} from "./CleanupResult.vue";
const receipt=ref<Receipt>();
import {
  Brush,
  Package,
  History,
  ChevronRight,
  ShieldCheck,
  FolderGit2,
  Box,
  Layers,
} from "@lucide/vue";
import type {Preview,Row} from './space'
const props=defineProps<{mapPreview?:Preview; protectionOnly?:boolean; fromCleanup?:boolean}>()
import Docker from "./Docker.vue";
import QuickPlan from "./QuickPlan.vue";
const locked = ref(false);
const quick = ref<InstanceType<typeof QuickPlan>>();
function resetPlan() {
  quick.value?.reset();
}
function prepareQuick() {
  receipt.value=undefined;
  discard();
  detail.value = null;
}

const detail = ref<
  "files" | "images" | "cache" | "work" | "history" | null
>(props.mapPreview?"files":null);
const cacheHint = ref(false);
// A deferred inventory preview emits "prepare" and would close the newly opened panel.
watch(detail, (panel) => {
  if (panel) quick.value?.cancelScheduledPreview();
});
function toggleCacheHint() {
  quick.value?.cancelScheduledPreview();
  cacheHint.value = !cacheHint.value;
}
function togglePanel(which: typeof detail.value) {
  detail.value = detail.value === which ? null : which;
  if (detail.value === "work") nextTick(() => {
    workPanel.value?.focus({ preventScroll: true });
    workPanel.value?.scrollIntoView?.({ block: "start" });
  });
}

import { ref, computed, onMounted, onUnmounted, watch, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { preferences } from "./preferences";
import { useInventory } from "./inventory";
const inventory = useInventory();
const emit = defineEmits<{ changed: []; protection: []; back: []; prepare: []; tools: []; inventory: [] }>();
const needsScan = computed(
  () =>
    !inventory.last ||
    inventory.archived ||
    inventory.last.quick ||
    (inventory.last.ranges?.length ?? 0) > 1,
);
type Rule = { id: number; path: string; kind: string; expires?: number | null };
type Held = {
  id: number;
  relative: string;
  bytes: number;
  phase: string;
  at: number;
};
const names: Record<string, string> = {
  protect: "保护",
  exclude: "排除",
  allow: "白名单",
};
type Audit = {
  id: number;
  object: string;
  action: string;
  outcome: string;
  at: number;
};
const outcomes: Record<string, string> = {
  unconfirmed: "当时未确认",
  verified: "已核验",
  failed: "未完成",
  cancelled: "已取消",
};
const records = ref<{
  rules: Rule[];
  holds: Held[];
  recoverable?: { id: number; relative: string; bytes: number }[];
  audit?: Audit[];
}>({
  rules: [],
  holds: [],
});
type Estimate = {
  kind: string;
  total: number;
  dependencies: number;
  bytecode: number;
  candidates: number;
  samples: [string, number][];
  skipped: number;
  busy: number;
  modules_bytes: number;
  venv_bytes: number;
  pnpm_found: boolean;
  uv_found: boolean;
  pnpm: boolean;
  uv: boolean;
};
const estimate = ref<Estimate | null>(null);
const dependencyTool = ref("uv");
const dependencyMessage = ref("");
const useStore = ref(false);
const delivery = ref("");
const pullUrl = ref(""),
  hubKey = ref(""),
  remote = ref(""),
  localHead = ref("");
watch([pullUrl, hubKey], () => (remote.value = ""));
watch(delivery, () => {
  if (!delivery.value) {
    localHead.value = "";
    remote.value = "";
  }
});
const treeResult = ref("");
async function holdTree(restore: boolean) {
  if (busy.value || inventory.busy) return;
  busy.value = true;
  discard();
  treeResult.value = "";
  delivery.value = "";
  estimate.value = null;
  try {
    const result = await invoke<[number, number] | null>("completed_tree", {
      restore,
      ticket: restore ? "" : hubKey.value.trim().toUpperCase(),
      url: restore ? "" : pullUrl.value.trim(),
    });
    if (active && result)
      treeResult.value = `${restore ? "已恢复" : "已暂存"} ${result[0]} 个文件，核验 ${result[1].toLocaleString()} 字节，释放空间为 0。`;
  } catch (reason) {
    treeResult.value =
      reason === "interrupted"
        ? "操作未确认。请保留现场，用恢复入口选择仍存在的暂存目录或原目录。"
        : restore
          ? "无法确认恢复位置或内容。请保留两处目录，检查占用和 Git 锁。"
          : "未暂存。请核对受托登记、工单交付、分支、未提交或忽略的文件及目录占用。";
  } finally {
    if (active) await load();
    busy.value = false;
  }
}
async function checkRemote() {
  if (
    busy.value ||
    inventory.busy ||
    (!pullUrl.value.trim() && !hubKey.value.trim())
  )
    return;
  busy.value = true;
  remote.value = "";
  const url = pullUrl.value.trim();
  const ticket = hubKey.value.trim().toUpperCase();
  try {
    const result = await invoke<{
      state: string;
      ticket: string | null;
      hub_ticket?: string | null;
      head: string;
      target: string;
      merge: string | null;
      checks: number | null;
      included: boolean | null;
    } | null>("remote_delivery", ticket ? { url, ticket } : { url });
    if (
      !active ||
      url !== pullUrl.value.trim() ||
      ticket !== hubKey.value.trim().toUpperCase()
    )
      return;
    if (!result) {
      remote.value = "已取消查询。";
      return;
    }
    const states: Record<string, string> = {
      draft: "草稿",
      open: "等待合并",
      closed: "已关闭，未合并",
      merged: "已合并",
    };
    const proof =
      result.included === true
        ? "目标分支已包含合并提交"
        : result.included === false
          ? "目标分支当前未包含合并提交"
          : "尚无包含证明";
    const local = localHead.value
      ? localHead.value === result.head
        ? "与上次本地工作树提交一致"
        : "与上次本地工作树提交不同"
      : "尚未对照本地提交";
    const verified =
      result.state === "merged" &&
      result.included === true &&
      typeof result.checks === "number" &&
      Number.isSafeInteger(result.checks) &&
      result.checks >= 0;
    remote.value = [
      states[result.state] || "未知",
      result.target,
      proof,
      result.state !== "merged"
        ? "尚未核对来源提交检查"
        : result.checks == null
          ? "检查失败、未完成或证据不全"
          : result.checks === 0
            ? "无远端检查记录"
            : `已核对 ${result.checks} 项远端检查`,
      local,
      !verified
        ? "不能确认交付"
        : ticket
          ? result.hub_ticket === ticket
            ? `Hub 当前交付已匹配 ${ticket}`
            : "未匹配 Hub 当前交付"
          : result.ticket
            ? `匹配本机交付工单 ${result.ticket}`
            : "未关联唯一工单",
    ].join(" · ");
  } catch (reason) {
    remote.value =
      reason === "historical_delivery"
        ? "该工单只有历史交付，无法关联当前快照。未查询 GitHub。"
        : reason === "no_unique_pull"
          ? "未查到唯一的当前交付，请检查绑定或同时填写要核对的 PR 链接。"
          : "远端状态未知。请检查 PR 链接、工单号、客户端绑定与网络。";
  } finally {
    busy.value = false;
  }
}
async function checkoutStatus() {
  if (busy.value || inventory.busy) return;
  busy.value = true;
  discard();
  estimate.value = null;
  delivery.value = "";
  localHead.value = "";
  remote.value = "";
  const labels: Record<string, string> = {
    main: "这是主仓库，未检查其工作区文件。",
    clean: "附加工作树的索引、提交和文件内容一致。占用检查仅反映当前时刻。",
    detached: "工作树处于游离 HEAD 状态。",
    locked: "工作树已被 Git 锁定。",
    busy: "Git 正在操作或存在锁文件。",
    open: "文件正在使用，无法取得独占读取权限。",
    dirty: "发现未提交修改、暂存变更或缺失文件。",
    extra: "发现受保护、未跟踪或被忽略的项目。",
    changed: "检查期间状态发生变化，请重试。",
  };
  try {
    const status = await invoke<string | null>("checkout_status");
    if (active && status)
      delivery.value = labels[status] ?? "无法核实工作树状态。";
  } catch {
    if (active)
      delivery.value =
        "未能确认工作树状态。请检查仓库对应关系、占用或保护范围。";
  } finally {
    busy.value = false;
  }
}
async function checkDelivery() {
  if (busy.value || inventory.busy) return;
  busy.value = true;
  discard();
  estimate.value = null;
  delivery.value = "";
  localHead.value = "";
  remote.value = "";
  try {
    const result = await invoke<{
      head: string;
      target: string;
      checked: number;
      included: boolean | null;
    } | null>("local_delivery");
    if (result && active) {
      const state =
        result.included === null
          ? "证据不足"
          : result.included
            ? "已包含"
            : "未包含";
      localHead.value = result.head;
      delivery.value = `本地目标 ${result.target.slice(0, 10)}  ·  ${state}  ·  工作树 ${result.head.slice(0, 10)}，检查了 ${result.checked} 个提交对象。`;
    }
  } catch {
    delivery.value = "无法确认本地提交关系，请检查工作树登记、分支和访问权限。";
  } finally {
    busy.value = false;
  }
}
async function previewDependencies() {
  if (busy.value || inventory.busy || document.hidden) return;
  busy.value = true;
  discard();
  clearEstimate();
  const version = estimateVersion;
  dependencyMessage.value = "";
  delivery.value = "";
  try {
    const report = await invoke<{
      included: boolean | null;
      files: number;
      bytes: number;
      shared: number;
    } | null>("completed_dependencies", {
      tool: dependencyTool.value,
      restore: false,
      preview: true,
      ...(useStore.value ? { shared: true } : {}),
    });
    if (!active || document.hidden || version !== estimateVersion) return;
    if (!report) {
      dependencyMessage.value = "已取消。";
      return;
    }
    const relation =
      report.included === true
        ? "本地目标已包含工作树提交"
        : report.included === false
          ? "本地目标尚未包含工作树提交，请保留依赖"
          : "本地提交关系未知，请保留依赖";
    dependencyMessage.value = `${relation}。核对时未发现占用冲突，清单和锁文件存在。依赖 ${report.files} 个文件，共 ${report.bytes.toLocaleString()} 字节，其中 ${report.shared} 个共享文件。仅可按原件暂存恢复，未验证重新安装或远端交付。本次未移动文件。`;
  } catch {
    if (active && !document.hidden && version === estimateVersion)
      dependencyMessage.value =
        "无法确认提交、占用或恢复条件，请保留原目录。仅支持已完工的附加工作树。";
  } finally {
    busy.value = false;
  }
}
async function moveDependencies(restore: boolean, compress?: boolean) {
  delivery.value = "";
  if (busy.value || inventory.busy) return;
  busy.value = true;
  discard();
  estimate.value = null;
  dependencyMessage.value = "";
  try {
    const size = await invoke<
      number | { before: number; after: number } | null
    >("completed_dependencies", {
      ...(useStore.value ? { shared: true } : {}),
      ...(compress === undefined ? {} : { compress }),
      tool: dependencyTool.value,
      restore,
    });
    if (size !== null && typeof size === "object") {
      const delta = size.before - size.after;
      dependencyMessage.value = `已核验文件占用 ${size.before.toLocaleString()} → ${size.after.toLocaleString()} 字节，${delta >= 0 ? "释放" : "增加"} ${Math.abs(delta).toLocaleString()} 字节。`;
      return;
    }
    dependencyMessage.value =
      size == null
        ? "已取消。"
        : `已${restore ? "恢复" : "暂存"}并核验 ${size.toLocaleString()} 字节，释放空间为 0。`;
  } catch (error) {
    dependencyMessage.value =
      error === "no_candidate"
        ? "没有符合条件的独立暂存文件。"
        : "操作未确认。请检查占用、Git 锁、保护规则、清单与原目录和暂存目录，保留两处内容。";
  } finally {
    if (active) await load();
    busy.value = false;
  }
}
let estimateVersion = 0;
function clearEstimate() {
  estimateVersion++;
  estimate.value = null;
}
function hideEstimate() {
  if (document.hidden) {
    clearEstimate();
    dependencyMessage.value = "";
  }
}
onMounted(() => document.addEventListener("visibilitychange", hideEstimate));
onUnmounted(() => {
  document.removeEventListener("visibilitychange", hideEstimate);
  clearEstimate();
});
async function inspectTree() {
  delivery.value = "";
  if (busy.value) return;
  busy.value = true;
  estimate.value = null;
  discard();
  message.value = "";
  try {
    const version = ++estimateVersion;
    const result = await invoke<Estimate | null>("completed_estimate");
    if (active && !document.hidden && version === estimateVersion)
      estimate.value = result;
  } catch {
    message.value =
      "无法完成估算，请核对本机工作树根目录、保护规则和访问权限。";
  } finally {
    busy.value = false;
  }
}
const preview = ref<Preview | undefined>(props.mapPreview),
  selected = ref<number[]>([]),
  busy = ref(false),
  message = ref(""),
  failed = ref<string[]>([]);
const chosen = computed(
  () =>
    preview.value?.rows.filter((r) => selected.value.includes(r.entry)) ?? [],
);
const bytes = computed(() => chosen.value.reduce((n, r) => n + r.bytes, 0));
const allocated = computed(() => {
  let total = 0;
  for (const row of chosen.value) {
    if (row.allocated == null || !Number.isSafeInteger(total + row.allocated))
      return null;
    total += row.allocated;
  }
  return total;
});
const actions: Record<string, string> = {
  weight_recover: "重新下载模型",
  weight_register: "登记模型来源",
  weight_hold: "隔离模型",
  weight_disable: "停用模型",
  weight_enable: "启用模型",
  preference: "文件偏好",
  hold: "隔离",
  restore: "恢复",
  purge: "永久清除",
  expire: "到期清除",
  low: "低风险清除",
  compress: "压缩暂存文件",
  expand: "解压暂存文件",
  dependency_hold: "暂存依赖",
  tree_hold: "暂存受托工作树",
  tree_restore: "恢复受托工作树",
  dependency_restore: "恢复依赖",
};
const rulesPanel = ref<HTMLElement>(),
  workPanel = ref<HTMLElement>();
const recent = computed({
    get: () => inventory.cleanRecent,
    set: (v: boolean) => (inventory.cleanRecent = v),
  }),
  days = computed({
    get: () => inventory.cleanDays,
    set: (v: number) => (inventory.cleanDays = v),
  });
const periods = computed(() =>
  recent.value ? [1, 3, 7, 30, 90, 0] : [1, 3, 7, 30, 90, 180, 0],
);
function setMode(value: boolean) {
  if (recent.value === value) {
    detail.value = null;
    return;
  }
  detail.value = null;
  recent.value = value;
  days.value = value ? 1 : 30;
  selected.value = [];
}
const filtered = computed(
  () =>
    preview.value?.rows.filter((r) => {
      if(props.mapPreview)return true;
      if (recent.value)
        return (
          !days.value ||
          (r.created_seconds != null && r.created_seconds <= days.value * 86400)
        );
      return r.idle_seconds != null && r.idle_seconds > days.value * 86400;
    }) ?? [],
);
const low = computed(() => filtered.value.filter((r) => r.kind === "low"));
const onlyLow = computed(
  () =>
    selected.value.length > 0 &&
    selected.value.every((id) => low.value.some((r) => r.entry === id)),
);
const dueOnly = ref(false);
const expiryClock = ref(Date.now());
const due = (h: Held) =>
  h.phase === "held" &&
  h.at > 0 &&
  h.at * 1000 <= expiryClock.value - 30 * 86400000;
watch(dueOnly, (enabled, _, onCleanup) => {
  if (!enabled) return;
  expiryClock.value = Date.now();
  // Only refresh eligibility. Deletion always requires the native confirmation.
  const timer = window.setInterval(() => {
    expiryClock.value = Date.now();
  }, 1000);
  onCleanup(() => clearInterval(timer));
});
const shown = computed(() =>
  records.value.holds.filter((h) => !dueOnly.value || due(h)),
);
let active = true;
function discard(p = preview.value) {
  if (p) void invoke("cleanup_discard", { number: p.number }).catch(() => {});
  preview.value = undefined;
  selected.value = [];
}
watch(
  () => inventory.last?.id,
  () => discard(),
);
onUnmounted(() => {
  active = false;
  discard();
});
const locations = ref<Record<number, string>>({});
let locationTimer = 0;
function resetLocations() {
  clearTimeout(locationTimer);
  locations.value = {};
}
function hideLocations() {
  if (document.hidden) resetLocations();
}
onMounted(() => document.addEventListener("visibilitychange", hideLocations));
onUnmounted(() => {
  document.removeEventListener("visibilitychange", hideLocations);
  resetLocations();
});
async function probe(id: number) {
  if (busy.value) return;
  busy.value = true;
  resetLocations();
  const current = locations.value;
  try {
    const result = await invoke<boolean | null>("cleanup_probe", { id });
    if (
      result !== null &&
      active &&
      current === locations.value &&
      !document.hidden
    )
      locations.value[id] = result
        ? "检查时隔离文件在位，恢复时将核对内容。"
        : "此位置未找到隔离文件，请核对原位置。";
  } catch {
    if (active && current === locations.value && !document.hidden)
      locations.value[id] =
        "无法确认位置，请检查原卷是否在线、根目录或访问权限。";
  } finally {
    if (active && current === locations.value)
      locationTimer = window.setTimeout(resetLocations, 15000);
    busy.value = false;
  }
}
const operationId = ref<number>();
type Operation = {
  audit: Audit;
  hold: number | null;
  phase: string | null;
};
const operation = ref<Operation>();
const operationError = ref("");
const phases: Record<string, string> = {
  pending: "隔离待核对",
  held: "已隔离",
  returning: "恢复待核对",
  restored: "已恢复",
  purging: "清除待核对",
  purged: "已清除",
  downloaded: "已重新下载",
};
let operationSeq = 0;
async function lookup(id?: number) {
  const n = ++operationSeq;
  operation.value = undefined;
  operationError.value = "";
  if (!id || !Number.isSafeInteger(id) || id < 1) {
    operationError.value = "请输入有效的操作号";
    return;
  }
  operationId.value = id;
  try {
    const result = await invoke<Operation>("cleanup_operation", { id });
    if (
      active &&
      n === operationSeq &&
      operationId.value === id &&
      result.audit.id === id
    )
      operation.value = result;
  } catch {
    if (active && n === operationSeq)
      operationError.value = "找不到此操作或记录不可用";
  }
}
async function load() {
  operationSeq++;
  operation.value = undefined;
  operationError.value = "";
  resetLocations();
  try {
    records.value = await invoke("cleanup_records");
    loaded.value = true;
  } catch {
    loaded.value = false;
    message.value = "无法读取本机规则和隔离记录。";
  }
}
defineExpose({
  rulesChanged() {
    discard();
    resetPlan();
    message.value = "保护规则已变化，请重新预览。";
    void load();
  },
});
const loaded = ref(false);
onMounted(() => {
  if (props.protectionOnly) rulesPanel.value?.focus();
  void load();
});
async function act(action: string, id = 0) {
  if (busy.value || locked.value) return;
  resetPlan();
  busy.value = true;
  message.value = "";
  failed.value = [];
  receipt.value=undefined;
  try {
    if (action === "hold" || action === "low") {
      if (action === "low" && !onlyLow.value) return;
      const p = preview.value!;
      const ids = [...selected.value];
      const outcome = await invoke<Outcome<number> | null>("cleanup_hold", {
        number: p.number,
        entries: ids,
        ...(action === "low" ? { permanent: true } : {}),
      });
      if (outcome) {
        const blocked=outcome.items;
        if(action==="low") receipt.value=fileReceipt(ids.length,outcome);
        failed.value = p.rows
          .filter((r) => blocked.includes(r.entry))
          .map((r) => r.relative);
        if(action==="hold") message.value =
          "已隔离 " +
          (ids.length - blocked.length) +
          " 项，未确认 " +
          blocked.length +
          " 项。请检查隔离区并重新扫描。";
      } else message.value = "已取消操作。";
      discard();
    } else {
      discard();
      const result = await invoke<(Preview & {free_delta:number|null}) | null>("cleanup_pick", {
        action,
        id,
      });
      if (props.protectionOnly) emit("changed");
      if (result && action === "preview") {
        if (!active || inventory.last?.id !== id) discard(result);
        else preview.value = result;
      } else if (action === "recover_weight")
        message.value = result
          ? "已下载并核对完整摘要，请重新扫描。"
          : "已取消下载。";
      else if (action === "purge" || action === "expire"){
        if(result) receipt.value=fileReceipt(1,{items:[],skipped:0,free_delta:result.free_delta});
        else message.value="已取消清除。";
      }
      else if (result)
        message.value =
          action === "restore"
            ? "已核对原位置并恢复。"
            : "规则已更新，请重新预览。";
    }
  } catch {
    discard();
    message.value =
      "操作未确认。请检查保护规则、原目录、卷、内容变化和同名冲突。请先核对隔离区，勿直接重试。";
  } finally {
    await load();
    busy.value = false;
  }
}
</script>
<template>
  <component :is="mapPreview?'section':'main'" class="inventory-view clean-view">
    <template v-if="!mapPreview && !protectionOnly">
    <header>
      <div>
        <h1>清理与恢复</h1>
        <span>只整理这次勾选的内容。扫描过的目录不会整体删除。</span>
      </div>
      <button class="outline" data-tool-cache :disabled="busy || locked"
        @click="quick?.cancelScheduledPreview(); inventory.last ? $emit('tools') : toggleCacheHint()">
        <Package />{{ inventory.last ? "去文件盘点查看工具缓存" : "工具缓存" }}
      </button>
    </header>
    <Feedback v-if="cacheHint && !inventory.last" class="cache-hint" tone="info"
      title="查看工具缓存需要先完成文件盘点。" reveal>
      <button :disabled="busy || locked" @click="$emit('inventory')">去文件盘点选择范围</button>
    </Feedback>
    <nav class="inv-tabs" aria-label="清理时间依据" :inert="locked">
      <button
        :disabled="busy"
        :aria-pressed="!recent && detail !== 'history'"
        @click="setMode(false)"
      >
        长期未用
      </button>
      <button
        :disabled="busy"
        :aria-pressed="recent && detail !== 'history'"
        @click="setMode(true)"
      >
        最近产生
      </button>
      <button
        :aria-pressed="detail === 'history'"
        @click="detail = 'history'"
      >
        <History />恢复与记录
      </button>
    </nav>
    <section class="quick" v-show="detail !== 'history'">
      <div class="inv-bar time">
        <div>
          <b>时间范围</b>
          <small>{{
            recent
              ? "按创建时间筛选。整项维护需单独选择。"
              : "按最后访问或修改时间筛选。整项维护需单独选择。"
          }}</small>
        </div>
        <select
          aria-label="时间范围"
          :disabled="busy || locked"
          v-model.number="days"
          @change="selected = []"
        >
          <option v-for="n in periods" :key="n" :value="n">
            {{
              !n
                ? "全部时间"
                : recent
                  ? n === 1
                    ? "最近 24 小时"
                    : "最近 " + n + " 天"
                  : "超过 " + n + " 天未使用"
            }}
          </option>
        </select>
      </div>
      <QuickPlan
        ref="quick"
        :draft="inventory.cleanDraft"
        :project="inventory.quickProject"
        @unfocus="inventory.quickProject = undefined"
        :scan-id="inventory.latest?.id"
        :days="days"
        :recent="recent"
        :disabled="busy || inventory.busy"
        @prepare="prepareQuick"
        @lock="locked = $event"
        @finished="load"
      />
    </section>
    <details
      class="advanced-clean"
      v-show="detail !== 'history'"
      :inert="locked"
      @toggle="if (($event.target as HTMLDetailsElement).open) resetPlan();"
    >
      <summary>更多操作 · Docker 管理、工作树与依赖</summary>
      <section class="quick">
        <div v-if="!needsScan" class="inv-bar category">
          <input
            type="checkbox"
            aria-label="选择临时文件"
            :disabled="busy || !filtered.length"
            :checked="!!selected.length && selected.length === filtered.length"
            @change="
              selected =
                selected.length === filtered.length
                  ? []
                  : filtered.map((r) => r.entry)
            "
          />
          <div>
            <b>临时文件</b
            ><small>{{
              preview
                ? selected.length +
                  " / " +
                  filtered.length +
                  " 项 · " +
                  filtered.reduce((n, r) => n + r.bytes, 0).toLocaleString() +
                  " 字节"
                  : "先生成预览，逐项核对"
            }}</small>
          </div>
          <button
            class="inv-link"
            data-preview
            :disabled="busy || inventory.busy"
            @click="
              detail = 'files';
              act('preview', inventory.last?.id);
            "
          >
            <ChevronRight />{{ preview ? "刷新预览" : "生成预览" }}
          </button>
        </div>
        <div
          class="inv-bar category"
          v-for="k in ['cache', 'images'] as const"
          :key="k"
        >
          <Box v-if="k === 'cache'" /><Layers v-else />
          <div>
            <b>{{
              k === "cache" ? "Docker 构建缓存" : "未引用的 Docker 镜像"
            }}</b><small>{{
              k === "cache"
                ? "按未使用时间单独筛选，不按创建时间清理"
                : "不受时间筛选影响，核对引用后逐项选择"
            }}</small>
          </div>
          <button class="inv-link" @click="togglePanel(k)">
            <ChevronRight />{{ detail === k ? "收起" : "查看明细" }}
          </button>
        </div>
        <div class="inv-bar category">
          <FolderGit2 />
          <div>
            <b>工作树与依赖</b
            ><small>高级操作 · 核对本地修改、合并状态与依赖</small>
          </div>
          <button class="inv-link" @click="togglePanel('work')">
            <ChevronRight />{{ detail === "work" ? "收起" : "查看明细" }}
          </button>
        </div>
      </section>
      <Docker
        v-if="detail === 'cache' || detail === 'images'"
        :key="detail"
        :initial-days="recent ? 30 : days"
        :focus-kind="detail"
      />
    </details>
    <div v-if="detail !== 'history'" class="inv-bar protect" :inert="locked">
      <i class="inv-symbol"><ShieldCheck /></i>
      <div>
        <b>保护清单</b
        ><small
          >容器默认保护 ·
          {{ records.rules.filter((r) => r.kind === "protect").length }}
          项个人目录保护</small
        >
      </div>
      <button class="inv-link" :disabled="busy || locked" @click="quick?.cancelScheduledPreview(); $emit('protection')">查看保护清单</button>
    </div>
    </template>
    <CleanupResult v-if="receipt" :value="receipt"/>
    <p role="status" v-if="message">{{ message }}</p>
    <p v-for="name in failed" :key="name">未确认 · {{ name }}</p>
    <section v-if="preview" v-show="detail === 'files'">
      <div class="tools">
        <h2>清理预览</h2>
        <span
          >已选 {{ selected.length }} 项 ·
          {{ bytes.toLocaleString() }} 字节</span
        >
        <button
          :disabled="busy || !filtered.length"
          @click="selected = filtered.map((r) => r.entry)"
        >
          选择全部
        </button>
      </div>
      <details v-if="chosen.length" data-picked>
        <summary>
          已选明细 · 扫描时磁盘占用
          {{
            allocated == null ? "未知" : allocated.toLocaleString() + " 字节"
          }}
          · 隔离立即释放 0 字节
        </summary>
        <ul>
          <li v-for="item in chosen" :key="item.entry">
            {{ item.relative }} · 逻辑大小
            {{ item.bytes.toLocaleString() }} 字节
          </li>
        </ul>
      </details>
      <div v-if="low.length && !mapPreview" class="tools disposal">
        <button
          data-all-low
          :disabled="busy"
          @click="selected = low.map((r) => r.entry)"
        >
          仅选全部低风险项（{{ low.length }}）
        </button>
        <button :disabled="busy || !selected.length" @click="selected = []">
          清空选择
        </button>
        <button
          data-delete-low
          class="danger"
          :disabled="busy || !onlyLow"
          @click="act('low')"
        >
          永久清除所选低风险项…
        </button>
      </div>
      <p v-if="!preview.rows.length">
        没有可核验的候选。请开启内容检测并检查规则。
      </p>
      <p v-else-if="!filtered.length">
        这个时间范围内没有符合条件的项目。可以更换时间范围。
      </p>
      <p v-else>最多显示 200 项。清单不自动勾选。</p>
      <label v-for="row in filtered" :key="row.entry"
        ><input
          type="checkbox"
          data-cleanup-entry
          v-model="selected"
          :value="row.entry"
          :disabled="busy"
        />{{ row.relative }} · {{ row.bytes.toLocaleString() }} 字节 ·
        {{ row.kind === "low" ? "低风险" : "人工复核" }}</label
      >
    </section>
    <div class="inv-foot" v-if="preview && detail === 'files'">
      <div>
        <b
          >已选 {{ selected.length }} 项 · 预计释放
          {{ onlyLow && !mapPreview ? bytes.toLocaleString() : 0 }} 字节</b
        >
        <small>{{
          onlyLow && !mapPreview
            ? "永久清除无法撤销。也可在明细中选择隔离。"
            : "隔离后可恢复，暂不释放空间。"
        }}</small>
      </div>
      <button
        class="primary"
        data-hold
        :disabled="busy || !selected.length"
        @click="act('hold')"
      >
        <Brush />确认隔离
      </button>
      <button
        v-if="onlyLow && !mapPreview"
        class="danger"
        :disabled="busy"
        @click="act('low')"
      >
        永久清除所选内容
      </button>
    </div>
    <template v-if="!mapPreview">
    <template v-if="!protectionOnly">
    <section v-show="detail === 'history'">
      <p>隔离文件可核对后恢复。永久清除无法撤销，操作记录仅供核对。</p>
      <button class="inv-link" :disabled="busy || locked" @click="togglePanel('work')">恢复暂存的工作树与依赖 →</button>
      <div class="tools">
        <h2>隔离区 · {{ records.holds.length }}</h2>
        <button data-refresh-holds @click="load" :disabled="busy">刷新</button>
      </div>
      <p v-if="!records.holds.length">暂无隔离文件</p>
      <p v-else>
        隔离文件仍占用磁盘空间。自动清除已关闭，满 30
        天也不会自动删除。核对项目产物时选择原项目根目录，AI
        临时文件选择用户主目录。
      </p>
      <p v-if="records.holds.some((h) => h.phase !== 'held')" role="alert">
        上次操作中断。请重新选择原扫描目录核对文件。即使文件已在原位置，也需核对内容后才能结清记录。遇到同名冲突时会保留双方文件。
      </p>
      <label v-if="records.holds.length"
        ><input data-due type="checkbox" v-model="dueOnly" :disabled="busy" />
        只看已满 30 天的隔离文件（每项另行确认）</label
      >
      <p v-if="records.holds.length && dueOnly && !shown.length">
        暂无到期文件
      </p>
      <div class="line" v-for="h in shown" :key="h.id">
        <div>
          <span>#{{ h.id }}</span> {{ h.relative }}<br /><span
            >{{
              h.phase === "held"
                ? "已隔离"
                : h.phase === "returning"
                  ? "恢复中断"
                  : h.phase === "purging"
                    ? "清除结果待核对"
                    : "隔离中断"
            }}
            · {{ h.bytes.toLocaleString() }} 字节 ·
            {{ new Date(h.at * 1000).toLocaleString("zh-CN") }}</span
          >
        </div>
        <span role="status">{{ locations[h.id] }}</span>
        <button data-probe :disabled="busy" @click="probe(h.id)">
          检查位置
        </button>
        <button :disabled="busy" @click="act('restore', h.id)">
          {{ h.phase === "held" ? "恢复原位置" : "核对并恢复" }}
        </button>
        <button
          data-purge
          v-if="h.phase === 'held'"
          class="danger"
          :disabled="busy"
          @click="act(dueOnly ? 'expire' : 'purge', h.id)"
        >
          {{ dueOnly ? "到期清除…" : "永久清除…" }}
        </button>
      </div>
    </section>
    <section v-show="detail === 'history'" v-if="records.recoverable?.length">
      <h2>已清除模型 · 已登记公开来源</h2>
      <p>
        下载前须确认来源和原目录。文件大小与摘要均一致才恢复，同名文件不会覆盖。源不可用时保留清除记录。
      </p>
      <div class="line" v-for="r in records.recoverable" :key="r.id">
        <div>{{ r.relative }} · {{ r.bytes.toLocaleString() }} 字节</div>
        <button
          data-recover-weight
          :disabled="busy"
          @click="act('recover_weight', r.id)"
        >
          核对来源并下载…
        </button>
      </div>
    </section>
    </template>
    <section v-if="protectionOnly" class="rule-list">
      <button v-if="fromCleanup" data-back-cleanup @click="$emit('back')">返回清理与恢复</button>
      <header>
        <div>
          <h1 ref="rulesPanel" tabindex="-1" data-rules-title>保护清单</h1>
          <span>这里的规则用于本机文件清理，不改变扫描范围。</span>
        </div>
        <button class="primary" :disabled="busy" @click="act('protect')"><ShieldCheck />添加保护</button>
      </header>
      <h2>受保护的目录</h2>
      <p v-if="loaded && !records.rules.some(r=>r.kind==='protect')">还没有添加个人保护目录。添加后，该目录及子目录将从清理候选中排除。</p>
      <div class="line" v-for="r in records.rules.filter(r=>r.kind==='protect')" :key="r.id">
        <div><b>{{ r.path }}</b><p>手动保护 · 包括子目录，清理时跳过</p></div>
        <button class="outline" :disabled="busy" @click="act('remove', r.id)">移除保护</button>
      </div>
      <div class="tools">
        <h2>其他清理规则</h2>
        <button
          v-for="(label, kind) in {exclude:names.exclude,allow:names.allow}" class="outline"
          :key="kind"
          :disabled="busy || locked"
          @click="act(String(kind))"
        >
          添加{{ label }}
        </button>
      </div>
      <p>排除目录会跳过清理。白名单只允许目录进入候选范围，保护和排除优先。</p>
      <details>
        <summary>哪些文件可以清理？</summary>
        <p>仅检查本机 Temp 或白名单中的候选。近 14 天修改过的临时文件、日志和 Python 字节码只能人工核对后隔离，其余候选至少 14 天未修改。满 30 天的 .tmp 标为低风险。</p>
      </details>
      <div class="line" v-for="r in records.rules.filter(r=>r.kind!=='protect')" :key="r.id">
        <div>
          {{ names[r.kind] || preferences[r.kind] }} · {{ r.path }}
          <span v-if="r.expires">
            ·
            {{
              r.expires * 1000 <= Date.now()
                ? "提醒已到期，请重新核对文件"
                : "提醒日期"
            }}
            {{ new Date(r.expires * 1000).toLocaleDateString() }}</span
          >
        </div>
        <button :disabled="busy" @click="act('remove', r.id)">
          {{ r.id < 0 ? "撤销偏好" : "移除" }}
        </button>
      </div>
    </section>
    <template v-if="!protectionOnly">
    <section v-show="detail === 'work'" :inert="locked">
      <h2 ref="workPanel" tabindex="-1">工作树与依赖</h2>
      <p>先检查本地修改，再决定是否暂存。暂存只移动目录，不会释放空间。</p>
      <div class="tools">
        <h2>完工目录估算</h2>
        <button
          data-tree-estimate
          :disabled="busy || inventory.busy"
          @click="inspectTree"
        >
          选择工作树…
        </button>
      </div>
      <p>
        只统计你确认已完工的目录。不读取会话索引，不接管工作树，也不删除文件。
      </p>
      <div v-if="estimate" role="status">
        <p>
          {{ estimate.kind === "main" ? "主仓库目录标记" : "工作树文件标记" }} ·
          已统计 {{ estimate.total.toLocaleString() }} 字节 · 跳过
          {{ estimate.skipped }} 项，其中共享占用 {{ estimate.busy ?? 0 }} 项
        </p>
        <p>
          依赖及缓存
          {{ estimate.dependencies.toLocaleString() }} 字节，其中有对应源码且满
          7 天的 Python 字节码 {{ estimate.candidates }} 项（{{
            estimate.bytecode.toLocaleString()
          }}
          字节）。
        </p>
        <details v-if="estimate.candidates">
          <summary>
            查看字节码候选 · 显示 {{ estimate.samples.length }} /
            {{ estimate.candidates }} 项
          </summary>
          <p>
            仅本次预览，最多 50 项。隐藏过长或含控制符的路径。未核对 Git
            跟踪状态，请保留源文件。
          </p>
          <ul>
            <li v-for="[relative, bytes] in estimate.samples" :key="relative">
              <bdi>{{ relative }}</bdi> · {{ bytes.toLocaleString() }} 字节
            </li>
          </ul>
        </details>
        <p>
          清单与锁文件 · pnpm {{ estimate.pnpm ? "齐全" : "未确认" }} · uv
          {{ estimate.uv ? "齐全" : "未确认" }}
        </p>
        <p>
          根目录下的 node_modules ·
          {{ estimate.modules_bytes.toLocaleString() }} 字节 · pnpm
          {{ estimate.pnpm_found ? "找到入口" : "默认位置未找到" }}
        </p>
        <p>
          根目录下的 .venv · {{ estimate.venv_bytes.toLocaleString() }} 字节 ·
          uv {{ estimate.uv_found ? "找到入口" : "默认位置未找到" }}
        </p>
        <p>
          仅统计可读取的普通单链接文件，跳过项不计入大小。只检查当前用户默认位置，未运行工具。占用为检查时的共享冲突数，无法证明没有任务运行。尚未核验交付或可恢复性，不能据此判断可释放空间。
        </p>
      </div>
      <h3>工作树状态与本地提交</h3>
      <button
        data-checkout-status
        :disabled="busy || inventory.busy"
        @click="checkoutStatus"
      >
        只读检查工作树状态…
      </button>
      <p>
        以主仓库当前检出的分支为目标。此检查不联网，不能确认远端 PR
        已合并或授权移除工作树。
      </p>
      <button
        data-tree-delivery
        :disabled="busy || inventory.busy"
        @click="checkDelivery"
      >
        选择附加工作树和主仓库…
      </button>
      <p role="status" v-if="delivery">{{ delivery }}</p>
      <h3>远端合并核对</h3>
      <p>
        只填工单号可查找当前交付的唯一 PR。若有多个
        PR，请同时填写链接。只填链接则核对远端与本机回执。查询结果不授权回收目录。
      </p>
      <div class="tools">
        <input
          aria-label="GitHub PR 链接"
          data-pr-link
          type="url"
          autocomplete="off"
          placeholder="https://github.com/owner/repo/pull/123"
          v-model="pullUrl"
          :disabled="busy"
          maxlength="300"
        />
        <input
          data-hub-key
          aria-label="Hub 工单号"
          v-model="hubKey"
          maxlength="60"
          placeholder="可选 · Hub 工单号"
          :disabled="busy"
          autocomplete="off"
        />
        <button
          data-remote-delivery
          :disabled="
            busy || inventory.busy || (!pullUrl.trim() && !hubKey.trim())
          "
          @click="checkRemote"
        >
          确认联网核对…
        </button>
      </div>
      <p data-remote-status role="status" v-if="remote">{{ remote }}</p>
      <h3>工作树暂存与恢复</h3>
      <p>
        填写上方工单号，选择已完工且停止使用的受托工作树。核对交付后可将整树暂存到同级目录，名称以
        .wumode-parked 或 .witchup-parked 结尾。保留分支和 Git 登记，不释放空间。恢复时无需联网。
      </p>
      <button
        data-tree-hold
        :disabled="busy || inventory.busy || !hubKey.trim()"
        @click="holdTree(false)"
      >
        预览并暂存单棵工作树…
      </button>
      <button
        data-tree-return
        :disabled="busy || inventory.busy"
        @click="holdTree(true)"
      >
        恢复工作树或处理暂存中断…
      </button>
      <p v-if="treeResult" role="status">{{ treeResult }}</p>
      <h3>依赖目录暂存与恢复</h3>
      <p>
        仅在你选定的完工目录内改名，保留原始文件，释放空间为
        0。存在跟踪文件、未核实链接、保护文件、占用或清单变化时停止。暂存后可重新选择同一目录恢复。
      </p>
      <div class="tools">
        <label
          ><input
            type="checkbox"
            data-dep-store
            v-model="useStore"
            @change="dependencyMessage = ''"
            :disabled="busy"
          />另选包缓存核对双硬链接</label
        >
        <select
          data-dep-tool
          aria-label="依赖目录"
          v-model="dependencyTool"
          @change="dependencyMessage = ''"
          :disabled="busy"
        >
          <option value="uv">uv · .venv</option>
          <option value="pnpm">pnpm · node_modules</option>
        </select>
        <button
          data-dep-preview
          :disabled="busy || inventory.busy"
          @click="previewDependencies"
        >
          只读核对提交与恢复条件…
        </button>
        <button
          data-dep-stage
          :disabled="busy || inventory.busy"
          @click="moveDependencies(false)"
        >
          预览暂存…
        </button>
        <button
          data-dep-restore
          :disabled="busy || inventory.busy"
          @click="moveDependencies(true)"
        >
          核对并恢复依赖…
        </button>
      </div>
      <p>
        可单独压缩或解压已暂存的文件。每次预览一个最大的合格文件，至少 64
        KiB，跳过共享文件。以操作前后实际占用为准。
      </p>
      <div class="tools">
        <button
          data-dep-compress
          :disabled="busy || inventory.busy"
          @click="moveDependencies(true, true)"
        >
          预览 NTFS 压缩…
        </button>
        <button
          data-dep-expand
          :disabled="busy || inventory.busy"
          @click="moveDependencies(true, false)"
        >
          预览解压…
        </button>
      </div>
      <p role="status" v-if="dependencyMessage">{{ dependencyMessage }}</p>
    </section>
    <section v-show="detail === 'history'" v-if="records.audit?.length">
      <div class="tools">
        <h2>近期操作</h2>
        <span>最多 100 条 · 仅本机</span>
      </div>
      <p>
        依操作号核对当时结果和关联隔离记录的当前状态。旧记录缺少关联时请查隔离区。
      </p>
      <div class="tools">
        <input
          v-model.number="operationId"
          type="number"
          min="1"
          aria-label="操作号"
          @input="
            operationSeq++;
            operation = undefined;
            operationError = '';
          "
        />
        <button :disabled="busy" @click="lookup(operationId)">查询操作</button>
      </div>
      <p v-if="operationError" role="alert">{{ operationError }}</p>
      <p v-if="operation" data-operation-result>
        操作 #{{ operation.audit.id }} ·
        {{ actions[operation.audit.action] || "操作" }} ·
        {{ outcomes[operation.audit.outcome] || "待核对" }}
        <span v-if="operation.hold">
          · 隔离 #{{ operation.hold }} ·
          {{ phases[operation.phase || ""] || "未知" }}</span
        >
      </p>
      <div class="line" v-for="a in records.audit" :key="a.id">
        <button data-operation :disabled="busy" @click="lookup(a.id)">
          #{{ a.id }} {{ actions[a.action] || "操作" }} {{ a.object }}
        </button>
        <span>{{ outcomes[a.outcome] || "待核对" }}</span>
        <time>{{ new Date(a.at * 1000).toLocaleString("zh-CN") }}</time>
      </div>
    </section>
    </template>
    </template>
  </component>
</template>
<style scoped>
.rule-list { overflow-wrap: anywhere; }
.rule-list h1 { outline-offset: 4px; }
.rule-list h2 { margin: 24px 0 8px; }
.rule-list summary { color:#6245ac; cursor:pointer; font-weight:500; }
.rule-list .tools { padding-inline:0; margin-top: 24px; border-top: 1px solid var(--wu-divider); padding-top: 18px; flex-wrap: wrap; }
.rule-list .tools h2 { margin: 0 auto 0 0; }
.rule-list p { max-width: 62ch; line-height: 1.7; color: #635875; }
.rule-list button { flex-shrink: 0; }

.cache-hint { margin-bottom: 12px; }
h2[tabindex] { scroll-margin-block-start: 28px; }
h2[tabindex]:focus-visible { outline: 2px solid #7146c1; outline-offset: 3px; }
.quick {
  padding: 20px;
}
.quick nav {
  margin-block: 14px;
}
.quick select {
  border: 1px solid #dedbe8;
  background: white;
  border-radius: 8px;
  padding: 8px 14px;
  margin-left: 12px;
  font: inherit;
  color: inherit;
}
.quick label {
  display: flex;
  align-items: center;
}
.quick .tools {
  justify-content: flex-start;
  gap: 12px;
}
.quick h2 {
  margin-right: auto;
}
.danger {
  color: #9f2631;
  border: 1px solid #d5989f;
  background: #fff7f7;
}
.disposal {
  flex-wrap: wrap;
}
section {
  margin-bottom: 18px;
  padding: 18px 22px;
}
p,
label,
.line {
  margin: 10px 0;
  overflow-wrap: anywhere;
}
.line {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  justify-content: space-between;
  border-top: 1px solid #eeeaf5;
  padding-top: 8px;
}
button,
input {
  flex-shrink: 0;
}
p {
  font-size: 14px;
  color: #625a73;
}

.clean-view .quick {
  padding: 4px;
  overflow: visible;
  margin: 0 0 20px;
}
.quick .time small { padding: 0; }
.quick .time {
  padding: 12px 20px;
  background: #faf9fc;
}
.inv-bar.category,
.inv-bar.protect {
  justify-content: flex-start;
  padding: 12px 24px;
  min-height: 67px;
  gap: 16px;
  border-top: 1px solid #eeebf4;
}
.inv-bar.category button,
.inv-bar.protect button {
  margin-left: auto;
}
.inv-bar.category > svg {
  width: 18px;
  color: #625778;
}
.inv-bar.category b,
.protect b,
.time b {
  font-size: 15px;
}
.inv-bar.category button svg {
  width: 15px;
}
.inv-bar.protect {
  padding: 19px 24px;
  border: 1px solid #e8e4ed;
  border-radius: 15px;
  background: white;
  margin: 20px auto;
}
.clean-view .inv-foot {
  margin-top: 24px;
  padding: 20px 24px;
}
.clean-view .inv-foot > div {
  margin-right: auto;
}
.clean-view .notice {
  margin: 0;
  border-radius: 0;
}
.advanced-clean {
  background: #fff;
  border: 1px solid #e6e1ef;
  border-radius: 12px;
  padding: 14px 22px;
  margin-bottom: 18px;
}
.advanced-clean summary {
  cursor: pointer;
  color: #543a93;
  font-weight: 600;
  line-height: 1.6;
}
.advanced-clean[open] summary {
  margin-bottom: 14px;
}
@media (max-height: 640px) {
  .quick .time { padding: 10px 16px; }
  .inv-bar.category, .inv-bar.protect { padding: 10px 16px; gap: 12px; }
}
</style>
