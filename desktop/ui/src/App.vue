<script setup lang="ts">
import { invoke } from "@tauri-apps/api/core";
import Report from "./Report.vue";
import Environment from "./Environment.vue";
import ExplainScan from "./ExplainScan.vue";
import ModelReview from "./ModelReview.vue";
import Processes from "./Processes.vue";
import Applications from "./Applications.vue";
import Observer from "./Observer.vue";
import LocalEdits from "./LocalEdits.vue";
import Projects from "./Projects.vue";
import ScanChoices from "./ScanChoices.vue";
import DiskScan from "./DiskScan.vue";
import DeskPanel from "./DeskPanel.vue";
import { computed, nextTick, ref, onMounted, onUnmounted, watch } from "vue";
import {
  Activity,
  Cpu,
  Boxes,
  FolderSync,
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
  TriangleAlert,
} from "@lucide/vue";
import { useInventory } from "./inventory";
import LocalMonitor from "./LocalMonitor.vue";
import type { Metric } from "./monitor";
const metric = ref<Metric>("cpu");
const historyLimit = ref(30);
import SavedAnswer from "./SavedAnswer.vue";
import Proposal from "./Proposal.vue";
import TaskHistory from "./TaskHistory.vue";
import FolderUsage from "./FolderUsage.vue";
const saved = ref<InstanceType<typeof SavedAnswer>>();
import FileReview from "./FileReview.vue";
import Staging from "./Staging.vue";
import Cleanup from "./Cleanup.vue";
type Section =
  | "files"
  | "history"
  | "monitor"
  | "staging"
  | "cleanup"
  | "apps"
  | "tasks"
  | "observe"
  | "edits"
  | "report"
  | "environment"
  | "processes";
const section = ref<Section>("files");
const folders = ref(false);
const startupChecks = {
  checking: "正在通过 Client 核对 Hub 执行记录…",
  matched: "启动时已核对 Hub 执行记录。此结果仅供查看。",
  mismatch: "启动时的执行记录与 Hub 不一致，未接管任务。",
  unavailable: "启动时未能核对 Hub 执行记录。本机盘点仍可使用。",
};
const store = useInventory();
const historyView = computed(() => section.value === "history");
const hash = ref(localStorage.getItem("inventory.hash") === "true");
const reconcile = ref(localStorage.getItem("inventory.reconcile") === "true");
watch([hash, reconcile], () => {
  localStorage.setItem("inventory.hash", String(hash.value));
  localStorage.setItem("inventory.reconcile", String(reconcile.value));
});
const panel = ref<InstanceType<typeof DeskPanel>>();
const size = (n: number | null) => {
  if (n === null) return "未知";
  const index =
    n > 0 ? Math.min(4, Math.floor(Math.log(n) / Math.log(1024))) : 0;
  return (
    (n / 1024 ** index).toLocaleString("zh-CN", { maximumFractionDigits: 1 }) +
    " " +
    ["B", "KiB", "MiB", "GiB", "TiB"][index]
  );
};
const date = (n: number) =>
  new Date(n * 1000).toLocaleString("zh-CN", { hour12: false });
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
  await store.refresh();
  if (active)
    timer = window.setTimeout(
      tick,
      document.hidden
        ? 4000
        : store.busy ||
            store.state.copy?.phase === "copying" ||
            store.state.batch?.some((t) =>
              ["checking", "running", "sending", "syncing"].includes(t.status),
            ) ||
            (store.state.proposal &&
              ![
                "proposed",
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
watch([() => store.models, () => store.minimum], () => {
  clearTimeout(debounce);
  void store.load();
});
async function showTasks() {
  section.value = "tasks";
  await nextTick();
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
    if (!e.repeat) panel.value?.open(page);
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
  if (!focus?.matches("main [data-child],main td details summary")) return;
  if (e.key === "Enter" && focus instanceof HTMLElement) {
    e.preventDefault();
    if (!e.repeat) focus.click();
    return;
  }
  if (e.key === "Backspace" && focus.matches("[data-child]")) {
    e.preventDefault();
    document.querySelector<HTMLButtonElement>("[data-parent]")?.click();
    return;
  }
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    const list = Array.from(
      document.querySelectorAll<HTMLElement>(
        "main [data-child],main td details summary",
      ),
    );
    const index = list.findIndex((node) => node === focus);
    e.preventDefault();
    list[index + (e.key === "ArrowUp" ? -1 : 1)]?.focus();
  }
}
function trayScan() {
  if (!document.querySelector("dialog[open]")) void store.start(false, false);
}
onMounted(() => {
  window.addEventListener("witchup-tray-scan", trayScan);
  void tick();
  window.addEventListener("keydown", keys);
});
onUnmounted(() => {
  active = false;
  clearTimeout(timer);
  clearTimeout(debounce);
  window.removeEventListener("keydown", keys);
  window.removeEventListener("witchup-tray-scan", trayScan);
});
</script>
<template>
  <aside>
    <div class="brand">
      <svg
        width="32"
        height="32"
        viewBox="0 0 64 64"
        fill="none"
        stroke="currentColor"
        stroke-width="6"
        stroke-linecap="round"
        stroke-linejoin="round"
      >
        <path d="M10 17 21 47 32 26 43 47 54 17" />
        <circle cx="32" cy="12" r="1" /></svg
      >Witchup
    </div>
    <p>本机存储</p>
    <button
      :class="{ selected: section === 'files' }"
      @click="section = 'files'"
    >
      <HardDrive />文件盘点
    </button>
    <button
      :class="{ selected: section === 'history' }"
      @click="section = 'history'"
    >
      <History />扫描历史
    </button>
    <button
      data-monitor
      :class="{ selected: section === 'monitor' }"
      @click="section = 'monitor'"
    >
      <Activity />本机监控
    </button>
    <button
      data-staging
      :class="{ selected: section === 'staging' }"
      @click="section = 'staging'"
    >
      <FolderSync />跨卷暂存
    </button>
    <button
      data-cleanup
      :class="{ selected: section === 'cleanup' }"
      @click="section = 'cleanup'"
    >
      <ShieldCheck />清理与恢复
    </button>
    <button
      data-apps
      :class="{ selected: section === 'apps' }"
      @click="section = 'apps'"
    >
      <Boxes />安装清单
    </button>
    <button
      data-processes
      :class="{ selected: section === 'processes' }"
      @click="section = 'processes'"
    >
      <Cpu />本机进程
    </button>
    <button
      data-environment
      :class="{ selected: section === 'environment' }"
      @click="section = 'environment'"
    >
      <Boxes />工具环境
    </button>
    <button
      data-report
      :class="{ selected: section === 'report' }"
      @click="section = 'report'"
    >
      <Clock3 />巡检与报告<span v-if="store.state.capacity_notice" role="alert">
        · 容量提醒</span
      >
    </button>
    <button
      data-editor
      :class="{ selected: section === 'edits' }"
      @click="section = 'edits'"
    >
      <Files />文本编辑
    </button>
    <p>Assistant</p>
    <button
      data-observe
      :class="{ selected: section === 'observe' }"
      @click="section = 'observe'"
    >
      <Clock3 />授权观察
    </button>
    <button
      data-tasks
      :class="{ selected: section === 'tasks' }"
      @click="section = 'tasks'"
    >
      <ListChecks />受托任务{{
        store.state.batch?.length ? " · " + store.state.batch.length : ""
      }}
    </button>
    <SavedAnswer ref="saved" />
    <button class="panel-link" @click="panel?.open('inbox')">设备收件箱</button>
    <button @click="panel?.open('help')">快捷键 · F1</button>
    <button @click="panel?.open('access')"><ShieldCheck />执行与权限</button>
    <button @click="invoke('quit_desktop')">退出 Witchup</button>
  </aside>
  <Proposal
    v-if="store.state.proposal"
    :card="store.state.proposal"
    :paused="store.state.paused"
    @refresh="store.refresh"
  />
  <Observer v-if="section === 'observe'" /><LocalEdits
    v-else-if="section === 'edits'"
  />
  <Report
    v-else-if="section === 'report'"
    :size="size"
    :notice="store.state.capacity_notice"
  />
  <Environment
    v-else-if="section === 'environment'"
    :id="store.last?.id ?? null"
    :key="store.last?.id"
  />
  <Processes v-else-if="section === 'processes'" :size="size" />
  <Applications v-else-if="section === 'apps'" :size="size" />
  <Cleanup v-else-if="section === 'cleanup'" />
  <Staging v-else-if="section === 'staging'" />
  <TaskHistory v-else-if="section === 'tasks'" @open="saved?.select($event)" />
  <LocalMonitor
    v-else-if="section === 'monitor'"
    v-model:metric="metric"
    v-model:limit="historyLimit"
    @vault="section = 'files'"
  />
  <main v-else>
    <header>
      <div>
        <h1>{{ historyView ? "扫描历史" : "文件盘点" }}</h1>
        <span>{{
          historyView
            ? "最近 50 次扫描记录"
            : store.last
              ? "扫描开始于 " + date(store.last.started)
              : "扫描本地磁盘，或单独选择文件夹。"
        }}</span>
      </div>
      <button v-if="store.state.busy" class="outline" @click="store.cancel">
        <Square />取消扫描
      </button>
      <button
        v-else
        :class="historyView ? 'primary' : 'outline'"
        :disabled="store.busy || store.state.paused || !store.state.ready"
        @click="store.start(hash, hash && reconcile)"
      >
        <FolderOpen />{{ store.pending ? "等待选择…" : "选择文件夹" }}
      </button>
    </header>
    <div
      v-if="store.state.startup_check"
      :class="store.state.startup_check === 'matched' ? 'notice' : 'alert'"
      role="status"
    >
      <ShieldCheck />{{ startupChecks[store.state.startup_check] }}
    </div>
    <div
      class="alert"
      v-if="
        store.error ||
        store.state.failure ||
        store.state.paused ||
        (!store.state.ready && store.state.sequence >= 0)
      "
      role="alert"
    >
      <TriangleAlert />{{
        store.error ||
        (store.state.paused
          ? "已暂停新任务，可从托盘恢复。"
          : store.state.failure
            ? "扫描中断，请检查目录权限和文件组件。上次完成的结果已保留。"
            : "文件组件未验证，扫描暂不可用。")
      }}
    </div>
    <div class="notice" v-if="store.state.busy" role="status">
      <progress />正在扫描 · {{ store.state.progress?.files || 0 }} 个文件 ·
      {{ size(store.state.progress?.bytes || 0) }}
    </div>
    <DiskScan
      v-if="!historyView"
      :hash="hash"
      :reconcile="reconcile"
      :size="size"
    />
    <label v-if="!historyView"
      ><input
        type="checkbox"
        v-model="hash"
        :disabled="store.busy"
      />读取文件内容以识别重复项<span
        >仅限本次所选目录，跳过受保护文件和硬链接</span
      ></label
    >
    <label v-if="hash && !historyView">
      <input type="checkbox" v-model="reconcile" :disabled="store.busy" />
      扫描后立即增量复核一次<span
        >生成两次记录，无法确认未变化的文件会重新计算哈希</span
      >
    </label>
    <Projects
      v-if="!historyView && !store.archived"
      :key="store.last?.id"
      :scan="store.last?.id ?? null"
    />
    <ScanChoices v-if="!historyView" :hash="hash" :reconcile="reconcile" />
    <p role="status" v-if="store.history[0]?.status === 'offline'">
      卷离线，本次未更新盘点。恢复后请重新选择目录。
    </p>
    <p role="status" v-if="!historyView && store.last?.status === 'partial'">
      部分项目离线或读取失败，当前仅显示可读取的项目。本次不更新完整基线，也不统计增减。
    </p>
    <template v-if="historyView">
      <section v-if="store.history.length">
        <table>
          <thead>
            <tr>
              <th>开始时间</th>
              <th>扫描范围 · 最近 10 次保留明细</th>
              <th>状态</th>
              <th>文件数</th>
              <th>逻辑大小</th>
              <th>跳过 / 错误</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="row in store.history" :key="row.id">
              <td>{{ date(row.started) }}</td>
              <td style="white-space: normal; overflow-wrap: anywhere">
                {{ row.quick ? "快速 · " : ""
                }}{{ row.ranges?.join("、") || "未记录范围" }}
                <button
                  v-if="row.available"
                  @click="
                    folders = false;
                    section = 'files';
                    store.reopen(row.id);
                  "
                >
                  查看明细</button
                ><small v-else>仅摘要</small>
              </td>
              <td>{{ labels[row.status] }}</td>
              <template
                v-if="row.status === 'complete' || row.status === 'partial'"
                ><td>{{ row.files }}</td>
                <td>{{ size(row.bytes) }}</td>
                <td>
                  {{ row.excluded + row.offline + row.links }} /
                  {{ row.errors }}
                </td></template
              >
              <td v-else colspan="3">—</td>
            </tr>
          </tbody>
        </table>
      </section>
      <section v-else class="empty">
        <Clock3 />
        <h2>暂无扫描记录</h2>
        <span>完成或取消一次扫描后，记录会显示在这里。</span>
      </section>
    </template>
    <template v-else-if="store.last">
      <p class="notice" v-if="store.last.quick">
        快速盘点 · 仅供查看。未读取文件内容，未核实分配空间。
      </p>
      <p class="notice" v-if="store.archived">
        历史快照 · 只读
        <button @click="store.reopen(null)">返回最新结果</button>
      </p>
      <p style="overflow-wrap: anywhere">
        {{ date(store.last.started) }} ·
        {{ store.last.ranges?.join("、") || "未记录范围" }}
      </p>
      <div class="stats">
        <div>
          <span>文件数</span
          ><strong>{{ store.last.files.toLocaleString() }}</strong>
        </div>
        <div>
          <span>逻辑大小</span><strong>{{ size(store.last.bytes) }}</strong>
        </div>
        <div title="按路径统计，硬链接可能重复计入">
          <span>分配空间</span><strong>{{ size(store.last.allocated) }}</strong>
        </div>
      </div>
      <ExplainScan
        v-if="!store.archived"
        :key="store.last.id"
        :id="store.last.id"
        :started="store.last.started"
        :status="store.last.status"
      />
      <p class="meta" v-if="store.last.usn_checked">
        已核对 {{ store.last.usn_checked }} 个文件的 USN，复用
        {{ store.last.reused }} 个哈希
      </p>
      <p class="meta" v-if="store.last.change">
        相比同范围上次完整扫描，新增 {{ store.last.change.added }} 项，减少
        {{ store.last.change.removed }} 项，大小变化
        {{ store.last.change.resized }} 项，净变化
        {{ store.last.change.delta >= 0 ? "+" : "−"
        }}{{ size(Math.abs(store.last.change.delta)) }}。
        <template v-if="store.last.change.same_size">
          大小相同的文件中，{{ store.last.change.same_size.changed }}
          项内容变化，
          {{ store.last.change.same_size.unverified }} 项未核对内容。
        </template>
      </p>
      <p class="meta">
        排除 {{ store.last.excluded }} · 链接 {{ store.last.links }} · 离线
        {{ store.last.offline }} · 无法读取
        {{ store.last.errors }}。分配空间按路径累计，硬链接可能重复计入。
      </p>
      <nav aria-label="盘点视图">
        <button :aria-pressed="!folders" @click="folders = false">
          文件明细
        </button>
        <button data-folders :aria-pressed="folders" @click="folders = true">
          目录占用
        </button>
      </nav>
      <FolderUsage
        v-if="folders"
        :key="store.last.id"
        :id="store.last.id"
        :size="size"
      />
      <section v-else style="overflow-x: auto">
        <div class="tools">
          <label
            ><input
              data-duplicates
              type="checkbox"
              v-model="store.duplicates"
            />仅看重复文件</label
          >
          <label v-if="store.duplicates"
            ><input type="checkbox" v-model="store.large" />至少 16 MiB</label
          >
          <label
            ><input
              data-model-filter
              type="checkbox"
              v-model="store.models"
            />模型候选</label
          >
          <div class="search">
            <Search /><input
              data-filter
              v-model="store.filter"
              type="search"
              placeholder="搜索相对路径"
              aria-label="搜索文件"
            />
          </div>
        </div>
        <p v-if="store.duplicates" class="meta">
          按本次扫描中已核对的相同内容筛选。未启用内容检测时没有匹配项。
        </p>
        <ModelReview
          v-if="store.models && !store.archived"
          :key="
            [store.last.id, store.files.map((f) => f.entry).join(',')].join(':')
          "
          :id="store.last.id"
          :files="store.files"
        />
        <p v-if="store.models" class="meta">
          按当前扫描的相对路径、扩展名和大小筛选。精度来自文件名，未解析模型张量。
        </p>
        <table>
          <thead>
            <tr>
              <th>相对路径</th>
              <th>分类</th>
              <th v-if="store.models">标注精度</th>
              <th>逻辑大小</th>
              <th>分配空间</th>
              <th>操作</th>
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
                {{
                  file.duplicate && !store.models
                    ? file.group_id
                      ? "重复组 " + file.group_id
                      : "内容重复"
                    : labels[file.category]
                }}
              </td>
              <td v-if="store.models">{{ file.precision || "未知" }}</td>
              <td>{{ size(file.bytes) }}</td>
              <td>{{ size(file.allocated) }}</td>
              <td>
                <span
                  v-if="
                    store.archived ||
                    store.last.quick ||
                    (store.last.ranges?.length ?? 0) > 1
                  "
                  >只读</span
                ><FileReview
                  v-else
                  :key="store.last.id + '-' + file.entry"
                  :file="file"
                  :id="store.last.id"
                />
              </td>
            </tr>
          </tbody>
        </table>
        <p class="meta" v-if="!store.files.length">当前页没有匹配文件。</p>
        <footer>
          <button
            aria-label="上一页"
            :disabled="!store.offset"
            @click="store.load(store.offset - 50)"
          >
            <ChevronLeft /></button
          >第 {{ 1 + store.offset / 50 }} 页<button
            aria-label="下一页"
            :disabled="!store.more"
            @click="store.load(store.offset + 50)"
          >
            <ChevronRight />
          </button>
        </footer>
      </section>
    </template>
    <section class="empty" v-else>
      <FolderSearch />
      <h2>{{ store.state.busy ? "等待扫描完成" : "还没有盘点结果" }}</h2>
      <span>文件保留在原位置。关闭窗口后，扫描会在托盘中继续。</span>
    </section>
  </main>
  <DeskPanel ref="panel" @tasks="showTasks" />
</template>
