<script setup lang="ts">
import Feedback from "./Feedback.vue";
import { ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { AppWindow, Search, Network } from "@lucide/vue";
const props = defineProps<{ mode?: "general" | "advanced" }>();
onMounted(() => {
  if (props.mode === "general")
    void check(null).then(() => {
      if (error.value.includes("属于其他安装")) return inspect();
    });
  if (props.mode === "advanced") void uri();
});
type Target = { current: string; registered: string | null; matches: boolean };
const target = ref<Target>();
const result = ref(""),
  uriResult = ref(""),
  reading = ref(false);
let count = 0;
function stamp() {
  return (
    new Date().toLocaleTimeString("zh-CN") + " · 第 " + ++count + " 次检查"
  );
}
async function inspect() {
  if (busy.value) return;
  busy.value = reading.value = true;
  error.value = result.value = "";
  target.value = undefined;
  try {
    const t = await invoke<Target>("login_target");
    target.value = t;
    status.value = t.matches ? true : t.registered ? undefined : false;
    result.value = t.matches
      ? "启动项与当前版本一致。"
      : t.registered
        ? "登录时将打开另一个版本。可以保留原设置，或改为当前版本。"
        : "登录启动已关闭，没有登记程序。如需自动运行，请打开上方开关。";
  } catch (e) {
    status.value = undefined;
    error.value = String(e);
  } finally {
    result.value += " " + stamp();
    busy.value = reading.value = false;
  }
}
const status = ref<boolean>(),
  busy = ref(false),
  error = ref("");
async function check(enable: boolean | null, repair = false) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    target.value = undefined;
    result.value = "";
    status.value = await invoke<boolean>(
      "login_entry",
      repair ? { enable, repair: true } : { enable },
    );
    if (enable !== null)
      result.value =
        status.value !== enable
          ? "未更改登录启动设置。"
          : status.value
            ? "已确认登录时启动当前版本。"
            : "已关闭登录启动。";
  } catch (e) {
    status.value = undefined;
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
const protocol = ref("");
const outcomes: Record<string, string> = {
  missing: "未启用。你也可以在 Hub 复制命令，粘贴到终端运行。",
  verified: "已启用，Windows 会将工单链接交给本机 WuMode 客户端。",
  conflict: "目标陈旧或注册冲突，已保留原项",
};
async function uri(register = false) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    protocol.value = await invoke<string>("uri_entry", { register });
    uriResult.value =
      register && protocol.value === "missing" ? "未完成注册。" : stamp();
  } catch (e) {
    protocol.value = "";
    uriResult.value = stamp();
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <div class="wu-panel">
    <template v-if="mode !== 'advanced'">
      <div class="wu-row">
        <AppWindow />
        <div class="wu-grow">
          <b>登录 Windows 时启动 WuMode</b>
          <p>
            {{
              status === undefined
                ? target?.registered || error.includes("属于其他安装")
                  ? "当前版本未登记，原启动项已保留"
                  : "尚未确认"
                : status
                  ? "已启用 · 已登记"
                  : "已关闭 · 未登记"
            }}
          </p>
        </div>
        <button
          v-if="!mode"
          data-login
          class="outline"
          :disabled="busy"
          @click="check(null)"
        >
          检查登录项
        </button>
        <button
          v-if="status !== undefined"
          role="switch"
          class="wu-switch"
          aria-label="登录时启动"
          :aria-checked="status"
          :disabled="busy"
          @click="check(!status)"
        >
          <span />
        </button>
      </div>
      <div class="wu-row">
        <Search />
        <div class="wu-grow">
          <b>登录时打开的程序</b>
          <p role="status" aria-live="polite">
            {{
              reading
                ? "正在读取 Windows 启动项…"
                : result || "检查登录 Windows 时是否会打开当前版本。"
            }}
          </p>
          <div v-if="target" class="wu-paths">
            <p v-if="target.registered && !target.matches">
              已登记　{{ target.registered }}
            </p>
            <p>当前版本　{{ target.current }}</p>
          </div>
        </div>
        <button
          data-repair
          v-if="
            error.includes('属于其他安装') ||
            (target?.registered && !target.matches)
          "
          :disabled="busy"
          class="outline"
          @click="check(true, true)"
        >
          改为当前版本…
        </button>
        <button data-target class="outline" :disabled="busy" @click="inspect">
          {{ reading ? "检查中…" : result ? "重新检查" : "检查启动目标" }}
        </button>
      </div>
    </template>
    <div class="wu-row" v-if="mode !== 'general'">
      <Network />
      <div class="wu-grow">
        <b>在终端打开 Hub 工单</b>
        <p>
          启用后，在 Hub
          工单中点「在终端打开」即可调用本机客户端。仅需设置一次，不影响配对和自动审核。
        </p>
        <p>
          {{
            busy
              ? "正在检查链接…"
              : outcomes[protocol] || "还没有可靠的检查结果。"
          }}
        </p>
        <p role="status">{{ uriResult }}</p>
      </div>
      <button class="wu-link" data-uri :disabled="busy" @click="uri()">
        检查链接
      </button>
      <button
        class="outline"
        data-register
        v-if="protocol === 'missing'"
        :disabled="busy"
        @click="uri(true)"
      >
        启用终端打开…
      </button>
    </div>
    <Feedback v-if="error" tone="error" urgent :title="error" class="login-feedback" />
  </div>
</template>
