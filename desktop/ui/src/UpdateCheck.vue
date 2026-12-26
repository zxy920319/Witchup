<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { receiverMessage } from "./receiver";
import { ref, onUnmounted } from "vue";
import { Channel, invoke } from "@tauri-apps/api/core";

import { Boxes } from "@lucide/vue";
const props = defineProps<{ version?: string; receiver?: string }>();
const checked = ref("");
const reasons = {
  no_update: "两个版本相同，无需更新。",
  defer: "发布记录和回退条件尚未确认，暂缓更新。",
  review_source: "签发者或发布渠道已变化，请先核对来源。",
  conflicting_version: "版本与文件内容不一致，请核对原安装包。",
  rollback_review: "目标版本较旧。回退前需保留新增数据和待补报记录。",
  worker_requires_matching_host: "文件组件与当前宿主不匹配，请使用完整安装包。",
};
const activities = {
  scans: "文件扫描",
  transfers: "文件复制",
  holds: "隔离或恢复",
  delegations: "受托任务",
  approvals: "待确认审批",
  receipts: "待补报事件",
  unknown: "状态待核对",
};
type Report = {
  activity?: Partial<Record<keyof typeof activities, boolean>>;
  decision: keyof typeof reasons;
  current: string;
  target: string;
  source: string;
  changed: string[];
  internal: boolean;
};
const report = ref<Report | null>(null);
type Drain = {
  draining: boolean;
  activity: Record<keyof typeof activities, boolean>;
};
const drain = ref<Drain | null>(null);
const waiting = ref(false);
const installing = ref(false);
const progress = ref("");
async function install(offline: boolean) {
  installing.value = true;
  progress.value = offline
    ? "选择清单与安装包，准备离线更新…"
    : "选择发布清单，确认后下载并检查安装包…";
  try {
    const channel = new Channel<string>();
    channel.onmessage = (message) => {
      progress.value = message;
    };
    progress.value = await invoke<string>("install_update", {
      offline,
      progress: channel,
    });
  } catch (error) {
    progress.value = String(error);
    await prepare(null);
  } finally {
    installing.value = false;
  }
}
const lost = ref(false);
let timer = 0;
let closed = false;
onUnmounted(() => {
  closed = true;
  clearTimeout(timer);
});
async function prepare(enable: boolean | null) {
  if (waiting.value || closed) return;
  clearTimeout(timer);
  waiting.value = true;
  try {
    const result = await invoke<Drain>("update_drain", { enable });
    if (
      !result ||
      typeof result.draining !== "boolean" ||
      Object.keys(activities).some(
        (key) =>
          typeof result.activity?.[key as keyof typeof activities] !==
          "boolean",
      )
    )
      throw new Error();
    drain.value = result;
    lost.value = false;
    if (result.draining && !closed)
      timer = window.setTimeout(() => prepare(null), 2000);
  } catch {
    drain.value = null;
    lost.value = true;
  } finally {
    waiting.value = false;
  }
}
const busy = ref(false);
const error = ref(false);
const clients = {
  matched: "与已核验版本一致",
  unavailable: "未找到或无法读取",
  unverified: "版本未核实",
};
const skills = {
  unavailable: "未找到或无法读取",
  unverified: "无法核对，保留原文件",
  matches_embedded: "与已核验 Client 自带版本一致",
  different_preserved: "与已核验 Client 自带版本不同，已保留原文件",
};
const names = {
  codex: "Codex",
  dsh: "DeepSeek Harness",
  agy: "Antigravity CLI",
  grok: "Grok",
  codebuddy: "CodeBuddy",
  gemini: "Gemini CLI",
  opencode: "OpenCode",
};
type Optional = {
  installation: {
    client: keyof typeof clients;
    skill_revision: keyof typeof skills;
  } | null;
  tools: { tool: keyof typeof names; matched_version: string | null }[];
};
const optional = ref<Optional | null>(null);
const probing = ref(false);
const probeError = ref(false);
async function checkOptional() {
  if (probing.value) return;
  probing.value = true;
  optional.value = null;
  probeError.value = false;
  try {
    optional.value = await invoke<Optional>("optional_versions");
    checked.value = new Date().toLocaleTimeString(language());
  } catch {
    probeError.value = true;
  } finally {
    probing.value = false;
  }
}
async function compare() {
  if (busy.value) return;
  busy.value = true;
  error.value = false;
  report.value = null;
  try {
    const result = await invoke<Report | null>("preview_update");
    if (result && !Object.hasOwn(reasons, result.decision)) throw new Error();
    report.value = result;
  } catch {
    error.value = true;
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section class="wu-flat" aria-labelledby="update-heading">
    <div class="wu-panel">
      <div class="wu-row">
        <Boxes />
        <div class="wu-grow">
          <b id="update-heading">{{ tr('组件与版本') }}</b>
          <p>
            WuMode {{ props.version || "" }} ·
            {{ props.receiver === "verified" ? tr('启动时已通过任务组件检查') : receiverMessage(props.receiver) ? displayMessage(receiverMessage(props.receiver)) : props.receiver === "distribution" ? tr('请检查安装包和文件组件') : tr('组件状态待核对') }}
          </p>
          <p v-if="checked && optional" role="status">{{ tr(' 已核对本机文件 · {0}', displayMessage(checked)) }}
          </p>
        </div>
        <button
          class="outline"
          data-optional
          :disabled="probing"
          @click="checkOptional"
        >
          {{ probing ? tr('正在核对…') : tr('检查组件') }}
        </button>
      </div>
      <div class="wu-check-result" aria-live="polite">
        <p v-if="probeError">{{ tr('暂时无法核对可选工具，仍可比较桌面版本。') }}</p>
        <div v-if="optional" class="result">
          <p>
            Client ·
            {{ displayMessage(clients[optional.installation?.client ?? "unavailable"]) }}
          </p>
          <p>
            Skill ·
            {{ displayMessage(skills[optional.installation?.skill_revision ?? "unavailable"]) }}
          </p>
          <dl>
            <div v-for="tool in optional.tools" :key="tool.tool">
              <dt>{{ displayMessage(names[tool.tool]) }}</dt>
              <dd>{{ tool.matched_version ?? tr('未核实') }}</dd>
            </div>
          </dl>
          <p>{{ tr(' 仅显示与已核验文件匹配的版本。未测试登录和协议，也未授予调用权限。 ') }}</p>
        </div>
      </div>
    </div>
    <details class="wu-sheet">
      <summary>{{ tr('比较版本与安装更新') }}</summary>
      <div class="row">
        <p>{{ tr(' 选择已解包的版本目录，比较宿主与文件组件。不会下载、安装或停止任务。 ') }}</p>
        <button
          class="outline"
          type="button"
          data-compare
          :disabled="busy"
          @click="compare"
        >
          {{ busy ? tr('正在核对…') : tr('比较本地版本') }}
        </button>
      </div>
      <div class="wu-check-result" aria-live="polite">
        <p v-if="error">{{ tr(' 无法验证当前安装或所选目录。请使用完整的签名版本，并检查清单、证书与文件。 ') }}</p>
        <div v-if="report" class="result">
          <strong>{{ tr('当前 {0} → 目标 {1}', report.current, report.target) }}</strong>
          <p>{{ displayMessage(reasons[report.decision]) }}</p>
          <ul
            v-if="
              report.activity && Object.values(report.activity).some(Boolean)
            "
            :aria-label="tr('比较时尚未结束的工作')"
          >
            <template v-for="(label, name) in activities" :key="name">
              <li v-if="report.activity[name]">{{ displayMessage(label) }}</li>
            </template>
          </ul>
          <p v-if="report.changed.length">{{ tr(' 变更组件：{0}', report.changed
                .map((name) =>
                  name === "WuMode.exe" ? "桌面宿主" : tr('文件组件'),
                )
                .join("、")) }}
          </p>
          <p>{{ tr(' 清单声明的来源：{0}{1}', report.source, report.internal ? tr('（内部演练）') : "") }}
          </p>
          <p>{{ tr('仅核对本地文件，尚未验证发布记录。') }}</p>
        </div>
      </div>
      <h2>{{ tr('更新准备') }}</h2>
      <p>{{ tr(' 选择已批准的 .release.json 清单。安装前会再次确认，失败时检查 Windows Installer 是否恢复了原版本。 ') }}</p>
      <div class="row">
        <button type="button" :disabled="installing" @click="install(false)">{{ tr(' 下载并安装更新 ') }}</button>
        <button
          type="button"
          class="outline"
          :disabled="installing"
          @click="install(true)"
        >{{ tr(' 使用离线安装包 ') }}</button>
      </div>
      <p role="status">{{ displayMessage(progress) }}</p>
      <p>{{ tr(' 暂停接收新扫描、复制、隔离和受托任务，已有任务可继续。10 分钟后自动解除，不改变托盘暂停设置。 ') }}</p>
      <div class="row">
        <button
          data-drain
          class="outline"
          type="button"
          :disabled="waiting"
          @click="prepare(true)"
        >{{ tr(' 暂停接收新任务 ') }}</button>
        <button
          class="outline"
          type="button"
          :disabled="waiting"
          @click="prepare(null)"
        >{{ tr(' 查看进度 ') }}</button>
        <button
          data-resume
          class="outline"
          type="button"
          :disabled="waiting"
          @click="prepare(false)"
        >{{ tr(' 解除更新暂停 ') }}</button>
      </div>
      <p v-if="lost" role="alert">{{ tr(' 无法核对暂停状态，请重新查看进度。暂勿安装。 ') }}</p>
      <div v-else-if="drain" role="status">
        <p v-if="!drain.draining">{{ tr('未启用更新暂停。') }}</p>
        <p v-else-if="Object.values(drain.activity).some(Boolean)">{{ tr(' 正在等待以下工作结束或完成核对。 ') }}</p>
        <p v-else>{{ tr('本次检查未发现待处理工作。尚未安装或切换版本。') }}</p>
        <template v-for="(label, name) in activities" :key="name">
          <p v-if="drain.activity[name]">{{ displayMessage(label) }}</p>
        </template>
      </div>
    </details>
  </section>
</template>
<style scoped>
h2 {
  color: #6142b8;
  font-size: 15px;
  margin: 20px 0 7px;
}
.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  border-top: 1px solid #eeeaf5;
  padding: 10px 0;
}
.row p {
  flex: 1 1 260px;
}
p {
  color: #595168;
  font-size: 14px;
  margin: 4px 0;
  overflow-wrap: anywhere;
}
.result {
  padding: 12px;
  border-radius: 8px;
  background: #f3eefb;
}
dl {
  margin: 10px 0;
  font-size: 14px;
}
dl div {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: 4px;
  padding: 3px 0;
}
dd {
  margin: 0;
  font-variant-numeric: tabular-nums;
}
</style>
