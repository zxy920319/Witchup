<script setup lang="ts">
import { ref, onBeforeUnmount, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
type Assessment = {
  decision: string;
  evidence: string;
  limits: string;
  next: string;
};
const assessment = ref<Assessment>();
type Home = {
  device: string;
  project: string;
  sensor: string;
  unit: string;
  count: number;
  latest: [number, number] | null;
  peak: [number, number] | null;
  median: number | null;
  recent: boolean;
  spike: boolean | null;
};
const offline = ref(false),
  cpu = ref(false),
  input = ref(""),
  device = ref<string>(),
  summaries = ref<Home[]>([]);
function switchSource() {
  stop("");
  offline.value = !offline.value;
}
type Choice = { name: string; token: string };
const statusLabels = { available: "可用", unknown: "未知", missing: "缺失" };
type Reading = {
  report?: {
    repository: string;
    worktrees: number;
    captured: number;
    tools: Record<"git" | "python" | "node", keyof typeof statusLabels>;
  } | null;
  project: string;
  scan: number;
  at: number;
  files: number;
  bytes: number;
  partial: boolean;
  change: number | null;
  ttl: number;
};
const choices = ref<Choice[]>([]),
  reading = ref<Reading | null>(null),
  busy = ref(false),
  message = ref("");
let epoch = 0,
  timer: number | undefined,
  expiry: number | undefined,
  deadline = 0;
function stop(note = "已停止观察") {
  const stopped = ++epoch;
  window.clearTimeout(timer);
  window.clearTimeout(expiry);
  deadline = 0;
  input.value = "";
  cpu.value = false;
  device.value = undefined;
  summaries.value = [];
  assessment.value = undefined;
  reading.value = null;
  choices.value = [];
  busy.value = false;
  message.value = note;
  void invoke("stop_observing").catch(() => {
    if (epoch === stopped) message.value = "请关闭窗口以确保停止观察";
  });
}
function hidden() {
  if (document.hidden) stop();
}
onMounted(() => document.addEventListener("visibilitychange", hidden));
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", hidden);
  stop();
});
async function run(action: string, token?: string) {
  if (busy.value || document.hidden) return;
  if (deadline && performance.now() >= deadline) return stop();
  const id = ++epoch;
  busy.value = true;
  choices.value = [];
  message.value = "";
  const request =
    action === "home.open"
      ? { action, input: input.value, cpu: cpu.value }
      : action === "vault.project" && input.value.trim()
        ? { action, token, report: input.value }
        : token
          ? { action, token }
          : { action };
  input.value = "";
  cpu.value = false;
  device.value = undefined;
  summaries.value = [];
  assessment.value = undefined;
  try {
    const view = await invoke<{
      home: Home | null;
      summaries: Home[];
      assessment?: Assessment;
      device?: string;
      choices: Choice[];
      reading: Reading | null;
    }>("observe_local", { request });
    if (id !== epoch) return;
    if (document.hidden || (deadline && performance.now() >= deadline))
      return stop();
    if (offline.value) {
      device.value = view.device;
      if (action === "home.summary" || action === "home.device")
        assessment.value = view.assessment;
      if (action === "home.device") {
        if (!view.summaries?.length) return stop();
        summaries.value = view.summaries;
        choices.value = view.choices;
      } else if (action === "home.revoke") {
        if (!view.choices.length) return stop("已撤销全部传感器授权。");
        choices.value = view.choices;
        message.value = "已撤销所选传感器，其他授权的到期时间不变。";
      } else if (token) {
        choices.value = view.choices ?? [];
        if (!view.home) return stop();
        summaries.value = [view.home];
      } else {
        choices.value = view.choices;
        message.value = "请选择已确认的样本。";
      }
    } else if (!token) {
      choices.value = view.choices;
      message.value = choices.value.length
        ? "请选择一个项目并核对系统确认框中的目录。"
        : "没有已登记的项目。";
    } else {
      if (view.reading) reading.value = view.reading;
      if (!reading.value || !reading.value.ttl) return stop();
      timer = window.setTimeout(() => run("vault.summary", token), 5000);
    }
    if (!deadline) {
      const ms = Math.min(120, reading.value?.ttl ?? 120) * 1000;
      deadline = performance.now() + ms;
      expiry = window.setTimeout(() => stop("授权已到期，请重新选择。"), ms);
    }
  } catch {
    if (id === epoch)
      stop(
        offline.value && action === "home.open"
          ? "请核对样本格式和授权。仅含 CPU 样本时需要单独勾选 CPU 统计。"
          : "观察失败，请核对输入、权限和数据来源。",
      );
  } finally {
    if (id === epoch) busy.value = false;
  }
}
</script>
<template>
  <main>
    <header><h1>授权观察</h1></header>
    <section>
      <button @click="switchSource">
        {{ offline ? "清空并切换到本机项目" : "清空并切换到 Home 离线报告" }}
      </button>
      <template v-if="offline">
        <h2>Home 离线报告</h2>
        <p>
          仅分析手动提供的最近 24 小时样本，不连接设备。每项最多 3000 条，时间为
          Unix 秒。请勿输入凭据。未勾选 CPU 时会跳过标记为 CPU
          的样本，其他传感器仍可核对。
        </p>
        <template v-if="!busy && !choices.length && !summaries.length">
          <textarea
            v-model="input"
            aria-label="离线样本"
            rows="5"
            maxlength="524288"
            spellcheck="false"
            placeholder='{"project":"demo","device":"pi","sensors":[{"id":"sensor.pi_cpu","unit":"%","cpu":true,"rows":[[1700000000,25]]}]}'
          />
          <label
            ><input type="checkbox" v-model="cpu" />允许此次 CPU 统计</label
          >
          <button :disabled="!input.trim()" data-open @click="run('home.open')">
            核对设备与传感器
          </button></template
        >
        <button
          v-if="device && choices.length > 1"
          data-device
          @click="run('home.device', device)"
        >
          汇总本设备已授权的 {{ choices.length }} 项
        </button>
        <section v-if="assessment" data-assessment>
          <h3>离线样本解读</h3>
          <p>{{ assessment.decision }} {{ assessment.evidence }}</p>
          <p>{{ assessment.limits }} {{ assessment.next }}</p>
          <small>按本机规则生成，未调用模型。</small>
        </section>
        <article v-for="home in summaries" :key="home.sensor">
          <h3>{{ home.project }} / {{ home.device }} · {{ home.sensor }}</h3>
          <p>24 小时内 {{ home.count }} 条样本</p>
          <p v-if="!home.recent">样本不足或已过期，无法判断当前状态。</p>
          <template v-if="home.latest && home.peak">
            <p>
              最新 {{ home.latest[1] }}{{ home.unit }} ·
              {{ new Date(home.latest[0] * 1000).toLocaleString() }}
            </p>
            <p>
              中位数 {{ home.median }}{{ home.unit }} · 峰值 {{ home.peak[1]
              }}{{ home.unit }} ·
              {{ new Date(home.peak[0] * 1000).toLocaleString() }}
            </p>
            <p v-if="home.spike !== null">
              {{
                home.spike
                  ? "CPU 峰值高于中位数至少 30 个百分点。"
                  : "未达到峰值提示条件。"
              }}仅凭 CPU 无法判定故障。
            </p>
          </template>
        </article>
      </template>
      <template v-else>
        <h2>本机项目报告</h2>
        <label v-if="choices.length"
          >可选 · 对照 Vault 摘要
          <textarea
            v-model="input"
            aria-label="Vault 摘要"
            rows="4"
            maxlength="2048"
            spellcheck="false"
            placeholder='{"source":"Vault","project":"alpha","repository":"org/repo","files":12,"bytes":120,"worktrees":1,"partial":false,"captured":100,"tools":{"git":"available","python":"unknown","node":"missing"}}'
          />
          选择项目前可粘贴摘要。项目名、文件数、字节数和扫描完整性必须一致。请勿输入正文、路径或凭据。
        </label>
        <p>
          仅显示最近一次扫描的文件统计。每 5 秒检查更新，最多 2 分钟。未核对 Git
          或 Hub，不读取正文。
        </p>
        <button
          v-if="!busy && !reading && !choices.length"
          data-list
          @click="run('vault.list')"
        >
          列出已登记项目
        </button>
      </template>
      <div v-for="(c, i) in choices" :key="c.token">
        <button
          data-project
          @click="run(offline ? 'home.summary' : 'vault.project', c.token)"
        >
          {{ i + 1 }} · {{ c.name }}
        </button>
        <button
          v-if="offline"
          class="outline"
          data-revoke
          :aria-label="'撤销 ' + c.name"
          @click="run('home.revoke', c.token)"
        >
          撤销
        </button>
      </div>
      <button
        v-if="busy || reading || choices.length || summaries.length || input"
        data-stop
        @click="stop()"
      >
        停止并清空
      </button>
      <p role="status">{{ message }}</p>
      <article v-if="reading">
        <h3>{{ reading.project }} · 第 {{ reading.scan }} 次扫描</h3>
        <p>
          {{ new Date(reading.at * 1000).toLocaleString() }} ·
          {{ reading.partial ? "结果不完整" : "扫描完成" }}
        </p>
        <p>
          {{ reading.files.toLocaleString() }} 个文件 ·
          {{ reading.bytes.toLocaleString() }} 字节
        </p>
        <section v-if="reading.report">
          <h3>手动摘要 · {{ reading.report.repository }}</h3>
          <p>
            采集于
            {{ new Date(reading.report.captured * 1000).toLocaleString() }} ·
            {{ reading.report.worktrees }} 个工作树
          </p>
          <p>
            Git {{ statusLabels[reading.report.tools.git] }} · Python
            {{ statusLabels[reading.report.tools.python] }} · Node
            {{ statusLabels[reading.report.tools.node] }}
          </p>
          <p>
            项目名、数量、大小和完整性与本机一致。仓库、工作树和工具来自所填摘要，未独立核实。下次扫描后清除。
          </p>
        </section>
        <p>容量变化（字节） {{ reading.change ?? "暂无可比扫描" }}</p>
      </article>
    </section>
  </main>
</template>
