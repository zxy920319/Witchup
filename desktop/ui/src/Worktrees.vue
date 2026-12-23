<script setup lang="ts">
import { computed, ref, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { FolderOpen, ShieldCheck, RefreshCw } from "@lucide/vue";
import ProjectStar from "./ProjectStar.vue";
import AskIcon from "./AskIcon.vue";
type Item = {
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
    local: number;
    localBytes: number;
    localTypes: Record<string, number>;
    files: number;
    bytes: number;
    types: [string, number][];
  };
};
type RecordRow = {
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
  pending?: boolean;
  freed?: number;
};
type Panel = {
  paused?: boolean;
  next?: number;
  outcome?: {
    removed: number;
    bytes: number;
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
const tab = ref("可清理"),
  path = ref(""),
  busy = ref(""),
  error = ref(""),
  selected = ref<string[]>([]),
  answers = ref<Record<string, Answer>>({});
const pending = computed(() => data.value.items.filter((r) => r.pending));
const query = ref(""),
  folderPick = ref<string[]>([]),
  notice = ref("");
const fmtTime = (t: number) => new Date(t * 1000).toLocaleString();
const short = (s: string) => s.split(/[\\/]/).filter(Boolean).at(-1) || s;
const format = (n: number) =>
  n < 1024
    ? n + " B"
    : n < 1048576
      ? (n / 1024).toFixed(1) + " KiB"
      : n < 1073741824
        ? (n / 1048576).toFixed(1) + " MiB"
        : (n / 1073741824).toFixed(1) + " GiB";
const folders = computed(() =>
  (data.value.folders || []).filter(
    (f) =>
      f.toLowerCase().includes(query.value.trim().toLowerCase()) &&
      !data.value.rules.some((r) => r.path.toLowerCase() === f.toLowerCase()),
  ),
);
const breakdown = computed(() =>
  ["Git 工作树", "临时项目副本", "开发缓存"].map((label, i) => {
    const rows = eligible.value.filter(
      (r) =>
        r.eligible &&
        !r.protected &&
        (i === 0
          ? !r.kind
          : i === 1
            ? r.kind === "临时项目副本"
            : r.kind && r.kind !== "临时项目副本"),
    );
    return {
      label,
      rows,
      count: rows.length,
      size: format(rows.reduce((n, r) => n + (r.facts?.bytes || 0), 0)),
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
const estimate = computed(() =>
  eligible.value.some((r) => !r.facts)
    ? "大小未知"
    : format(eligible.value.reduce((n, r) => n + (r.facts?.bytes || 0), 0)),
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
  rows.some((r) => !r.facts)
    ? "大小待核对"
    : format(rows.reduce((n, r) => n + (r.facts?.bytes || 0), 0));
const total = (rows: RecordRow[]) =>
  format(rows.reduce((n, r) => n + r.bytes, 0));
const batches = computed(() => {
  const map = new Map<string, RecordRow[]>();
  data.value.history.forEach((r, i) => {
    if (r.pending) return;
    const id = r.task || "legacy-" + i;
    const list = map.get(id) || [];
    list.push(r);
    map.set(id, list);
  });
  return [...map].map(([id, rows]) => ({
    id,
    rows,
    first: rows[0],
    ok: rows.filter((r) => !r.skipped),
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
  tab.value = name;
  selected.value = [];
  notice.value = "";
  error.value = "";
  if (name === "待确认" && !models.value.length) void refreshModels();
}
const mode = computed(() =>
  data.value.enabled
    ? data.value.paused
      ? "自动删除已暂停"
      : "自动删除已开启"
    : "自动删除已关闭",
);
const monthly = computed(() =>
  ["Git 工作树", "临时项目副本", "开发缓存"].map((label, i) => {
    const rows = recent.value.filter((r) =>
      !r.kind ? i === 0 : r.kind === "临时项目副本" ? i === 1 : i === 2,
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
};
const reason = (r: Item) =>
  r.protected
    ? "已受保护"
    : r.held
      ? "已暂时保留"
      : reasons[r.reason] || r.reason;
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
  for (const row of tab.value === "待确认" ? pending.value : data.value.items) {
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
async function tick() {
  if (polling) return;
  polling = true;
  try {
    const result = await invoke<Progress | null>("worktree_manager", {
      action: "progress",
      values: [],
    });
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
const showStar = ref(false);
function offerStarOnce() {
  const key = "workspace-star-offered";
  try {
    if (localStorage.getItem(key)) return;
    localStorage.setItem(key, "1");
    showStar.value = true;
  } catch {
    // A storage failure must never turn a successful deletion into an error.
  }
}
async function run(action: string, values: string[] = []) {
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
      answers.value[values.length > 1 ? "group:" + values[0] : values[0]] =
        answer;
      if (values.length > 1 && values === selected.value)
        answers.value.batch = answer;
    } else if (action === "open") await call();
    else {
      const result = await call<Panel | null>();
      if (!result) {
        notice.value = "已取消，未删除任何文件。";
        return;
      }
      const hadCandidates = eligible.value.length > 0;
      const first =
        !data.value.summary &&
        !data.value.items.length &&
        !data.value.history.length;
      data.value = result;
      if (
        first ||
        action === "scan" ||
        (action === "read" &&
          !hadCandidates &&
          !checked.value.length &&
          tab.value === "可清理")
      )
        checked.value = eligible.value.map((r) => r.token);
      else checked.value = chosen.value.map((r) => r.token);
      if (first && !eligible.value.length && pending.value.length)
        changeTab("待确认");
      if (action === "scan" && eligible.value.length) tab.value = "可清理";
      if (action === "clean" || action === "discard") {
        progress.value = null;
        const o = result.outcome;
        if (o)
          checked.value = checked.value.filter((id) => !values.includes(id));
        if (o)
          notice.value =
            "已清理 " +
            o.removed +
            " 个目录 · " +
            format(o.bytes) +
            "，跳过 " +
            o.skips.length +
            " 个。";
      }
      if (
        action === "remove" ||
        (action === "discard" && (result.outcome?.removed ?? 0) > 0)
      )
        offerStarOnce();
      if (action === "remove")
        notice.value = "已删除所选目录，详情见回收记录。";
      if (action === "outputs")
        notice.value = "已清理构建产物，保留了工作树和分支。";
      if (action === "protect") {
        path.value = "";
        folderPick.value = [];
        notice.value = "已添加 " + values.length + " 个保护目录";
      }
      if (action === "release") notice.value = "已解除保护，下次巡检再判断。";
      if (action === "hold")
        notice.value = "已暂时保留 " + values.length + " 项";
      if (action === "scan") {
        progress.value = null;
        notice.value = "扫描完成，本次只检查，未执行删除。";
      }
      if (action === "scan") answers.value = {};
      delete answers.value.batch;
      selected.value = [];
    }
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = "";
  }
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
onMounted(() => {
  void run("read");
  timer = setInterval(tick, 1200);
});
</script>
<template>
  <main class="trees">
    <header>
      <div>
        <h1>Workspace 管理</h1>
        <p v-if="data.summary">
          最近扫描 {{ fmtTime(data.summary.time) }} ·
          {{ data.summary.roots }} 个常用目录 · {{ data.summary.repos }} 个仓库
          <template v-if="data.summary.skipped">
            · {{ data.summary.skipped }} 个目录不可用</template
          >
        </p>
        <p v-else>
          检查常用目录中的工作树、临时副本和开发缓存，手动扫描不会删除文件。
        </p>
      </div>
      <button :disabled="!!busy || !!progress" @click="run('scan')">
        <RefreshCw :size="16" />重新扫描
      </button>
    </header>
    <div class="metrics">
      <div>
        <div class="caption">
          {{ data.enabled ? "近 30 天已回收" : "预计可释放" }}
        </div>
        <strong>{{ data.enabled ? total(recent) : estimate }}</strong>
        {{
          data.enabled
            ? "已清理 " + recent.length + " 个目录"
            : eligible.length + " 个目录符合清理规则"
        }}
        · 文件逻辑大小
      </div>
      <div class="right">
        <b>{{ mode }}</b>
        <p v-if="data.enabled && !data.paused">
          {{
            data.next && data.next * 1000 > Date.now()
              ? "下次预计 " + fmtTime(data.next)
              : "等待空闲巡检"
          }}
        </p>
        <p v-else-if="data.paused">请恢复巡检后再清理。</p>
        <p v-else>可单独手动清理，无需开启自动删除。</p>
        <button v-if="data.enabled" @click="changeTab('回收记录')">
          查看回收记录 →
        </button>
      </div>
    </div>
    <div class="breakdown" v-if="data.enabled && recent.length">
      <div v-for="m in monthly" :key="m.label">
        {{ m.label }} · {{ m.count }} 个 · {{ m.size }}
      </div>
    </div>
    <div class="result" v-if="data.enabled">
      {{
        eligible.length
          ? "还有 " + eligible.length + " 个目录可清理 · " + estimate
          : data.summary
            ? "当前没有符合自动清理条件的目录"
            : "等待首次扫描"
      }}
    </div>
    <div v-if="progress && !progress.cleaning" class="result">
      下方显示上次扫描结果，完成后会自动更新。
    </div>
    <div v-if="progress || busy === 'scan'" role="status" class="scan">
      <progress :value="progress?.done" :max="progress?.total || 1"></progress>
      {{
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
      }}
    </div>
    <p v-else-if="busy || notice" role="status">
      {{
        busy
          ? busy === "ask"
            ? "AI 正在核对用途和删除风险…"
            : "正在处理…"
          : notice
      }}
    </p>
    <div v-if="showStar" class="star-note" role="status">
      <span>WuMode 帮你省了时间？欢迎在 GitHub 上给项目点个 Star。</span>
      <ProjectStar @opened="showStar = false" />
      <button type="button" @click="showStar = false">关闭提示</button>
    </div>
    <button
      v-if="data.outcome && !busy && tab !== '回收记录'"
      @click="changeTab('回收记录')"
    >
      查看此次清理记录 →
    </button>
    <p v-if="error" role="alert">
      {{ error }}
      <button :disabled="!!busy" @click="run('read')">刷新列表</button>
    </p>
    <details v-if="data.outcome?.skips.length" class="log">
      <summary>查看跳过原因</summary>
      <p v-for="r in data.outcome.skips" :key="r.path">
        {{ r.path }} · {{ r.reason }}
      </p>
    </details>
    <div v-if="tab === '待确认'" class="model-picker">
      <b>AI 分析 <small>Beta</small></b>
      <select
        aria-label="分析模型"
        v-model="model"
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
      <button :disabled="loadingModels || !!busy" @click="refreshModels">
        刷新模型
      </button>
      <span
        >{{
          selectedModel?.status || "可在 AI 设置中添加模型"
        }}。发送前需确认，是否删除由你决定。</span
      >
    </div>
    <nav>
      <button
        v-for="name in [
          '可清理',
          '待确认',
          '全部目录',
          '受保护的目录',
          '回收记录',
        ]"
        :key="name"
        :aria-pressed="tab === name"
        @click="changeTab(name)"
        :disabled="!!busy"
      >
        {{ name }}
        {{
          name === "可清理"
            ? eligible.length
            : name === "待确认"
              ? pending.length
              : name === "受保护的目录"
                ? data.rules.length
                : name === "全部目录"
                  ? data.items.length
                  : success.length
        }}
      </button>
    </nav>
    <fieldset :disabled="!!busy">
      <template v-if="tab === '可清理'">
        <div v-if="eligible.length" class="line cleanbar">
          <label
            ><input
              type="checkbox"
              aria-label="全选可清理目录"
              :checked="chosen.length === eligible.length"
              :indeterminate="
                chosen.length > 0 && chosen.length < eligible.length
              "
              @change="
                checkRows(eligible, ($event.target as HTMLInputElement).checked)
              "
            />全选</label
          >
          <strong>已选 {{ chosen.length }} 项 · {{ sum(chosen) }}</strong>
          <button
            class="primary"
            :disabled="!chosen.length || !!progress || data.paused"
            @click="
              run(
                'clean',
                chosen.map((r) => r.token),
              )
            "
          >
            立即清理
          </button>
        </div>
        <p v-if="eligible.length">
          仅清理勾选的目录。确认后会逐项复核，跳过已变化、受保护或正在使用的目录。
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
                  >{{ short(r.path) }}<small>{{ r.path }}</small
                  ><small>{{
                    r.kind
                      ? r.reason
                      : r.branch + " → " + r.target + " · 已确认合并满 24 小时"
                  }}</small></strong
                >
                <b>{{ sum([r]) }}</b>
                <button @click="run('open', [r.token])">打开文件夹</button
                ><button @click="run('protect', [r.path])">保护此目录</button>
              </article>
            </details>
          </div>
        </template>
        <p v-if="!eligible.length && !data.enabled">
          {{
            data.summary
              ? "本次没有符合规则的目录，可在全部目录查看原因。"
              : "请先扫描常用目录。"
          }}
        </p>
        <button
          v-if="pending.length"
          class="review-link"
          @click="changeTab('待确认')"
        >
          另有 {{ pending.length }} 个目录需要确认，不会自动删除　查看 →
        </button>
      </template>
      <template v-else-if="tab === '受保护的目录'">
        <p>保护范围覆盖父目录和子目录。解除保护后不会立即删除。</p>
        <form @submit.prevent="run('protect', [path.trim()])">
          <input
            v-model="path"
            aria-label="文件夹路径"
            placeholder="输入本机文件夹的完整路径"
          /><button type="button" @click="run('pick')">
            <FolderOpen :size="16" />选择文件夹</button
          ><button class="primary" :disabled="!path.trim()">添加保护</button>
        </form>
        <article v-for="r in data.rules" :key="r.id">
          <div class="line">
            <ShieldCheck :size="18" /><strong>{{ r.path }}</strong
            ><button @click="run('release', [r.id])">解除保护</button>
          </div>
        </article>
        <p v-if="!data.rules.length">尚未添加保护目录。</p>
        <div class="line shelf">
          <h2>常用目录</h2>
          <button
            v-if="folderPick.length"
            class="primary"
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
        <p v-if="!folders.length">没有其他匹配的常用目录。</p>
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
          <button @click="run('protect', [f])">保护</button>
        </div>
      </template>
      <template v-else-if="tab === '回收记录'">
        <h2>近 30 天 · 已回收 {{ recent.length }} 个目录</h2>
        <p>
          已移除文件的逻辑大小
          {{
            format(recent.reduce((n, r) => n + r.bytes, 0))
          }}。卷空间变化还会受其他写入影响。
        </p>
        <details v-if="data.history.some((r) => r.pending)">
          <summary>操作中断，结果待核对</summary>
          <p v-for="r in data.history.filter((r) => r.pending)" :key="r.time">
            {{ fmtTime(r.time) }} · {{ r.path }} · 请核对目录和分支
          </p>
        </details>
        <p v-if="!success.length">
          暂无确认成功的回收。{{
            data.enabled
              ? "上次扫描的保留原因见全部目录。"
              : "自动删除已关闭，手动扫描只检查。"
          }}
        </p>
        <details class="batch" v-for="g in batches" :key="g.id">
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
            <b class="amount">{{ total(g.ok) }}</b>
          </summary>
          <p v-for="r in g.fail" :key="r.path">
            {{ r.path }} · 跳过 · {{ r.reason }}
          </p>
          <article v-for="(r, i) in g.ok" :key="i">
            <strong>{{ r.path }}</strong>
            <p>
              {{ new Date(r.time * 1000).toLocaleString() }} · {{ r.repo }}
              <template v-if="r.target"> · 已合入 {{ r.target }}</template>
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
              逻辑大小 {{ format(r.bytes) }} · 卷可用空间变化
              {{
                r.freed == null
                  ? "未测量"
                  : (r.freed < 0 ? "−" : "+") + format(Math.abs(r.freed))
              }}
            </p>
          </article>
        </details>
      </template>
      <template v-else>
        <button
          v-if="tab === '待确认' && pending.length"
          @click="toggle(pending)"
        >
          {{ picked.length === pending.length ? "取消全选" : "全选待确认项" }}
        </button>
        <p v-if="tab === '待确认'">
          未处理的项目会保留。暂时保留后，状态变化时会重新评估。即使已合并，其他项目也可能仍引用这里的文件。
        </p>
        <div v-if="picked.length" class="line selection">
          <strong>已选 {{ picked.length }} 项</strong>
          <button @click="run('ask', selected)">分析所选</button>
          <button
            class="danger"
            :disabled="!!progress || data.paused"
            @click="run('discard', selected)"
          >
            删除所选</button
          ><button @click="run('hold', selected)">暂时保留</button
          ><button
            class="primary"
            @click="
              run(
                'protect',
                picked.map((r) => r.path),
              )
            "
          >
            批量保护
          </button>
        </div>
        <aside v-if="tab === '待确认' && answers.batch">
          <b>所选目录分析 · {{ answers.batch.model }}</b>
          <p v-for="(line, k) in answers.batch.answer" :key="k">{{ line }}</p>
        </aside>
        <p v-if="!groups.length && !busy">
          {{ tab === "待确认" ? "当前没有待确认项。" : "还没有目录记录。" }}
          点击「重新扫描」核对最新状态。
        </p>
        <details v-if="tab === '全部目录'" class="log">
          <summary>扫描详情和跳过原因</summary>
          <p v-for="(n, i) in data.notes" :key="i">
            {{ n.startsWith("@") ? fmtTime(Number(n.slice(1))) : n }}
          </p>
        </details>
        <section v-for="g in groups" :key="g.repo">
          <div class="line project">
            <h2>
              {{ short(g.repo) }} · {{ g.rows.length }} 项<small>{{
                g.repo
              }}</small>
            </h2>
            <button
              v-if="tab === '待确认' && g.tokens.length > 1"
              @click="run('ask', g.tokens)"
            >
              AI 分析这个项目
            </button>
            <button
              v-if="tab === '待确认' && g.rows.length > 1"
              @click="
                run(
                  'protect',
                  g.rows.map((r) => r.path),
                )
              "
            >
              全部保护
            </button>
            <button
              v-if="tab === '待确认' && g.rows.length > 1"
              @click="run('hold', g.tokens)"
            >
              暂时保留全部
            </button>
          </div>
          <aside v-if="answers['group:' + g.tokens[0]]">
            <b>AI · 项目分析 · {{ answers["group:" + g.tokens[0]].model }}</b>
            <p
              v-for="(line, k) in answers['group:' + g.tokens[0]].answer"
              :key="k"
            >
              {{ line }}
            </p>
          </aside>
          <div v-for="[key, rows] in g.sections" :key="key">
            <div class="line reason">
              <strong>{{ key }} · {{ rows.length }} 项</strong
              ><button
                v-if="tab === '待确认' && rows.length > 1"
                @click="toggle(rows)"
              >
                选择此组
              </button>
            </div>
            <article v-for="r in rows" :key="r.token">
              <div class="line">
                <input
                  v-if="tab === '待确认'"
                  v-model="selected"
                  type="checkbox"
                  :value="r.token"
                  :aria-label="r.path"
                /><strong
                  >{{ r.branch
                  }}<template v-if="!r.registration && !r.kind">
                    → {{ r.target }}</template
                  ></strong
                ><strong class="tree-size" title="目录总大小（文件逻辑大小）"
                  >{{ r.size?.partial ? "至少 " : ""
                  }}{{
                    r.size || r.facts
                      ? format(r.size?.bytes ?? r.facts!.bytes)
                      : "大小未统计"
                  }}</strong
                ><span v-if="r.kind">{{ r.kind }}</span
                ><span>{{ status(r) }}</span>
              </div>
              <p v-if="r.size?.partial">{{ r.size.note }}</p>
              <p>
                {{ r.path
                }}<template v-if="r.head"> · {{ r.head.slice(0, 8) }}</template>
              </p>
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
                  @click="run('outputs', [r.token])"
                >
                  仅清理构建产物
                </button>
                <button @click="run('open', [r.token])">打开文件夹</button
                ><button v-if="!r.protected" @click="run('protect', [r.path])">
                  保护此目录</button
                ><button v-if="r.pending" @click="run('hold', [r.token])">
                  暂时保留</button
                ><button
                  v-if="r.pending && !r.protected && !r.held"
                  class="danger"
                  @click="run('remove', [r.token])"
                >
                  {{ r.kind ? "删除目录" : "删除工作树" }}</button
                ><AskIcon
                  v-if="tab === '待确认' && r.pending"
                  @click="run('ask', [r.token])"
                />
              </div>
              <aside v-if="answers[r.token]">
                <b>AI · {{ answers[r.token].model }} · 仅供参考，目录仍保留</b>
                <p>{{ answers[r.token].answer.decision }}</p>
                <p>依据　{{ answers[r.token].answer.evidence }}</p>
                <p>风险　{{ answers[r.token].answer.limits }}</p>
                <p>建议　{{ answers[r.token].answer.next }}</p>
              </aside>
            </article>
          </div>
        </section>
      </template>
    </fieldset>
  </main>
</template>
<style scoped>
.star-note {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  padding: 10px 14px;
  background: #f3efff;
  color: #483677;
  border-radius: 10px;
}
.star-note span {
  flex: 1 1 240px;
}

.breakdown {
  display: flex;
  flex-wrap: wrap;
  gap: 8px 26px;
  color: #514676;
  font-size: 14px;
  margin: 12px 0;
}
.model-picker {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 13px;
  margin: 18px 0;
  color: #57556d;
}
.model-picker small {
  color: #6444ae;
  background: #f2edff;
  border-radius: 5px;
  padding: 2px 6px;
}
.model-picker select {
  max-width: min(100%, 520px);
  padding: 6px;
  border-radius: 6px;
  border: 1px solid #dadbe4;
  background: white;
}
.tree-size {
  flex: none;
  margin-left: auto;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.actions .danger {
  color: #aa2828;
}
.trees {
  margin: 0;
  max-width: none;
  width: 100%;
  height: 100vh;
  overflow: auto;
  background: white;
  color: #232638;
  padding: 32px 40px;
  line-height: 1.55;
  overflow-wrap: anywhere;
  box-sizing: border-box;
  display: block;
}
header,
nav,
form,
.line,
button {
  display: flex;
  align-items: center;
  gap: 10px;
}
header {
  justify-content: space-between;
}
h1 {
  font-size: 23px;
  margin: 0;
}
h2,
strong {
  flex: 1;
  font-size: 15px;
  margin: 0;
}
h2 {
  color: #565172;
  font-size: 14px;
}
p {
  font-size: 14px;
  color: #626677;
  margin: 6px 0 12px;
}
nav {
  margin: 20px 0;
  border-bottom: 1px solid #e6e5ec;
}
fieldset {
  border: 0;
  padding: 0;
  min-width: 0;
  margin: 0;
}
button,
summary {
  cursor: pointer;
  color: #6144a9;
  background: transparent;
  border: 0;
  padding: 8px;
  font-size: 14px;
  white-space: nowrap;
}
button:hover,
aside,
.selection {
  background: #f5f2fb;
}
button[aria-pressed="true"] {
  border-bottom: 2px solid #6741b6;
  border-radius: 0;
  font-weight: 650;
}
button.primary {
  color: white;
  background: #6645ad;
  border-radius: 7px;
  padding: 8px 14px;
}
.favorites {
  display: grid;
  gap: 6px;
  margin-top: 18px;
  font-size: 14px;
}
.favorites select {
  width: 100%;
  min-width: 0;
  padding: 9px;
  border-radius: 6px;
  border: 1px solid #d5d3df;
  background: white;
}
form input {
  flex: 1;
  min-width: 0;
  border: 1px solid #d5d3df;
  border-radius: 7px;
  padding: 10px;
}
section,
form {
  margin-top: 22px;
}
article {
  padding: 16px 0;
  border-bottom: 1px solid #ecebf0;
}
.actions {
  gap: 4px;
}
aside,
.selection {
  padding: 12px;
  border-radius: 8px;
}
.selection {
  position: sticky;
  top: 0;
}
span {
  font-size: 13px;
  color: #775322;
}
[role="alert"] {
  color: #a63626;
}
input[type="checkbox"] {
  width: 16px;
  height: 16px;
}
.metrics {
  display: grid;
  grid-template-columns: 1fr auto;
  align-items: center;
  padding: 16px 0;
  border-block: 1px solid #ecebf0;
  color: #666575;
  font-size: 13px;
}
.metrics strong {
  display: block;
  color: #222333;
  font-size: 34px;
  font-variant-numeric: tabular-nums;
}
.metrics div:last-child strong {
  color: #6941ad;
}
.result {
  margin: 12px 0;
  font-size: 13px;
}
.result span {
  color: #605f70;
}
.project {
  padding: 10px 0;
  border-bottom: 1px solid #e8e5ee;
}
.project h2 {
  color: #282434;
  font-size: 17px;
}
.reason {
  padding: 10px 0;
}
.reason strong {
  font-weight: 500;
  color: #715423;
  font-size: 14px;
}
.folder {
  padding: 10px 0;
  border-bottom: 1px solid #f0eef4;
}
.filter {
  width: 100%;
  padding: 10px;
  border: 1px solid #dbd8e6;
  border-radius: 8px;
}
.shelf {
  margin: 24px 0 10px;
}
small {
  display: block;
  color: #717183;
  font-size: 12px;
  font-weight: 400;
}
.scan {
  font-size: 13px;
  color: #6144a9;
}
.scan progress {
  display: block;
  width: 100%;
  accent-color: #6645ad;
}
.log {
  max-height: 210px;
  overflow: auto;
}
nav {
  gap: 4px;
}
nav button {
  padding-inline: 10px;
}
.trees button:disabled {
  opacity: 0.55;
  cursor: default;
}
.trees {
  padding: 22px 30px;
}
.trees fieldset {
  margin: 0;
}
.project {
  flex-wrap: wrap;
}
.right {
  text-align: right;
}
.right button {
  margin-left: auto;
}
.right b {
  color: #504279;
}
.right p {
  margin: 4px 0;
}
.cleanbar {
  background: #f5f2fb;
  position: sticky;
  top: 0;
  z-index: 2;
  border-radius: 10px;
  padding: 12px 16px;
  margin-bottom: 10px;
}
.cleanbar label,
.category {
  display: flex;
  align-items: center;
  gap: 12px;
}
.category {
  align-items: flex-start;
  padding: 0 16px;
  border-bottom: 1px solid #eeebf3;
}
.category > input {
  margin-top: 22px;
  flex-shrink: 0;
}
.category details {
  flex: 1;
  min-width: 0;
}
.category summary,
.batch summary {
  cursor: pointer;
  padding: 18px 0;
  color: #42375c;
  font-size: 15px;
}
.amount {
  float: right;
  font-variant-numeric: tabular-nums;
}
.candidate strong {
  min-width: 160px;
}
.candidate small {
  font-weight: 400;
}
.candidate {
  flex-wrap: wrap;
}
.review-link {
  margin-top: 20px;
  white-space: normal;
  text-align: left;
}
.danger {
  color: #ac3434;
}
nav,
.selection {
  flex-wrap: wrap;
}
.caption {
  font-size: 14px;
}
.batch {
  border-bottom: 1px solid #eee;
}
button:disabled {
  opacity: 0.55;
  cursor: default;
}
@media (max-width: 700px) {
  .trees {
    padding: 18px;
  }
  .metrics {
    grid-template-columns: 1fr;
  }
  .right {
    text-align: left;
  }
  .right button {
    margin-left: 0;
  }
  .cleanbar {
    flex-wrap: wrap;
  }
  nav {
    gap: 2px;
  }
}
</style>
