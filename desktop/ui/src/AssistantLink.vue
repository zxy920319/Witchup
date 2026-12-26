<script setup lang="ts">
import { receiverMessage, receptionReady } from "./receiver";
import { invoke } from "@tauri-apps/api/core";
import { ref, computed, onMounted, onUnmounted } from "vue";
import { Monitor, Boxes, ShieldCheck, Cloud, Layers } from "@lucide/vue";
import DeviceArt from "./DeviceArt.vue";
import ProjectBrowser from "./ProjectBrowser.vue";
const props = defineProps<{ check?: string; paused?: boolean }>();
const emit = defineEmits<{ tasks: []; advanced: []; ai: []; refresh: [] }>();
const developmentAgent = ref("codex");
type Link = {
  developmentAgent?: string;
  device: string;
  development?: string | null;
  phase?: string;
  reviewProblem?: string | null;
  origin: string;
  code: string;
  projects: number;
  model: string;
};
const reviewProblems: Record<string, string> = {
  login: "上次审核未完成，请在所选命令行工具中重新登录。",
  offline: "上次审核未能连接模型服务，请检查网络后重试。",
  timeout: "上次审核响应超时，请稍后重试。",
  format: "上次审核的工单或回复格式不完整，未提交报告。",
  length: "上次审核的输入超出命令行限制，请精简工单内容。",
  interrupted: "上次审核中断或超时，请检查模型登录和网络。",
  delivery: "上次审核未确认送达，请到 Hub 核对工单状态。",
};
type LinkCandidate = {
  project_id: string;
  origin: string;
  repository?: string;
};
type LinkResult = {
  status: string;
  project_id?: string;
  slug?: string;
  hub_url?: string;
  next: string;
  candidates?: LinkCandidate[];
  missing_scopes?: string[];
};
type LinkChoice = {
  choice: number[];
  link: LinkResult;
};
const link = ref<Link | null>(),
  address = ref(""),
  error = ref(""),
  busy = ref(false),
  manual = ref(false),
  choices = ref<string[]>([]),
  checked = ref(""),
  details = ref(false),
  forget = ref(false);
const verified = computed(() => props.check === "verified"),
  connected = computed(() => !!link.value?.projects);
const ready = computed(
  () =>
    connected.value && receptionReady(props.check, link.value?.model) && !props.paused,
);
const pending = ref(false);
const resuming = computed(
  () => link.value?.phase === "recovering" || link.value?.phase === "checking",
);
const unavailable = computed(() => link.value?.phase === "unavailable");
const title = computed(() =>
  pending.value && link.value && !connected.value
    ? "请在 Hub 确认连接"
    : !verified.value
      ? "暂不能接收任务"
      : props.paused
        ? "新任务已暂停"
        : link.value === undefined
          ? "正在检查设备连接"
          : !link.value
            ? "这台电脑还未连接 Hub"
            : unavailable.value
              ? "暂时无法核对 Hub 状态"
              : !connected.value
                ? resuming.value
                  ? link.value.phase === "checking"
                    ? "正在检查 Hub 连接"
                    : "正在恢复任务接收"
                  : "等待 Hub 确认连接"
                : !link.value.model
                  ? "已连接，选择审核模型"
                  : "这台电脑可以接收任务",
);
let timer = 0,
  live = true;
async function sync(action = "read") {
  if (busy.value || !props.check || (!verified.value && !["read","start","open","forget"].includes(action))) return;
  busy.value = true;
  clearTimeout(timer);
  try {
    if (action === "discover") {
      error.value = "";
      choices.value = await invoke<string[]>("assistant_boards");
      if (!live) return;
      if (choices.value.length !== 1) {
        address.value = "";
        manual.value = true;
        return;
      }
      address.value = choices.value[0];
      action = "start";
    }
    if (
      action === "start" &&
      !/[?&]project=[0-9a-f-]{36}(&|$)/i.test(address.value.trim())
    ) {
      error.value =
        "未找到 Hub 连接信息。请重试自动查找，或粘贴具体看板的完整链接，项目列表页无法用于手动连接。";
      return;
    }
    if (action === "pause") {
      await invoke("assistant_pause");
      emit("refresh");
    }
    link.value = await invoke<Link | null>("assistant_connection", {
      start: action === "start" ? address.value.trim() : null,
      forget: action === "forget" ? link.value?.device : null,
      open: action === "open",
    });
    if (connected.value || !link.value) pending.value = false;
    if (action === "start" && link.value && live) {
      pending.value = true;
      manual.value = false;
      action = "open";
      await invoke("assistant_connection", {
        start: null,
        forget: null,
        open: true,
      });
    }
    checked.value = new Date().toLocaleTimeString("zh-CN");
    if (action === "read" && connected.value) error.value = "";
    if (action !== "read") {
      error.value = "";
      manual.value = false;
      forget.value = false;
    }
  } catch {
    if (action === "read") link.value = undefined;
    if (action === "discover") {
      manual.value = true;
      choices.value = [];
    }
    error.value =
      action === "open"
        ? "未能打开浏览器，请点击「打开 Hub 核对」重试。"
        : action === "discover"
          ? "暂时无法查找 Hub，请检查网络后重试。"
          : action === "start"
            ? "无法建立连接，请检查完整的 HTTPS 看板链接。"
            : "未能读取设备连接状态，请稍后重试。";
    if (action === "start") manual.value = true;
  } finally {
    busy.value = false;
    if (live) timer = window.setTimeout(() => sync(), 4000);
  }
}
const configuring = ref(false);
const developmentError = ref("");
const linkChoice = ref<LinkChoice | null>(null),
  linkResult = ref<LinkResult | null>(null),
  linkProject = ref(""),
  linkBusy = ref(false),
  linkError = ref(""),
  linkStatus = ref("");
const linkCandidates = computed(() => linkChoice.value?.link.candidates ?? []);
const linkNeedsRelink = computed(
  () => linkResult.value?.status === "binding_exists",
);
const linkLabel = (candidate: LinkCandidate) =>
  `${candidate.repository || candidate.project_id.slice(0, 8)} · ${candidate.origin}`;
function linkFailure(link: LinkResult): string {
  switch (link.status) {
    case "binding_exists":
      return "该目录已绑定另一个 Hub 项目。确认改绑后才会写入本地配置。";
    case "missing_scopes":
      return `项目权限不足：${(link.missing_scopes || []).join(", ")}。`;
    case "no_session":
      return "当前 Agent 缺少稳定的会话身份。";
    case "offline":
      return "Hub 暂时不可达，未写入任何绑定。";
    case "denied":
      return "当前设备没有可用的项目授权，未写入任何绑定。";
    default:
      return `未能关联项目（${link.status}）。`;
  }
}
async function readLinkResult(result: LinkResult, choice: LinkChoice | null) {
  linkResult.value = result;
  linkError.value = "";
  linkStatus.value = "";
  if (result.status === "candidates") {
    linkChoice.value = choice;
    linkProject.value = "";
    linkStatus.value =
      (result.candidates?.length ?? 0) > 0
        ? "选择一个已授权的 Hub 项目。这里只写本地目录绑定，不修改 Hub 的仓库配置。"
        : "没有可关联的已授权项目。请先在 Hub 授权项目，或运行 wumode connect。";
    return;
  }
  if (result.status === "ready") {
    linkChoice.value = null;
    linkStatus.value = `已把此目录关联到 ${
      result.slug || result.project_id || "Hub 项目"
    }。之后的新 Agent 可以直接运行 wumode init 或 wumode next。`;
    return;
  }
  linkError.value =
    linkFailure(result) + (result.next ? ` 下一步：${result.next}` : "");
}
async function chooseLinkFolder() {
  if (linkBusy.value || busy.value) return;
  linkBusy.value = true;
  linkError.value = "";
  linkStatus.value = "";
  linkResult.value = null;
  linkChoice.value = null;
  linkProject.value = "";
  try {
    const chosen = await invoke<LinkChoice | null>("link_project_choose");
    if (!chosen) return;
    await readLinkResult(chosen.link, chosen);
  } catch {
    linkChoice.value = null;
    linkError.value =
      "未关联目录。请检查 wumode CLI 是否可用且与 Deck 的摘要匹配。未写入项目配置。";
  } finally {
    linkBusy.value = false;
  }
}
async function applyLink(relink: boolean) {
  if (!linkChoice.value || !linkProject.value || linkBusy.value) return;
  linkBusy.value = true;
  linkError.value = "";
  linkStatus.value = "";
  try {
    const result = await invoke<LinkResult>("link_project_apply", {
      choice: linkChoice.value.choice,
      projectId: linkProject.value,
      relink,
    });
    await readLinkResult(result, linkChoice.value);
  } catch {
    linkError.value = "未确认关联。项目配置可能未改变，请核对目录和 CLI 输出。";
  } finally {
    linkBusy.value = false;
  }
}
const developmentHints = new Map<string, string>([
  ["repository", "未能读取 Git 仓库或 origin。请选择本机 Git 仓库根目录。"],
  ["remote", "请核对 origin，开发授权需要 https://github.com/组织/仓库.git 格式。"],
  ["branch", "无法确认当前提交与 Hub 目标分支一致。请先核对远程跟踪分支和本地提交。"],
  ["client", "无法从任务 Client 读取项目。请检查设备连接与 Client 状态。"],
  ["access", "未能匹配仓库，部分项目核验失败。请检查 Hub 连接与项目执行权限。"],
  ["project", "未找到匹配的项目。请核对 Hub 绑定仓库和本机 Client 的项目授权。"],
  ["ambiguous", "多个项目匹配此仓库。请在 Hub 核对重复绑定。"],
  ["tool_install", "未能验证所选工具。请检查本机安装路径、版本和工具可用性。"],
  ["tool_login", "所选工具未就绪。请检查工具登录状态与命令行支持。"],
  ["storage", "无法保存开发授权。请检查本机数据目录是否可写。"],
]);
async function configureDevelopment() {
  if (!link.value || configuring.value) return;
  configuring.value = true;
  developmentError.value = "";
  try {
    await invoke("mobile_development", {
      device: link.value.device,
      enable: !link.value.development,
      agent: developmentAgent.value,
    });
    await sync();
  } catch (error) {
    developmentError.value =
      (typeof error === "string" && developmentHints.get(error)) ||
      "未能更改开发授权。请重新检查设备连接后再试。";
  } finally {
    configuring.value = false;
  }
}
defineExpose({ sync });
const configured = ref("正在读取…");
async function readModel() {
  type Profile = { invalid: boolean; preference?: { model: string } };
  try {
    const get = (purpose: string) =>
      invoke<Profile>("model_settings_read", { purpose });
    const review = await get("ticket_review");
    const profile =
      review.invalid || review.preference ? review : await get("default");
    configured.value = profile.invalid
      ? "模型配置需要检查"
      : profile.preference?.model || "选择本机 AI";
  } catch {
    configured.value = "无法读取本机配置";
  }
}
onMounted(() => {
  void sync();
  void readModel();
});
onUnmounted(() => {
  live = false;
  clearTimeout(timer);
});
</script>
<template>
  <div class="wu-lead" :class="{ warn: !ready }">
    <DeviceArt :ok="ready" :paused="paused" />
    <div class="wu-grow">
      <h2>这台电脑 · {{ title }}</h2>
      <p v-if="receiverMessage(check)">
        {{ receiverMessage(check) }} 无需重复配对。
      </p>
      <p v-else-if="check === 'distribution'">
        此版本未通过任务接收所需的安装检查。请检查安装包和文件组件。
      </p>
      <p v-else-if="!verified">尚未确认任务组件状态。</p>
      <p v-else-if="paused">恢复后继续接收任务，也会恢复本机任务队列。</p>
      <p v-else-if="link === null">
        首次连接会打开
        Hub。核对短码并确认一次，即可接收所有现有和新建项目的审核任务，不会开放本机文件。
      </p>
      <p v-else-if="pending && link && !connected">
        请在 {{ link.origin }} 核对短码
        <b>{{ link.code }}</b>，确认后自动连接所有项目。
      </p>
      <p v-else-if="unavailable">
        请检查网络和 Hub
        是否可用。连接信息已保留，恢复后会自动重试，无需重新配对。
      </p>
      <p v-else-if="resuming">
        {{
          link?.phase === "recovering"
            ? "Hub 已确认这台电脑。重启后可能需要约 30 秒，WuMode 会自动重试，无需重新配对。"
            : "正在向 Hub 核对设备状态，请稍候。"
        }}
      </p>
      <p v-else-if="link && !connected">
        {{ link.origin }} · 首次连接请核对
        <b>{{ link.code }}</b>。已确认过请检查网络和 Hub 设备状态。
      </p>
      <p v-else-if="connected">
        {{
          ready
            ? "Hub 工单审核使用 " + link?.model
            : "请检查审核 AI 的服务或登录状态。"
        }}
      </p>
      <p v-if="ready && link?.reviewProblem" role="status">
        {{ reviewProblems[link.reviewProblem] }}
      </p>
      <div class="wu-actions">
        <button v-if="!verified" class="primary" @click="emit('advanced')">
          检查组件
        </button>
        <button
          v-else-if="paused"
          class="primary"
          :disabled="busy"
          @click="sync('pause')"
        >
          恢复新任务
        </button>
        <button
          v-else-if="link === null"
          class="primary"
          :disabled="busy"
          @click="sync('discover')"
        >
          {{
            busy ? "正在查找 Hub…" : manual ? "重新查找 Hub" : "连接这台电脑"
          }}
        </button>
        <button
          v-else-if="
            link && !connected && (pending || (!resuming && !unavailable))
          "
          class="primary"
          :disabled="busy"
          @click="sync('open')"
        >
          打开 Hub 核对
        </button>
        <button
          v-else-if="connected && !ready"
          class="primary"
          @click="emit('ai')"
        >
          选择 AI
        </button>
        <button v-else-if="ready" class="primary" @click="emit('tasks')">
          查看任务
        </button>
        <button
          v-if="verified && connected && !paused"
          class="outline"
          :disabled="busy"
          @click="sync('pause')"
        >
          暂停新任务
        </button>
        <button class="wu-link" @click="details = !details">
          {{ details ? "收起" : "查看" }}诊断详情
        </button>
      </div>
      <div v-if="verified && link && (link.development || (connected && !paused))">
        <p v-if="link.development">已允许 Hub 派发 · {{ link.developmentAgent ?? "codex" }} · {{ link.development }}</p>
        <label v-else>允许手机派发给
          <select v-model="developmentAgent">
            <option value="codex">Codex</option>
            <option value="dsh">DeepSeek Harness</option>
            <option value="agy">Antigravity</option>
            <option value="grok">Grok（关闭沙箱）</option>
            <option value="codebuddy">CodeBuddy（自动批准）</option>
          </select>
        </label>
        <button class="outline" :disabled="configuring || busy" @click="configureDevelopment">
          {{ configuring ? "正在核对…" : link.development ? "关闭手机开发授权" : "选择开发仓库" }}
        </button>
        <p v-if="developmentError" role="alert">{{ developmentError }}</p>
      </div>
      <div v-if="verified && connected && !paused">
        <p>把一个本地目录手动关联到已授权的 Hub 项目。只写本地项目身份，不改 Git remote、Hub 仓库设置或凭据。</p>
        <button
          class="outline"
          data-link-project
          :disabled="linkBusy || busy || configuring"
          @click="chooseLinkFolder"
        >
          {{ linkBusy ? "正在核对…" : "关联 Hub 项目目录…" }}
        </button>
        <p v-if="linkStatus">{{ linkStatus }}</p>
        <div
          v-if="linkChoice && linkCandidates.length"
          class="wu-actions"
        >
          <select v-model="linkProject" aria-label="选择 Hub 项目">
            <option value="">选择 Hub 项目</option>
            <option
              v-for="candidate in linkCandidates"
              :key="candidate.project_id + candidate.origin"
              :value="candidate.project_id"
            >
              {{ linkLabel(candidate) }}
            </option>
          </select>
          <button
            :disabled="!linkProject || linkBusy"
            @click="applyLink(false)"
          >
            关联此目录
          </button>
          <button
            v-if="linkNeedsRelink"
            :disabled="!linkProject || linkBusy"
            @click="applyLink(true)"
          >
            确认改绑
          </button>
        </div>
        <p v-if="linkError" role="alert">{{ linkError }}</p>
      </div>
      <div v-if="!verified && !paused" class="wu-actions">
        <button v-if="link === null" class="outline" @click="manual = true">通过看板链接接入项目</button>
        <button v-else-if="link && !connected" class="outline" :disabled="busy" @click="sync('open')">在 Hub 核对连接</button>
      </div>
      <div v-if="manual && !link" class="wu-actions">
        <select
          v-if="choices.length > 1"
          v-model="address"
          aria-label="选择 Hub"
        >
          <option value="">选择 Hub</option>
          <option v-for="url in choices" :key="url" :value="url">
            {{ url.split("/app/")[0] }}
          </option>
        </select>
        <input
          v-else
          class="wu-grow"
          v-model="address"
          placeholder="未发现 Hub，可粘贴完整看板链接手动连接"
          aria-label="Hub 项目看板链接"
        />
        <button
          class="primary"
          :disabled="busy || !address.trim()"
          @click="sync('start')"
        >
          继续
        </button>
      </div>
      <p role="alert" v-if="error">{{ error }}</p>
      <p v-if="details">
        {{ link?.origin || (link === null ? "尚未连接 Hub" : "Hub 状态待核对") }} ·
        {{ verified ? "任务组件已通过启动检查。" : "组件尚未通过检查。"
        }}<button class="wu-link" @click="emit('advanced')">组件与诊断</button>
      </p>
    </div>
  </div>
  <h2 class="wu-title">
    连接检查<time v-if="checked">最近核对 {{ checked }}</time>
  </h2>
  <div class="wu-panel">
    <div class="wu-row">
      <Monitor />
      <div class="wu-grow">
        <b>本机功能</b>
        <p>文件盘点、资源监控和本机记录</p>
      </div>
      <span class="wu-ok">可使用</span>
    </div>
    <div class="wu-row">
      <Boxes />
      <div class="wu-grow">
        <b>任务连接组件</b>
        <p>{{ verified ? "已通过兼容性检查" : "当前版本未通过核验" }}</p>
      </div>
      <span :class="verified ? 'wu-ok' : 'wu-warn'">{{
        verified ? "正常" : "需要检查"
      }}</span>
    </div>
    <div class="wu-row">
      <ShieldCheck />
      <div class="wu-grow">
        <b>{{ connected ? "Hub 已连接" : "Hub 连接" }}</b>
        <p>包含之后新建的项目，不更改本机文件访问范围</p>
      </div>
      <span class="wu-muted">{{
        connected
          ? link?.projects + " 个项目"
          : unavailable || link === undefined
            ? "待核对"
            : resuming
              ? "核对中"
              : "待连接"
      }}</span>
    </div>
    <div class="wu-row">
      <Cloud />
      <div class="wu-grow">
        <b>Hub 任务接收</b>
        <p>{{ link?.origin || "连接后自动接收工单审核" }}</p>
      </div>
      <span :class="ready ? 'wu-ok' : 'wu-muted'">{{
        ready ? "可接收" : paused ? "已暂停" : "未就绪"
      }}</span>
    </div>
  </div>
  <ProjectBrowser @tasks="emit('tasks')" v-if="link?.device && !paused" :key="link.device" :device="link.device" :origin="link.origin" :check="check" />
  <h2 class="wu-title">运行偏好</h2>
  <div class="wu-panel">
    <div class="wu-row">
      <Layers />
      <div class="wu-grow">
        <b>工单审核</b>
        <p>{{ link?.model || configured }}</p>
      </div>
      <button class="wu-link" @click="emit('ai')">AI 与模型</button>
    </div>
  </div>
  <details v-if="link && (verified || manual || !connected)" class="wu-sheet">
    <summary>管理连接</summary>
    <p>停止 Hub 派发请先在 Hub 断开这台电脑。忘记连接仅移除本机记录。</p>
    <button v-if="!forget" class="outline" @click="forget = true">
      忘记本机连接</button
    ><template v-else
      ><button :disabled="busy" @click="sync('forget')">确认忘记</button
      ><button @click="forget = false">取消</button></template
    >
  </details>
</template>
