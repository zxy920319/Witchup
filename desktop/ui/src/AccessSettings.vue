<script setup lang="ts">
import { ui, locale, setLanguage, saveFailed } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { computed, onMounted, onUnmounted, nextTick, ref } from "vue";
const props = defineProps<{
  startTab?: number;
  models?: boolean;
  projectLabel?: string;
  paused?: boolean;
  offline?: boolean;
  bindingFloor?: number;
}>();
import Feedback from "./Feedback.vue";
import { Plus, X, PanelLeft, HardDrive, Activity, ShieldCheck, RefreshCw } from "@lucide/vue";
import LoginEntry from "./LoginEntry.vue";
import ServiceStatus from "./ServiceStatus.vue";
import AiPage from "./AiPage.vue";
const tabs = computed(() => [ui.value.general, ui.value.models, ui.value.devices, ui.value.advanced]);
const tab = ref(props.startTab ?? (props.models ? 1 : 2));
const tabsEl = ref<HTMLElement>();
function select(index: number) {
  tab.value = index;
  nextTick(() => {
    const current = tabsEl.value?.querySelector<HTMLElement>('[aria-pressed="true"]');
    current?.focus({preventScroll: true});
    window.scrollTo(0, 0);
  });
}
defineExpose({select});
const trayError = ref(false);
async function tray() {
  trayError.value = false;
  try {
    await invoke("show_tray_menu");
  } catch {
    trayError.value = true;
  }
}
const ai = ref<InstanceType<typeof AiPage>>();
const device = ref<InstanceType<typeof DeviceConnections>>();
import DeviceConnections from "./DeviceConnections.vue";
import UpdateCheck from "./UpdateCheck.vue";
type Status = {
  computer?: string;
  version?: string;
  receiver_check?:
    | "distribution"
    | "verified"
    | keyof typeof import("./receiver").receiverFailures;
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
const emit = defineEmits<{
  tasks: [];

  close: [];
  refresh: [];
  retry: [];
}>();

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
const messageTone = ref<"warning" | "info" | "success">("info");
const checks = {
  checking: "正在核对启动绑定",
  expired: "原授权已到期，请向 Hub 核对授权。",
  matched: "原绑定已匹配，仅供核对。操作前仍需重新验证。",
  mismatch: "绑定冲突，未切换设备或项目。请用原配对重新连接。",
  unavailable: "无法核对原绑定，请检查 Client 与 Hub 连接。",
};
const scopes = [
  [
    "Assistant 与 Agent",
    "本机模型自动处理 Hub 审核。开发工具和文件操作按范围单独确认。",
  ],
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
  messageTone.value = "warning";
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
    messageTone.value = !stopped || action === "cancel" ? "info" : "success";
    message.value = stopped
      ? action === "cancel"
        ? "已请求取消扫描。"
        : "已停止监控。"
      : "原授权已结束，未影响新任务。";
    emit("refresh");
  } catch {
    if (token === epoch) {
      messageTone.value = "warning";
      message.value = "无法确认撤销，请从托盘核对并停止。";
    }
  } finally {
    if (token === epoch) {
      busy.value = false;
      void update();
    }
  }
}
onMounted(() => {
  select(tab.value);
  document.addEventListener("visibilitychange", checkExpiry);

  void update();
});
onUnmounted(() => {
  document.removeEventListener("visibilitychange", checkExpiry);
  clearTimeout(expiryTimer);
  ++epoch;
  clearTimeout(timer);

  if (
    previousFocus instanceof HTMLElement &&
    previousFocus.isConnected &&
    document.activeElement === document.body
  )
    previousFocus.focus({ preventScroll: true });
});
</script>
<template>
  <main class="wu-page wu-settings" aria-labelledby="access-title">
    <div class="wu-wrap">
      <header>
        <h1 id="access-title">{{ ui.settings }}</h1>
        <button v-if="tab === 1" class="primary" @click="ai?.add()">
          <Plus aria-hidden="true" />{{ ui.addAI }}
        </button>
        <button
          v-if="tab === 2"
          class="outline"
          @click="
            update();
            device?.sync();
          "
        >
          <RefreshCw aria-hidden="true" />{{ ui.refreshState }}
        </button>
        <button :title="ui.closeSettings + ' (Esc)'" :aria-label="ui.closeSettings" @click="emit('close')"><X /></button>
      </header>
      <div ref="tabsEl" class="settings-tabs wu-tabs" role="group" :aria-label="ui.categories">
        <button
          v-for="(label, index) in tabs"
          :key="index"
          :aria-pressed="tab === index"
          @click="tab = index"
        >
          {{ label }}
        </button>
      </div>
      <section class="wu-flat" v-show="tab === 0">
        <h2 class="wu-title"><label for="deck-language">{{ ui.language }}</label></h2>
        <div class="wu-panel">
          <div class="wu-row">
            <select id="deck-language" :value="locale"
              @change="setLanguage(($event.target as HTMLSelectElement).value === 'en-US' ? 'en-US' : 'zh-CN')">
              <option lang="zh-CN" value="zh-CN">简体中文</option>
              <option lang="en-US" value="en-US">English</option>
            </select>
            <p v-if="saveFailed" role="alert">{{ ui.notSaved }}</p>
          </div>
        </div>
        <h2 class="wu-title">{{ ui.startup }}</h2>
        <LoginEntry v-if="tab === 0" mode="general" />
        <h2 class="wu-title">{{ ui.background }}</h2>
        <div class="wu-panel">
          <div class="wu-row">
            <PanelLeft />
            <div class="wu-grow">
              <b>{{ ui.keepTray }}</b>
              <p>
                {{ paused ? ui.pausedTasks : ui.running }} ·
                {{
                  status ? (status.scan ? ui.scanning : ui.noScan) : ui.checkActivity
                }}
                ·
                {{
                  status
                    ? status.monitor
                      ? ui.monitorOn
                      : ui.monitorOff
                    : ui.checkMonitor
                }}
              </p>
              <p v-if="trayError" role="alert">
                {{ ui.trayError }}
              </p>
            </div>
            <button class="outline" @click="tray">{{ ui.openTray }}</button>
          </div>
        </div>
        <template v-if="status && (status.scan || status.monitor)">
          <h2 class="wu-title">{{ ui.active }}</h2>
          <div class="wu-panel">
            <div class="wu-row" v-if="status.scan">
              <HardDrive />
              <div class="wu-grow">
                <b>{{ ui.scanFiles }}</b>
                <p>
                  {{ status.hashing ? ui.hashing : ui.metadata }} ·
                  {{ ui.keepRecords }}
                </p>
              </div>
              <button
                class="outline"
                data-cancel-scan
                :disabled="busy"
                @click="revoke('cancel', status.scan)"
              >
                {{ ui.cancelScan }}
              </button>
            </div>
            <div class="wu-row" v-if="status.monitor">
              <Activity />
              <div class="wu-grow">
                <b>{{ ui.monitoring }}</b>
                <p>
                  {{ ui.counters }}{{
                    status.monitor[1].services ? ui.services : ""
                  }}{{
                    status.monitor[1].performance ? ui.performance : ""
                  }}
                  · {{ ui.retention }}
                </p>
              </div>
              <button
                class="outline"
                data-revoke-monitor
                :disabled="busy"
                @click="revoke('revoke_monitor', status.monitor[0])"
              >
                {{ ui.stopMonitor }}
              </button>
            </div>
          </div></template
        >
        <Feedback v-if="message" :tone="messageTone" :title="message" reveal />
      </section>
      <AiPage v-if="tab === 1" ref="ai" />
      <section class="wu-flat" v-show="tab === 2">
        <DeviceConnections
          v-if="tab === 2"
          ref="device"
          :computer="status?.computer"
          :offline="offline"
          :check="status?.receiver_check"
          :paused="paused"
          @tasks="emit('tasks')"
          @advanced="select(3)"
          @ai="select(1)"
          @refresh="emit('refresh')"
        />
        <Feedback v-if="message" :tone="messageTone" :title="message" reveal />
        <Feedback v-if="!status" :tone="unavailable ? 'warning' : 'info'"
          :title="unavailable ? '暂时无法核对授权，仍可从托盘停止。' : '正在读取本机授权…'" />
      </section>
      <section class="wu-flat" v-show="tab === 3">
        <h2 class="wu-title">组件与外部调用</h2>
        <UpdateCheck
          :version="status?.version"
          :receiver="status?.receiver_check"
        />
        <LoginEntry v-if="tab === 3" mode="advanced" />
        <h2 class="wu-title">项目范围</h2>
        <div class="wu-panel">
          <div class="wu-row">
            <ShieldCheck />
            <div class="wu-grow">
              <b>{{ projectLabel }}</b>
              <p>仅接收工单审核，不开放本机文件。</p>
            </div>
            <button class="wu-link" @click="tab = 2">管理设备连接</button>
          </div>
        </div>
        <details class="wu-sheet">
          <summary>查看文件盘点记录</summary>
          <ServiceStatus />
        </details>

        <details
          v-if="
            status &&
            (status.can_recheck ||
              status.check ||
              status.pairing ||
              bindingFloor === Infinity)
          "
          class="wu-sheet"
        >
          <summary>排查旧版项目绑定</summary>
          <p>仅用于核对旧版 Client 的项目绑定，不影响当前设备连接。</p>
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
                new Date(status.pairing.checked_at * 1000).toLocaleString(
                  "zh-CN",
                )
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
        </details>
        <details class="wu-sheet">
          <summary>本机访问范围与数据使用</summary>
          <article v-for="[title, note] of scopes" :key="title">
            <div>
              <b>{{ title }}</b>
              <p>{{ note }}</p>
            </div>
          </article>
        </details>
      </section>
    </div>
  </main>
</template>
