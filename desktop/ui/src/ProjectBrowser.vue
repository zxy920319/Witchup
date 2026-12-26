<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { invoke } from "@tauri-apps/api/core";
import { ref, onBeforeUnmount } from "vue";
const emit = defineEmits<{ tasks: [] }>();
const ticket = ref("");
const phases: Record<string, string> = {
  unknown: "执行状态待核实",
  running: "执行中",
  pending: "回执待同步",
  needs_input: "等待答复",
  review: "待审核",
  failed: "执行失败",
  paused: "已暂停",
  retryable: "可手动重试",
  stopped: "已停止",
  done: "工单已完成",
  waiting: "等待中",
  merge: "等待合并",
};
const props = defineProps<{ device: string; origin: string; check?: string }>();
type Check = {
  code: string;
  state: string;
  source: string;
  observed_at: number;
  reason: string;
  next_action: string;
};
const states: Record<string, string> = {
  ready: "可用",
  attention: "需处理",
  blocked: "不可用",
  unknown: "待验证",
  not_applicable: "不适用",
};
const labels: Record<string, string> = {
  PROJECT_MATCH: "项目目录",
  TOOL_APPROVED: "开发授权",
  HOOK_WORKING: "Hook 事件",
  CLIENT_COMPATIBLE: "任务组件",
};
const operation = ref("manual"),
  tool = ref("codex");
type Snapshot = {
  task?: {
    state: string;
    key: string;
    url: string;
    merged?: boolean;
    delivered?: boolean;
    ticketState?: string;
    receipt?: {
      request?: string;
      execution?: string;
      phase: string;
      changed?: boolean;
    };
  };
  readiness?: {
    state: string;
    next: string;
    checks: Check[];
    instances: { instance: string; state: string }[];
    cursorPlan?: string;
  };
  state: string;
  projects?: string[];
  summary?: {
    name: string;
    project_id: string;
    repository?: { full_name: string; target: string };
  };
  match?: string;
  board?: string;
  partial?: boolean;
  directory?: string;
  candidates?: { id: string; path: string; branch: string }[];
};
const ids = ref<string[]>([]),
  selected = ref(""),
  data = ref<Snapshot>(),
  busy = ref(false);
const errors: Record<string, string> = {
  denied: "没有项目摘要读取权限，或授权已收回。请在 Hub 的电脑设置中核对。",
  changed: "项目或设备已变化，请刷新项目。",
  unpaired: "本机连接已断开。",
  unsupported: "当前 Hub 暂不支持项目摘要，仍可使用项目列表和看板。",
  offline: "暂时无法连接 Hub，项目状态未知。",
  unavailable: "查询暂不可用，请核对本机目录和连接。",
};
let seq = 0,
  expiry: ReturnType<typeof setTimeout>;
function clear() {
  ++seq;
  clearTimeout(expiry);
  busy.value = false;
  data.value = undefined;
}
function forget() {
  clear();
  ids.value = [];
  selected.value = "";
  ticket.value = "";
  operation.value = "manual";
}
function hide() {
  if (document.hidden) forget();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  forget();
  document.removeEventListener("visibilitychange", hide);
});
function resetCheck() {
  if (data.value)
    data.value = { ...data.value, readiness: undefined, task: undefined };
}
async function read(mode = "list", choice?: string) {
  const previous = data.value;
  const target = mode === "task" || mode === "open";
  if (mode === "list" || mode === "summary") {
    ticket.value = "";
    operation.value = "manual";
  }
  clear();
  const id = seq;
  if (mode === "list") selected.value = "";
  busy.value = true;
  const project = selected.value || null;
  try {
    const result = await invoke<Snapshot | null>("project_browser", {
      query: {
        device: props.device,
        project,
        locate: mode === "locate",
        choice: choice ?? null,
        task: target ? ticket.value.trim().toUpperCase() : null,
        check:
          mode === "check" || target
            ? { operation: operation.value, tool: tool.value }
            : null,
      },
      pick: mode === "pick",
      open: mode === "open" ? previous?.task?.state : null,
    });
    if (id !== seq) return;
    const value = result ?? previous;
    if (!value) return;
    ids.value = value.projects ?? [];
    if (!ids.value.includes(selected.value)) selected.value = "";
    data.value = value;
  } catch {
    if (id === seq) {
      ids.value = [];
      selected.value = "";
      data.value = { state: "unavailable" };
    }
  } finally {
    if (id === seq) {
      busy.value = false;
      expiry = setTimeout(forget, 60000);
    }
  }
}
</script>
<template>
  <section class="wu-panel project-browser" :aria-label="tr('Hub 项目')">
    <div class="wu-actions">
      <strong>{{ tr('Hub 项目') }}</strong>
      <button class="outline" :disabled="busy" @click="read()">
        {{ ids.length ? tr('刷新列表') : tr('查看项目') }}
      </button>
    </div>
    <p>{{ tr('按当前电脑授权浏览。选择目录仅记录在本机，不改变手机派发权限。') }}</p>
    <select
      v-if="ids.length"
      v-model="selected"
      :aria-label="tr('浏览项目')"
      @change="read('summary')"
    >
      <option value="">{{ tr('选择项目查看摘要') }}</option>
      <option v-for="p in ids" :key="p" :value="p">
        {{ data?.summary?.project_id === p ? data.summary.name : p }}
      </option>
    </select>
    <p v-if="busy" role="status">{{ tr('正在核对项目…') }}</p>
    <p v-else-if="data && errors[data.state]" role="status">
      {{ displayMessage(errors[data.state]) }}
    </p>
    <p v-else-if="data?.state === 'listed' && !ids.length">{{ tr('没有可见项目。') }}</p>
    <template v-if="data?.summary">
      <h3>{{ data.summary.name }}</h3>
      <p v-if="!data.summary.repository">{{ tr('此项目没有绑定仓库，无需选择目录。') }}</p>
      <template v-else>
        <p>
          {{ data.summary.repository.full_name }} ·
          {{ data.summary.repository.target }}
        </p>
        <p v-if="data.directory">{{ tr('已核实本机目录 · {0}', data.directory) }}</p>
        <p v-if="data.match === 'unverified'" role="status">{{ tr(' 未能核实 GitHub 仓库编号，请检查所选目录和 GitHub CLI 登录。原记录未变。 ') }}</p>
        <div class="wu-actions">
          <button class="outline" @click="read('locate')">{{ tr(' 从已授权目录匹配 ') }}</button>
          <button class="outline" @click="read('pick')">{{ tr('选择本机仓库') }}</button>
        </div>
        <p v-if="data.partial">{{ tr('本机盘点不完整，也可以手动选择。') }}</p>
        <p v-if="data.candidates?.length === 0">{{ tr('已盘点的目录中没有匹配项。') }}</p>
        <p v-if="(data.candidates?.length ?? 0) > 1">{{ tr(' 有多个工作树，请选择一个。 ') }}</p>
        <button
          v-for="c in data.candidates"
          :key="c.id"
          class="wu-link"
          @click="read('choose', c.id)"
        >{{ tr(' 核对 {0} · {1}', c.branch, c.path) }}
        </button>
      </template>
    </template>
    <div
      v-if="
        selected &&
        ids.includes(selected) &&
        (data?.summary || data?.state === 'unsupported')
      "
      class="checks"
    >
      <strong>{{ tr('本机就绪检查') }}</strong>
      <div class="wu-actions">
        <select
          :aria-label="tr('要检查的操作')"
          v-model="operation"
          @change="resetCheck"
        >
          <option value="manual">{{ tr('手动接入') }}</option>
          <option value="development">{{ tr('受管开发') }}</option>
          <option value="hook">{{ tr('Hook 接入') }}</option>
        </select>
        <select :aria-label="tr('检查工具')" v-model="tool" @change="resetCheck">
          <option
            v-for="(label, id) in {
              codex: 'Codex',
              dsh: 'DSH',
              agy: 'Antigravity',
              grok: 'Grok',
              codebuddy: 'CodeBuddy',
              cursor: 'Cursor',
              other: tr('其他工具'),
            }"
            :key="id"
            :value="id"
          >
            {{ displayMessage(label) }}
          </option>
        </select>
        <button class="outline" :disabled="busy" @click="read('check')">
          {{ data.readiness ? tr('重新检查') : tr('检查本机') }}
        </button>
      </div>
      <template v-if="operation !== 'hook'">
        <label
          >{{ tr('原工单号 ') }}<input
            v-model="ticket"
            :aria-label="tr('原工单号')"
            maxlength="64"
            autocomplete="off"
            :placeholder="tr('如 WI-031')"
            @input="resetCheck"
          />
        </label>
        <p>
          {{ data.summary?.name || selected }} · {{ tool }} ·
          {{ operation === "manual" ? tr('只读核对') : tr('准备改文件') }}
        </p>
        <p v-if="operation === 'manual'">{{ tr(' 只向已连接的 Hub 核对项目。工单号用于定位，不认领、不创建工作树、不调用模型，也不计费。 ') }}</p>
        <p v-else>{{ tr(' 预检只查询 Hub 与本机回执。到 Hub 原票选同一工具并确认后，工具会在工作树改文件，工单和相关代码可能发送给工具服务商，消耗额度或产生费用。 ') }}</p>
        <div class="wu-actions">
          <button
            class="outline"
            :disabled="busy || !/^[A-Z0-9]+-[0-9]+$/i.test(ticket.trim())"
            @click="read('task')"
          >
            {{ operation === "manual" ? tr('只读核对项目') : tr('核对原票与执行') }}
          </button>
          <button
            v-if="operation === 'development'"
            class="wu-link"
            @click="emit('tasks')"
          >{{ tr(' 查看任务记录 ') }}</button>
        </div>
        <template v-if="data.task">
          <strong
            >{{ data.task.key }} ·
            {{ data.task.delivered ? tr('已交付') : data.task.merged ? tr('已合入 main') : data.task.receipt?.changed ? tr('已记录代码变更') : data.task.state === "checked" ? tr('项目核对完成，工单内容未读取') : data.task.state === "confirm" ? tr('可前往 Hub 确认') : data.task.state === "existing" ? tr('请核对原执行或依赖') : tr('仅提供原票地址') }}</strong
          >
          <p v-if="data.task.receipt">
            {{ tr('{0} · {1}。请在任务记录核对，勿重复派发。 ', displayMessage(phases[data.task.receipt.phase]) || tr('状态待核实'), data.task.receipt.execution || tr('未确认执行编号')) }}</p>
          <p v-if="data.task.state === 'unverified'">{{ tr(' 未能核实票号、工具或授权。请到 Hub 核对后重试。 ') }}</p>
          <p v-if="data.task.state === 'existing'">{{ tr(' 工单状态 {0}。请到原票查看进度，页面不会自动重发。 ', displayMessage(data.task.ticketState)) }}</p>
          <button
            v-if="['checked', 'confirm'].includes(data.task.state)"
            class="outline"
            @click="read('open')"
          >
            {{ data.task.state === "confirm" ? tr('去 Hub 确认派发') : tr('在 Hub 查看原票') }}
          </button>
        </template>
      </template>
      <template v-if="data.readiness">
        <p role="status">
          {{ displayMessage(states[data.readiness.state]) }} · {{ displayMessage(data.readiness.next) }}
        </p>
        <details>
          <summary>{{ tr('查看各项依据') }}</summary>
          <p v-for="c in data.readiness.checks" :key="c.code">
            <b>{{ displayMessage(labels[c.code]) }} · {{ displayMessage(states[c.state]) }}</b> ·
            {{ displayMessage(c.reason) }} · {{ displayMessage(c.next_action) }}
            <small
              >{{ c.source }} ·
              {{ new Date(c.observed_at * 1000).toLocaleString(language()) }}</small
            >
          </p>
          <p v-for="r in data.readiness.instances" :key="r.instance">{{ tr(' 实例 {0} · {1}', r.instance, displayMessage(states[r.state])) }}
          </p>
        </details>
        <div v-if="data.readiness.cursorPlan">
          <p>{{ tr(' 预览 · 将 Cursor 会话启动的旧脚本替换为本机 CLI，保留其余 Hook。核对后在终端应用，再点击「重新检查」。 ') }}</p>
          <input
            readonly
            :aria-label="tr('Cursor 修复命令')"
            :value="
              'wumode hook repair-cursor --apply ' + data.readiness.cursorPlan
            "
            @focus="($event.target as HTMLInputElement).select()"
          />
        </div>
      </template>
    </div>
    <label v-if="selected && ids.includes(selected)"
      >{{ data?.task ? tr('原票地址（可复制）') : tr('Hub 看板地址') }}
      <input
        readonly
        :value="data?.task?.url || origin + '/app/#board?project=' + selected"
        @focus="($event.target as HTMLInputElement).select()"
      />
    </label>
  </section>
</template>
<style scoped>
.project-browser {
  display: grid;
  gap: 10px;
  overflow-wrap: anywhere;
  min-width: 0;
}
.project-browser p,
.project-browser h3 {
  margin: 0;
}
.project-browser select,
.project-browser input {
  width: 100%;
  min-width: 0;
}
.checks {
  display: grid;
  gap: 8px;
  min-width: 0;
}
.checks select {
  width: auto;
  flex: 1;
  min-width: 106px;
}
.checks small {
  display: block;
  color: inherit;
  opacity: 0.8;
}
.checks details p {
  margin-block: 10px;
}
.project-browser button {
  white-space: normal;
  text-align: left;
}
</style>
