<script setup lang="ts">
import { ui, locale } from "./i18n";
import Feedback from "./Feedback.vue";
import { computed, ref, onMounted } from "vue";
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
type StartupResult = "matchStartup" | "otherStartup" | "noStartup" | "unchangedStartup" | "currentStartup" | "disabledStartup";
const resultKey = ref<StartupResult | "">("");
const checked = ref<{ at: Date; index: number }>();
const result = computed(() => {
  const text = resultKey.value ? ui.value[resultKey.value] : "";
  return checked.value ? text + " " + stamp(checked.value) : text;
});
const
  uriResult = ref(""),
  reading = ref(false);
let count = 0;
function stamp(check: { at: Date; index: number }) {
  return check.at.toLocaleTimeString(locale.value) + " · " +
    ui.value.checkStamp.replace("{count}", String(check.index));
}
async function inspect() {
  if (busy.value) return;
  busy.value = reading.value = true;
  error.value = resultKey.value = "";
  checked.value = undefined;
  target.value = undefined;
  try {
    const t = await invoke<Target>("login_target");
    target.value = t;
    status.value = t.matches ? true : t.registered ? undefined : false;
    resultKey.value = t.matches
      ? "matchStartup"
      : t.registered
        ? "otherStartup"
        : "noStartup";
  } catch (e) {
    status.value = undefined;
    error.value = String(e);
  } finally {
    checked.value = { at: new Date(), index: ++count };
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
    resultKey.value = "";
    checked.value = undefined;
    status.value = await invoke<boolean>(
      "login_entry",
      repair ? { enable, repair: true } : { enable },
    );
    if (enable !== null)
      resultKey.value =
        status.value !== enable
          ? "unchangedStartup"
          : status.value
            ? "currentStartup"
            : "disabledStartup";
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
      register && protocol.value === "missing" ? "未完成注册。" : stamp({ at: new Date(), index: ++count });
  } catch (e) {
    protocol.value = "";
    uriResult.value = stamp({ at: new Date(), index: ++count });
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
          <b>{{ ui.loginStartup }}</b>
          <p>
            {{
              status === undefined
                ? target?.registered || error.includes("属于其他安装")
                  ? ui.loginOther
                  : ui.unconfirmed
                : status
                  ? ui.loginEnabled
                  : ui.loginDisabled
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
          {{ ui.checkLogin }}
        </button>
        <button
          v-if="status !== undefined"
          role="switch"
          class="wu-switch"
          :aria-label="ui.loginSwitch"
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
          <b>{{ ui.loginTarget }}</b>
          <p role="status" aria-live="polite">
            {{
              reading
                ? ui.readingStartup
                : result || ui.checkTargetHint
            }}
          </p>
          <div v-if="target" class="wu-paths">
            <p v-if="target.registered && !target.matches">
              {{ ui.registered }}　{{ target.registered }}
            </p>
            <p>{{ ui.currentVersion }}　{{ target.current }}</p>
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
          {{ ui.repairTarget }}
        </button>
        <button data-target class="outline" :disabled="busy" @click="inspect">
          {{ reading ? ui.checkingNow : result ? ui.recheck : ui.checkTarget }}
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
