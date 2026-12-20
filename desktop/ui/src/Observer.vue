<script setup lang="ts">
import { ref, onBeforeUnmount, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
type Choice = { name: string; token: string };
type Reading = {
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
  ++epoch;
  window.clearTimeout(timer);
  window.clearTimeout(expiry);
  deadline = 0;
  reading.value = null;
  choices.value = [];
  busy.value = false;
  message.value = note;
  void invoke("stop_observing").catch(() => {
    message.value = "请关闭窗口以确保停止观察";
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
  try {
    const view = await invoke<{ choices: Choice[]; reading: Reading | null }>(
      "observe_local",
      { request: token ? { action, token } : { action } },
    );
    if (id !== epoch) return;
    if (document.hidden || (deadline && performance.now() >= deadline))
      return stop();
    if (!token) {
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
    if (id === epoch) stop("观察失败，请重新核对登记、权限和扫描记录。");
  } finally {
    if (id === epoch) busy.value = false;
  }
}
</script>
<template>
  <main>
    <header><h1>授权观察</h1></header>
    <section>
      <h2>本机项目报告</h2>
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
      <button
        v-for="(c, i) in choices"
        :key="c.token"
        data-project
        @click="run('vault.project', c.token)"
      >
        {{ i + 1 }} · {{ c.name }}
      </button>
      <button
        v-if="busy || reading || choices.length"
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
        <p>容量变化（字节） {{ reading.change ?? "暂无可比扫描" }}</p>
      </article>
    </section>
  </main>
</template>
