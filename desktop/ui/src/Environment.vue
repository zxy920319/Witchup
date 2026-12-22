<script setup lang="ts">
import { ref, computed, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{
  id: number | null;
  reason?: string;
  quick?: boolean;
  ranges?: string[];
  scanning?: boolean;
}>();
const emit = defineEmits<{ rescan: []; refresh: [] }>();
const errors: Record<string, string> = {
  skill_limit: "超过 512 个 Skill 或路径超过 512 字节，请缩小扫描范围。",
  config_limit: "配置超过 256 KiB、512 个条目或嵌套过深，请精简后重试。",
  config_invalid: "请修正 JSON 格式，检查重复键和各配置段的对象结构。",
};
async function scan() {
  if (busy.value || props.scanning) return;
  const token = ++turn;
  busy.value = true;
  info.value = "";
  try {
    const started = await invoke<boolean>("pick_scan", {
      regular: true,
      hash: false,
      reconcile: false,
      excludePrivate: false,
    });
    if (token !== turn) return;
    if (started) {
      emit("refresh");
      info.value = "已开始常规扫描，完成后请核对新范围。";
    } else info.value = "已取消扫描";
  } catch {
    if (token === turn) info.value = "无法开始扫描，请检查目录权限和文件组件。";
  } finally {
    busy.value = false;
  }
}
type Item = {
  kind: "agent" | "mcp" | "plugin" | "skill";
  name: string;
  origin: string;
  state: string;
  flags: string[];
};
type Report = {
  run: number;
  items: Item[];
  baseline: boolean;
  added: string[];
  removed: string[];
  changed: string[];
};
const tabs = [
  "Agent",
  "项目",
  "Skills",
  "MCP",
  "插件",
  "安装明细",
  "重复与风险",
  "扫描说明",
];
const names = { agent: "Agent", skill: "Skills", mcp: "MCP", plugin: "插件" };
const outcomes: Record<string, string> = {
  verified: "已核验同步结果",
  conflict: "保留了本地修改，请核对新旧 Skill 目录。",
  cancelled: "已取消",
  saved: "已保存本范围基线",
  unconfirmed: "结果未确认，请核对目录",
};
const selected = ref("Skills"),
  report = ref<Report>(),
  busy = ref(false),
  info = ref(""),
  raw = ref(""),
  filter = ref(""),
  runs = ref<[number, string][]>([]);
let turn = 0;
const shown = computed(
  () =>
    report.value?.items.filter(
      (r) =>
        (selected.value === "安装明细" ||
          (selected.value === "重复与风险"
            ? r.flags.length > 0
            : selected.value === names[r.kind])) &&
        [r.name, r.origin, ...r.flags].some((m) =>
          m.toLowerCase().includes(filter.value.toLowerCase()),
        ),
    ) ?? [],
);
const request = (action: object) => invoke("environment_action", { action });
async function run(kind: string) {
  if (busy.value) return;
  const id = ++turn;
  const action =
    kind === "review"
      ? { kind, id: props.id, config: raw.value }
      : kind === "baseline"
        ? { kind, id: props.id }
        : { kind };
  if (kind === "review") {
    report.value = undefined;
  }
  busy.value = true;
  info.value = "";
  try {
    const next = await request(action);
    if (turn !== id) return;
    if (kind === "review") {
      const received = next as Report;
      if (received.run !== props.id || document.hidden)
        throw new Error("scope changed");
      raw.value = "";
      report.value = received;
      filter.value = "";
    } else if (kind === "history") runs.value = next as [number, string][];
    else {
      info.value = outcomes[String(next)] ?? outcomes.unconfirmed;
      if (next === "saved") report.value = undefined;
      if (kind === "sync") {
        const history = await request({ kind: "history" });
        if (id === turn) runs.value = history as [number, string][];
      }
    }
  } catch (e) {
    if (id === turn)
      info.value =
        kind === "review"
          ? (errors[String(e)] ??
            "无法完成核对。请检查扫描明细和附加 JSON，可在本页修正后重试。")
          : outcomes.unconfirmed;
  } finally {
    busy.value = false;
  }
}
function clear() {
  ++turn;
  raw.value = "";
  report.value = undefined;
  info.value = "";
  filter.value = "";
  runs.value = [];
}
function hide() {
  if (document.hidden) clear();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  clear();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <main>
    <header>
      <div>
        <h1>工具环境</h1>
        <span>本机静态核对 · 不读取会话，不执行配置中的命令</span>
      </div>
      <button
        data-env-review
        :disabled="busy || scanning || !id || !!reason"
        @click="run('review')"
      >
        核对当前范围
      </button>
    </header>
    <p v-if="id">
      扫描 #{{ id }} ·
      {{ quick === undefined ? "模式未知" : quick ? "快速扫描" : "常规扫描" }} ·
      {{ ranges?.join("、") || "范围未提供" }}
    </p>
    <p v-else>请先选择项目目录完成扫描。</p>
    <button class="outline" :disabled="busy || scanning" @click="scan">
      {{ scanning ? "正在扫描…" : "选择项目目录并常规扫描" }}
    </button>
    <p v-if="reason" class="notice">
      扫描 #{{ id }} · {{ reason }}。工具环境需要最新且完整的目录扫描。<button
        @click="$emit('rescan')"
      >
        返回文件盘点，选择项目目录
      </button>
    </p>
    <details>
      <summary>附加已脱敏的项目配置（可选）</summary>
      <p>
        仅粘贴去除密钥与个人信息的 JSON。支持
        mcpServers、mcp_servers、mcp、plugins 和 skills
        对象。同一份配置里名称与设置都相同的 MCP
        只列一次，设置不同的分别显示。只在本次显示静态标记，不保存配置正文。
      </p>
      <textarea
        v-model="raw"
        autocomplete="off"
        spellcheck="false"
        :disabled="busy"
        maxlength="262144"
        aria-label="脱敏配置"
      />
    </details>
    <p v-if="busy || info" role="status">{{ busy ? "正在核对…" : info }}</p>
    <nav>
      <button
        v-for="tab in tabs"
        :key="tab"
        :aria-pressed="tab === selected"
        @click="
          selected = tab;
          filter = '';
        "
      >
        {{ tab }}
      </button>
    </nav>
    <section v-if="selected === '扫描说明'">
      <p>
        只使用最新扫描范围中可见的 SKILL.md 和手动提供的配置。不会遍历私人 Agent
        目录，不处理会话索引。启用只表示配置声明，实际运行状态未知。
      </p>
      <p>
        基线按扫描根身份和排除范围独立保存。未启用内容检测时不判断内容变化。隐藏名称不能用作身份依据。
      </p>
    </section>
    <section v-else-if="report">
      <p v-if="!report.items.length">当前范围未发现 Skill 或附加配置。</p>
      <template v-if="selected === '项目'">
        <h2>当前扫描范围 · #{{ report.run }}</h2>
        <p v-if="!report.baseline">尚无本机基线，未计算差异。</p>
        <template v-else
          ><p>新增 {{ report.added.length }} · {{ report.added.join("、") }}</p>
          <p>
            移除 {{ report.removed.length }} · {{ report.removed.join("、") }}
          </p>
          <p>
            内容变化 {{ report.changed.length }} ·
            {{ report.changed.join("、") }}
          </p></template
        >
        <button class="outline" :disabled="busy" @click="run('baseline')">
          保存当前 Skill 基线
        </button>
      </template>
      <template v-else>
        <input
          aria-label="筛选环境项目"
          type="search"
          v-model="filter"
          placeholder="名称、来源或风险"
        />
        <p v-if="!shown.length">本次没有匹配条目</p>
        <table v-else>
          <thead>
            <tr>
              <th>类型</th>
              <th>名称</th>
              <th>来源</th>
              <th>声明</th>
              <th>待核对</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(row, i) in shown" :key="i">
              <td>{{ names[row.kind] }}</td>
              <td>{{ row.name }}</td>
              <td>{{ row.origin }}</td>
              <td>{{ row.state }}</td>
              <td>{{ row.flags.join("、") || "—" }}</td>
            </tr>
          </tbody>
        </table>
      </template>
    </section>
    <section v-if="selected === 'Skills'">
      <h2>Witchup Skill</h2>
      <p>独立操作，仅同步当前用户的官方 Skill。不会启动 Agent 或连接 Hub。</p>
      <button
        data-sync-skill
        class="outline"
        :disabled="busy"
        @click="run('sync')"
      >
        同步官方 Skill…
      </button>
      <button class="outline" :disabled="busy" @click="run('history')">
        查看同步记录
      </button>
      <p v-for="([at, state], i) in runs" :key="i">
        {{ new Date(at * 1000).toLocaleString() }} ·
        {{ outcomes[state] || outcomes.unconfirmed }}
      </p>
    </section>
  </main>
</template>
<style scoped>
nav {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin: 16px 0;
}
details,
section {
  padding: 14px;
  background: #f7f6fb;
  border-radius: 10px;
  margin: 12px 0;
  overflow-wrap: anywhere;
}
textarea,
input {
  padding: 9px;
  border-radius: 6px;
  border: 1px solid #c8c3d6;
}
textarea {
  width: 100%;
  min-height: 84px;
}
td,
th {
  text-align: left;
  overflow-wrap: anywhere;
  white-space: normal;
}
</style>
