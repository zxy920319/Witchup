<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { computed, nextTick, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import {
  ExternalLink,
  FolderOpen,
  Plug,
  RefreshCw,
  Settings2,
  Terminal,
  X,
} from "@lucide/vue";
import DeviceArt from "./DeviceArt.vue";
import AssistantLink from "./AssistantLink.vue";
import HubProjectPicker from "./HubProjectPicker.vue";
import { useWorkspaceAccess } from "./useWorkspaceAccess";

const props = defineProps<{
  computer?: string;
  check?: string;
  paused?: boolean;
  offline?: boolean;
}>();
const emit = defineEmits<{ tasks: []; advanced: []; ai: []; refresh: [] }>();
const assistant = ref<InstanceType<typeof AssistantLink>>();
const picker = ref<InstanceType<typeof HubProjectPicker>>();
const guide = ref<HTMLDialogElement>();
const local = ref<HTMLElement>();
const toggle = ref<HTMLButtonElement>();
const expanded = ref(false);
const opening = ref(false);
const openFailed = ref(false);
const enabled = computed(
  () => !!props.check && !props.paused && !props.offline,
);
const {
  selection,
  connection,
  checking,
  checked,
  authorized,
  title,
  note,
  action,
  pending,
  access,
  check,
  select,
} = useWorkspaceAccess(
  enabled,
  computed(() => !!props.offline),
);
const state = computed(() => {
  if (connection.value === "offline") return "已离线";
  if (props.paused) return "已暂停";
  if (!props.check || checking.value || picker.value?.busy) return "核对中";
  if (!selection.value && picker.value?.failed) return "连接待核实";
  if (access.value === "revoked" || access.value === "expired")
    return "登记已失效";
  if (connection.value === "online") return "已连接";
  if (connection.value === "client_unavailable") return "Client 不可用";
  if (connection.value === "credential_inactive") return "凭据失效";
  return selection.value ? "连接待核实" : "未选择项目";
});
const receiver = computed(() => {
  if (props.paused) return "已暂停接收新任务";
  if (props.offline) return "任务接收状态待核实";
  if (assistant.value?.ready) return "可接收工单审核";
  return assistant.value?.title || "正在核对任务接收状态";
});
async function manage() {
  const origin = selection.value?.origin;
  openFailed.value = false;
  if (!origin) {
    guide.value?.showModal();
    return;
  }
  opening.value = true;
  try {
    await invoke("open_workspace_access", { origin });
  } catch {
    if (selection.value?.origin === origin) openFailed.value = true;
  } finally {
    opening.value = false;
  }
}
watch(
  () => selection.value?.origin,
  () => {
    openFailed.value = false;
  },
);
function sync() {
  void assistant.value?.sync();
  if (enabled.value) void picker.value?.refresh();
}
async function toggleLocal() {
  expanded.value = !expanded.value;
  await nextTick();
  if (expanded.value) {
    local.value?.focus({ preventScroll: true });
    local.value?.scrollIntoView({ block: "nearest" });
  } else toggle.value?.focus();
}
function closeLocal(event: KeyboardEvent) {
  if (document.querySelector("dialog[open]") || event.defaultPrevented) return;
  event.preventDefault();
  event.stopPropagation();
  void toggleLocal();
}
defineExpose({ sync });
</script>
<template>
  <h2 class="wu-title">{{ tr('Hub 工作区授权') }}</h2>
  <div class="wu-lead workspace-lead">
    <DeviceArt :ok="authorized" :paused="checking || paused" />
    <div class="wu-grow">
      <div class="identity">
        <h2>{{ tr('{0}上的 Codex', computer || tr('这台电脑')) }}</h2>
        <span class="access-state" :data-access="access" role="status">{{ displayMessage(title) }}</span>
      </div>
      <p
        v-if="selection"
        class="workspace-name"
        :title="selection.target.workspace_id"
      >
        {{ tr('{0} · 工作区 {1}', selection.origin, selection.target.workspace_id.slice(0, 8)) }}
      </p>
      <p>
        {{ !props.check ? tr('正在读取本机连接状态。') : !selection && picker?.failed ? tr('暂时无法核对授权。请查看下方的连接与同步信息，已有连接无需重复配对。') : displayMessage(note) }}
      </p>
    </div>
    <button
      :class="authorized ? 'outline' : 'primary'"
      :disabled="opening"
      @click="manage"
    >
      <ExternalLink aria-hidden="true" />{{ selection ? access === "revoked" ? tr('去 Hub 添加设备') : tr('去 Hub 管理') : tr('如何连接') }}
    </button>
  </div>
  <p v-if="openFailed" class="wu-warn" role="alert">{{ tr(' 无法打开浏览器。请核对连接后，在对应 Hub 的「访问管理 → 设备授权」中查看。 ') }}</p>
  <h2 class="wu-title">{{ tr('连接与同步') }}</h2>
  <div class="wu-panel workspace-rows">
    <div class="wu-row">
      <Plug aria-hidden="true" />
      <div class="wu-grow">
        <b>WuMode Hub · {{ displayMessage(state) }}</b>
        <p>
          {{ checked ? tr('上次核对 {0}', displayMessage(checked)) : tr('暂无核对记录') }}
        </p>
        <p v-if="action" class="wu-warn">{{ displayMessage(action) }}</p>
      </div>
      <button
        v-if="connection === 'client_unavailable'"
        class="wu-link"
        @click="emit('advanced')"
      >{{ tr(' 检查组件 ') }}</button>
      <button
        v-else
        class="wu-link"
        :disabled="!enabled || picker?.busy"
        @click="picker?.refresh()"
      >
        <RefreshCw aria-hidden="true" />{{ tr('刷新列表 ') }}</button>
    </div>
    <HubProjectPicker
      v-if="props.check"
      ref="picker"
      :enabled="enabled"
      :current-access="
        authorized
          ? pending
            ? 'pending'
            : 'ready'
          : access === 'legacy'
            ? 'legacy'
            : 'unverified'
      "
      @selected="select"
      @refresh="check"
    />
  </div>
  <h2 class="wu-title">{{ tr('本机资源与执行') }}</h2>
  <div class="wu-panel workspace-rows">
    <div class="wu-row">
      <FolderOpen aria-hidden="true" />
      <div class="wu-grow">
        <b>{{ tr('项目目录') }}</b>
        <p class="directory">
          {{ selection?.directory || tr('尚未核对本机目录') }}<template v-if="selection?.directory && selection.name">
            · {{ selection.name }}</template
          >
        </p>
      </div>
      <button
        class="wu-link"
        :disabled="!enabled || picker?.busy"
        @click="picker?.open()"
      >
        {{ selection?.directory ? tr('管理绑定') : tr('绑定目录') }}
      </button>
    </div>
    <div class="wu-row">
      <Terminal aria-hidden="true" />
      <div class="wu-grow">
        <b>{{ tr('工具与受托任务') }}</b>
        <p>{{ tr(' 工具按范围确认 · ') }}{{ displayMessage(receiver) }}<template v-if="assistant?.development !== undefined">
            ·
            {{ assistant.development ? tr('已允许手机开发派发') : tr('未开启手机开发派发') }}</template
          >
        </p>
      </div>
      <button
        ref="toggle"
        class="wu-link"
        aria-controls="local-execution"
        :aria-expanded="expanded"
        @click="toggleLocal"
      >
        <Settings2 aria-hidden="true" />{{ expanded ? tr('收起设置') : tr('本机设置') }}
      </button>
    </div>
  </div>
  <div
    id="local-execution"
    v-show="expanded"
    tabindex="-1"
    ref="local"
    @keydown.esc="closeLocal"
  >
    <h2 class="wu-title">{{ tr('本机设置') }}</h2>
    <p>{{ tr(' 工作区授权不会自动派发任务。目录访问、会话读取、工具执行、模型外发及外部服务计费仍须分别核验。 ') }}</p>
    <AssistantLink
      v-if="props.check"
      ref="assistant"
      :check="props.check"
      :paused="paused"
      @tasks="emit('tasks')"
      @advanced="emit('advanced')"
      @ai="emit('ai')"
      @refresh="emit('refresh')"
    />
  </div>
  <dialog
    ref="guide"
    class="wu-dialog connect-guide"
    aria-labelledby="connect-heading"
  >
    <header>
      <h2 id="connect-heading">{{ tr('连接这台电脑上的 Codex') }}</h2>
      <button :aria-label="tr('关闭连接说明')" @click="guide?.close()"><X /></button>
    </header>
    <ol>
      <li>{{ tr('在目标 Hub 打开「访问管理 → 设备授权 → 添加设备」。') }}</li>
      <li>{{ tr('在这台电脑的项目目录中运行 Hub 提供的 Client 连接命令。') }}</li>
      <li>{{ tr(' 打开 Client 给出的链接。核对设备、Agent 和终端指纹，一致后再授权。 ') }}</li>
    </ol>
    <p>{{ tr('已有连接请先刷新项目列表。撤销后重新连接需核对新指纹。') }}</p>
    <form method="dialog" class="wu-actions">
      <button class="primary">{{ tr('知道了') }}</button>
    </form>
  </dialog>
</template>
<style scoped>
.workspace-lead {
  margin-bottom: 0;
}
.identity {
  display: flex;
  align-items: center;
  gap: 6px 12px;
  flex-wrap: wrap;
}
.identity h2,
.workspace-name,
.directory {
  overflow-wrap: anywhere;
  user-select: text;
}
.workspace-lead p {
  font-size: 14px;
  line-height: 1.6;
}
.access-state {
  font-size: 14px;
  font-weight: 600;
  line-height: 1.6;
  padding: 2px 10px;
  border-radius: 20px;
  background: #fff0d6;
  color: #894811;
}
.access-state[data-access="workspace"] {
  background: #e2f1e9;
  color: #22634e;
}
.access-state[data-access="revoked"],
.access-state[data-access="expired"] {
  background: #f9e6e5;
  color: #922e29;
}
.workspace-rows :deep(.wu-row > svg) {
  color: #695a86;
  background: transparent;
  padding: 0;
  width: 21px;
  height: 21px;
}
.workspace-rows :deep(.wu-row) {
  gap: 14px;
}
#local-execution > p,
.connect-guide p {
  font-size: 14px;
  color: var(--wu-muted);
  line-height: 1.65;
}
#local-execution > p {
  margin: 0 0 15px;
}
#local-execution {
  scroll-margin: 20px;
}
.connect-guide header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.connect-guide li {
  padding: 5px 0;
}
.connect-guide .wu-actions {
  justify-content: flex-end;
}
@media (max-width: 980px) {
  .workspace-lead .wu-grow {
    min-width: min(210px, 100%);
  }
  .identity h2 {
    font-size: 19px;
  }
}
@media (max-height: 900px) {
  .workspace-rows :deep(.wu-row) {
    padding-block: 13px;
  }
  .wu-title {
    margin: 17px 0 10px;
  }
  .workspace-lead {
    padding-block: 17px;
  }
}
@media (max-width: 760px) {
  .workspace-lead {
    display: grid;
    grid-template-columns: 54px minmax(0, 1fr);
    gap: 10px 14px;
  }
  .workspace-lead .wu-grow {
    min-width: 0;
  }
  .workspace-lead > button {
    grid-column: 2;
    justify-self: start;
  }
  .workspace-lead > :first-child {
    width: 54px;
  }
}
</style>
