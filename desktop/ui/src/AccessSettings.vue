<script setup lang="ts">
import { invoke } from "@tauri-apps/api/core";
import { computed, onMounted, onUnmounted, ref } from "vue";
const props = defineProps<{ offline?: boolean; bindingFloor?: number }>();
import { X } from "@lucide/vue";
import LoginEntry from "./LoginEntry.vue";
import ServiceStatus from "./ServiceStatus.vue";
import InstallCheck from "./InstallCheck.vue";
const tabs = ["通用", "AI 与模型", "设备连接", "高级"];
const tab = ref(2);
import ModelSettings from "./ModelSettings.vue";
import UpdateCheck from "./UpdateCheck.vue";
type Status = {
  receiver_check?: "distribution" | "client" | "verified";
  sequence: number;
  check: "checking" | "matched" | "expired" | "mismatch" | "unavailable" | null;
  can_recheck: boolean;
  pairing: {
    origin: string;
    device: string;
    project: string;
    memory_read: boolean | null;
    execution_start: boolean | null;
    vault_manage: boolean | null;
    checked_at: number;
    expires_at: number | null;
  } | null;
  scan: number | null;
  hashing: boolean;
  monitor: [number, { services: boolean; performance: boolean }] | null;
};
const emit = defineEmits<{ close: []; refresh: []; retry: [] }>();
const panel = ref<HTMLDialogElement>();
const previousFocus = document.activeElement;
const status = ref<Status>();
const masked = computed(
  () =>
    props.offline ||
    (!!props.bindingFloor &&
      !(status.value && status.value.sequence >= props.bindingFloor)),
);
const busy = ref(false);
const unavailable = ref(false);
const message = ref("");
const checks = {
  checking: "正在核对启动绑定",
  expired: "原授权已到期，请向 Hub 核对授权。",
  matched: "原绑定已匹配，仅供核对。操作前仍需重新验证。",
  mismatch: "绑定冲突，未切换设备或项目。请用原配对重新连接。",
  unavailable: "无法核对原绑定，请检查 Client 与 Hub 连接。",
};
const scopes = [
  ["Assistant 与 Agent", "仅限当前任务卡的单次批准。可在任务卡请求停止。"],
  ["Home 设备", "本机资源授权不含远端采集。请在对应设备的授权管理中核对。"],
  ["会话索引与正文", "本机监控不读取会话。查看索引和读取正文需要分别授权。"],
  [
    "模型外发与 Harness",
    "本页不提供外发许可。工具登录和模型服务凭据分别管理。",
  ],
];
let epoch = 0,
  timer = 0;
const label = (v: boolean | null) =>
  v === true ? "允许" : v === false ? "拒绝" : "未核实";
async function recheck() {
  if (masked.value || busy.value || !status.value?.can_recheck) return;
  const token = ++epoch;
  clearTimeout(timer);
  busy.value = true;
  message.value = "";
  status.value = {
    ...status.value,
    can_recheck: false,
    pairing: null,
    check: "checking",
  };
  try {
    if (!(await bounded(invoke<boolean>("recheck_binding"))))
      message.value = "无法开始复核。";
  } catch {
    message.value = "复核未确认。";
  } finally {
    if (token === epoch) {
      busy.value = false;
      void update();
    }
  }
}
async function bounded<T>(request: Promise<T>) {
  let deadline = 0;
  try {
    return await Promise.race([
      request,
      new Promise<never>((_, reject) => {
        deadline = window.setTimeout(reject, 4000);
      }),
    ]);
  } finally {
    clearTimeout(deadline);
  }
}
let expiryTimer = 0;
function checkExpiry() {
  clearTimeout(expiryTimer);
  const current = status.value;
  if (current?.check !== "matched") return;
  const end = current.pairing?.expires_at;
  if (end === null) return;
  const left = (end ?? 0) * 1000 - Date.now();
  if (!Number.isSafeInteger(left) || left <= 0) {
    status.value = { ...current, check: "expired", pairing: null };
    return;
  }
  expiryTimer = window.setTimeout(checkExpiry, Math.min(left, 2147483647));
}
async function update() {
  const token = ++epoch;
  clearTimeout(timer);
  try {
    const next = await bounded(invoke<Status>("access_status"));
    if (token !== epoch) return;
    status.value = next;
    checkExpiry();
    unavailable.value = false;
  } catch {
    if (token !== epoch) return;
    status.value = undefined;
    unavailable.value = true;
  }
  timer = window.setTimeout(update, 2000);
}
async function revoke(action: "cancel" | "revoke_monitor", generation: number) {
  if (busy.value) return;
  busy.value = true;
  message.value = "";
  clearTimeout(timer);
  const token = ++epoch;
  try {
    const stopped = await bounded(invoke<boolean>(action, { generation }));
    if (token !== epoch) return;
    message.value = stopped
      ? "已撤销本次授权。"
      : "原授权已结束，未影响新任务。";
    emit("refresh");
  } catch {
    if (token === epoch) message.value = "无法确认撤销，请从托盘核对并停止。";
  } finally {
    if (token === epoch) {
      busy.value = false;
      void update();
    }
  }
}
onMounted(() => {
  document.addEventListener("visibilitychange", checkExpiry);
  panel.value?.showModal();
  void update();
});
onUnmounted(() => {
  document.removeEventListener("visibilitychange", checkExpiry);
  clearTimeout(expiryTimer);
  ++epoch;
  clearTimeout(timer);
  panel.value?.close();
  if(previousFocus instanceof HTMLElement && previousFocus.isConnected) previousFocus.focus();
});
</script>
<template>
  <dialog
    ref="panel"
    aria-labelledby="access-title"
    @cancel.prevent="emit('close')"
  >
    <header>
      <h1 id="access-title">设置</h1>
      <button aria-label="关闭设置" @click="emit('close')"><X /></button>
    </header>
    <div class="settings-tabs">
      <button
        v-for="(label, index) in tabs"
        :key="label"
        :aria-pressed="tab === index"
        @click="tab = index"
      >
        {{ label }}
      </button>
    </div>
    <section v-if="tab === 0">
      <h2>启动与后台</h2>
      <LoginEntry />
      <p>关窗后 WuMode 留在系统托盘。可从托盘打开窗口、停止扫描或退出。</p>
    </section>
    <section v-show="tab === 1">
      <h2>AI 与模型</h2>
      <p>开发工具沿用各自的登录设置。检查安装不会运行任务。</p>
      <InstallCheck v-if="tab === 1" />
      <h2>分析与审核</h2>
      <p>可分别为本机解释和工单审核配置 Ollama 或兼容接口。</p>
      <ModelSettings />
    </section>
    <section v-show="tab === 2">
      <p role="status" v-if="message">{{ message }}</p>
      <p v-if="!status" role="status">
        {{
          unavailable
            ? "暂时无法核对授权，仍可从托盘停止。"
            : "正在读取本机授权…"
        }}
      </p>
      <template v-else>
        <h2>这台电脑</h2>
        <div role="status" class="diagnosis">
          <template v-if="status.receiver_check === 'client'"
            >暂不能接收任务。启动时任务连接组件未通过核验。请在「高级」检查组件版本，更新后重新启动。无需重复配对。</template
          >
          <template v-else-if="status.receiver_check === 'distribution'"
            >此版本未通过任务接收所需的安装检查。请检查安装包和文件组件。</template
          >
          <template v-else-if="status.receiver_check === 'verified'"
            >任务组件已通过启动检查。能否接收任务还需核对项目连接和运行状态。</template
          >
          <template v-else>尚未确认任务组件状态。</template>
          <button class="outline" @click="tab = 3">检查组件</button>
        </div>
        <h2>项目连接</h2>
        <p>
          {{
            offline
              ? "当前离线，本机仍可停止。"
              : masked
                ? "尚未重新核对绑定。"
                : status.check
                  ? checks[status.check]
                  : "还没有本次连接的核对结果。你仍可使用本机功能。"
          }}
        </p>
        <div v-if="!masked && status.check === 'matched' && status.pairing">
          <p>
            Hub 来源 <code>{{ status.pairing.origin }}</code>
          </p>
          <p>
            设备 <code>{{ status.pairing.device }}</code>
          </p>
          <p>
            项目 <code>{{ status.pairing.project }}</code>
          </p>
          <p>
            核对时间
            {{
              new Date(status.pairing.checked_at * 1000).toLocaleString("zh-CN")
            }}
            ·
            {{
              status.pairing.expires_at === null
                ? "Client 回读为长期授权"
                : "授权有效至 " +
                  new Date(status.pairing.expires_at * 1000).toLocaleString(
                    "zh-CN",
                  )
            }}。撤销请前往 Hub 设备授权。
          </p>
          <p>
            启动项目执行 {{ label(status.pairing.execution_start) }} · Memory
            读取 {{ label(status.pairing.memory_read) }} · Vault 管理
            {{ label(status.pairing.vault_manage) }}
          </p>
          <p>项目权限不授予本机目录访问权。</p>
        </div>
        <button
          class="outline"
          v-if="!masked && status.can_recheck"
          data-recheck
          :disabled="busy"
          @click="recheck"
        >
          重新核对原绑定
        </button>
        <button
          v-if="!offline && bindingFloor === Infinity"
          class="outline"
          @click="emit('retry')"
        >
          重试连接检查
        </button>
        <h2>本机临时授权</h2>
        <article>
          <div>
            <b>Vault 文件盘点</b>
            <p>
              {{
                status.scan
                  ? "仅本次所选目录 · " +
                    (status.hashing ? "允许计算内容哈希" : "仅文件信息") +
                    " · 扫描结束失效"
                  : "当前没有已授权的扫描"
              }}
            </p>
            <p>撤销将取消扫描，已有盘点记录保留。</p>
          </div>
          <button
            class="outline"
            data-cancel-scan
            v-if="status.scan"
            :disabled="busy"
            @click="revoke('cancel', status.scan)"
          >
            撤销扫描
          </button>
        </article>
        <article>
          <div>
            <b>资源观察</b>
            <p v-if="status.monitor">
              本次手动开启 · 基础计数{{
                status.monitor[1].services ? " · 服务和监听端口" : ""
              }}{{ status.monitor[1].performance ? " · GPU 和磁盘性能" : "" }}
            </p>
            <p v-else>未开启本机监控</p>
            <p>关窗后继续低频采样，撤销或退出后清空趋势。</p>
          </div>
          <button
            v-if="status.monitor"
            class="outline"
            data-revoke-monitor
            :disabled="busy"
            @click="revoke('revoke_monitor', status.monitor[0])"
          >
            撤销监控
          </button>
        </article>
      </template>
    </section>
    <section v-show="tab === 3">
      <h2>本机接口</h2>
      <ServiceStatus v-if="tab === 3" /><UpdateCheck />
      <h2>其他权限边界</h2>
      <article v-for="[title, note] of scopes" :key="title">
        <div>
          <b>{{ title }}</b>
          <p>{{ note }}</p>
        </div>
      </article>
    </section>
  </dialog>
</template>
<style scoped>
.settings-tabs {
  display: flex;
  gap: 8px;
  flex-wrap: wrap;
  border-bottom: 1px solid #e6e2ed;
  margin-bottom: 16px;
}
.settings-tabs button {
  background: transparent;
  color: #554d65;
  border: none;
  border-bottom: 3px solid transparent;
  border-radius: 0;
  padding: 12px;
}
.settings-tabs button[aria-pressed="true"] {
  color: #6142b8;
  border-color: currentColor;
}
.diagnosis {
  background: #f5f2fb;
  border-radius: 12px;
  padding: 16px;
  line-height: 1.75;
}
.diagnosis button {
  display: block;
  margin-top: 8px;
}

dialog {
  width: min(630px, 92vw);
  max-height: 86vh;
  border: 0;
  border-radius: 16px;
  padding: 24px 28px;
  color: #211a30;
  box-shadow: 0 12px 40px #21183430;
}
dialog::backdrop {
  background: #21183470;
}
header {
  margin-bottom: 14px;
}
h1 {
  font-size: 23px;
}
h2 {
  color: #6142b8;
  font-size: 15px;
  margin: 20px 0 7px;
}
article {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid #eeeaf5;
  padding: 10px 0;
  gap: 12px;
}
article button {
  flex: none;
}
p {
  font-size: 14px;
  color: #595168;
  margin: 4px 0;
  overflow-wrap: anywhere;
}
[role="status"] {
  background: #f3eefb;
  padding: 10px;
  border-radius: 8px;
}
</style>
