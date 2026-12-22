<script setup lang="ts">
import { computed, ref, onBeforeUnmount, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { Boxes, Search } from "@lucide/vue";
defineProps<{ size: (n: number | null) => string }>();
type App = {
  name: string;
  version: string | null;
  publisher: string | null;
  location: string | null;
  estimated: number | null;
  observed: number | null;
  user: boolean;
  view32: boolean;
};
type Report = {
  sampled: boolean;
  incomplete: boolean;
  partial: boolean;
  rows: App[];
};
const report = ref<Report>(),
  busy = ref(false),
  error = ref(""),
  query = ref(""),
  page = ref(0),
  scope = ref("all"),
  review = ref(false);
type CachePreview = {
  files: number;
  bytes: number;
  skipped: number;
  tool_found: boolean;
  truncated: boolean;
  unavailable: boolean;
};
const policies = {
  pnpm: "store prune · 清理未引用的包",
  npm: "verify · 核验缓存",
  pip: "purge · 清空缓存",
  uv: "prune · 清理未使用条目",
};
const kind = ref<keyof typeof policies>("npm");
const cache = ref<CachePreview>();
const receipt = ref("");
async function applyCache() {
  if (busy.value || !cache.value) return;
  const id = ++generation;
  busy.value = true;
  cache.value = undefined;
  error.value = "";
  try {
    const r = await invoke<{
      code: number | null;
      before: number;
      after: number | null;
    } | null>("cache_apply", { kind: kind.value });
    if (id !== generation) return;
    receipt.value = !r
      ? "已取消，未运行命令"
      : `退出码 ${r.code ?? "未知"} · ${r.after === null ? "变化未确认" : (r.before >= r.after ? "减少 " : "增加 ") + Math.abs(r.before - r.after) + " 字节"}`;
  } catch {
    if (id === generation) error.value = "未确认执行结果，请重新核对缓存。";
  } finally {
    busy.value = false;
  }
}
async function preview() {
  if (busy.value) return;
  receipt.value = "";
  const id = ++generation;
  error.value = "";
  busy.value = true;
  cache.value = undefined;
  try {
    const result = await invoke<CachePreview | null>("cache_preview", {
      kind: kind.value,
    });
    if (id === generation && result) cache.value = result;
  } catch {
    if (id === generation)
      error.value =
        "无法预览。请检查默认缓存位置、环境重定向或文件 Worker 是否可用。";
  } finally {
    busy.value = false;
  }
}
let generation = 0,
  timer = 0;
const stale = ref(false);
const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  return (
    report.value?.rows.filter(
      (a) =>
        (scope.value === "all" || (scope.value === "user") === a.user) &&
        (!review.value || !a.publisher || !a.location) &&
        [a.name, a.version, a.publisher, a.location].some((s) =>
          s?.toLowerCase().includes(q),
        ),
    ) ?? []
  );
});
watch([query, scope, review], () => (page.value = 0));
function clear() {
  if (busy.value)
    void Promise.resolve(invoke("clear_installed")).catch(() => {});
  clearTimeout(timer);
  stale.value = false;
  generation++;
  report.value = undefined;
  receipt.value = "";
  cache.value = undefined;
  query.value = "";
  error.value = "";
  scope.value = "all";
  review.value = false;
  page.value = 0;
}
function visibility() {
  if (document.hidden) clear();
}
document.addEventListener("visibilitychange", visibility);
onBeforeUnmount(() => {
  clear();
  document.removeEventListener("visibilitychange", visibility);
});
async function load(usage = false) {
  if (busy.value) return;
  clear();
  busy.value = true;
  const id = generation;
  try {
    const result = usage
      ? await invoke<Report | null>("installed", { usage: true })
      : await invoke<Report | null>("installed");
    if (id === generation && result) {
      report.value = result;
      if (result.sampled)
        timer = window.setTimeout(() => {
          if (id === generation) stale.value = true;
        }, 10000);
    }
  } catch {
    if (id === generation) error.value = "读取失败，请核对本机访问权限。";
  } finally {
    busy.value = false;
  }
}
async function settings() {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  const id = generation;
  try {
    await invoke("app_settings");
  } catch {
    if (id === generation) error.value = "无法打开 Windows 应用设置。";
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <main>
    <header>
      <div>
        <h1>安装清单</h1>
        <span>本机登记信息 · 离开本页后清空</span>
      </div>
      <button class="outline" :disabled="busy" @click="load()">
        <Boxes />{{ report ? "重新读取" : "读取清单" }}
      </button>
    </header>
    <p>
      读取当前用户和系统的安装登记。登记大小是软件提供的估算，未扫描安装目录。多个来源可能指向同一程序。
    </p>
    <div class="tools">
      <button :disabled="busy" class="outline" @click="settings">
        Windows 应用设置
      </button>
      <button v-if="report || busy || cache" @click="clear">
        {{ busy ? "取消并清空" : "清空清单" }}
      </button>
      <button data-usage class="outline" :disabled="busy" @click="load(true)">
        重新读取并核对进程
      </button>
    </div>
    <p role="status" v-if="error || busy">
      {{ error || "等待本机确认或读取…" }}
    </p>
    <details class="preview" open>
      <summary>默认缓存预览</summary>
      <div class="tools">
        <button
          v-for="(_, name) in policies"
          :key="name"
          :disabled="busy"
          @click="
            kind = name;
            receipt = '';
            preview();
          "
        >
          {{ name }} · 核对缓存
        </button>
        <select
          aria-label="缓存工具"
          v-model="kind"
          :disabled="busy"
          @change="
            cache = undefined;
            receipt = '';
          "
        >
          <option v-for="(_, name) in policies" :key="name" :value="name">
            {{ name }}
          </option>
        </select>
        <button data-cache-preview :disabled="busy" @click="preview">
          只读核对
        </button>
      </div>
      <p>
        可选操作为
        {{
          policies[kind]
        }}。仅限默认目录，执行前另行确认。逻辑大小不代表可释放空间。
      </p>
      <p v-if="cache" role="status">
        <span v-if="cache.unavailable">默认缓存目录不可用，无法统计。</span
        ><span v-else
          >{{ cache.files }} 个文件 · {{ size(cache.bytes) }} · 跳过
          {{ cache.skipped }} 项{{
            cache.truncated ? " · 已达上限，仅部分结果" : ""
          }}</span
        ><br />{{
          cache.tool_found
            ? "常用位置有工具文件，未核实配置。"
            : "常用位置未找到工具，可能未安装或使用了其他位置。"
        }}
      </p>
      <button
        v-if="
          cache?.tool_found &&
          !cache.unavailable &&
          !cache.truncated &&
          !cache.skipped
        "
        data-cache-apply
        :disabled="busy"
        @click="applyCache"
      >
        核对并执行 {{ policies[kind] }}
      </button>
      <p v-if="receipt" role="status">{{ receipt }}</p>
    </details>
    <section v-if="report">
      <div class="tools">
        <div class="search">
          <Search /><input
            data-filter
            type="search"
            v-model="query"
            placeholder="名称、版本、发布者或位置"
            aria-label="搜索软件"
          />
        </div>
        <select v-model="scope" aria-label="登记范围">
          <option value="all">全部来源</option>
          <option value="user">当前用户</option>
          <option value="system">系统</option>
        </select>
        <label
          ><input type="checkbox" v-model="review" />缺少发布者或位置</label
        >
      </div>
      <p class="meta" role="status">
        {{ filtered.length }} 条登记{{
          report.partial ? " · 部分来源不可用或超出显示限制" : ""
        }}
      </p>
      <p class="meta">
        发布者名称来自安装登记，未经签名核验。缺少信息时，先向软件提供方确认。请勿直接删除共享目录。
      </p>
      <p class="meta" v-if="report.sampled">
        {{
          stale
            ? "进程快照已过期，请重新核对。"
            : "仅按登记目录匹配当前可读的程序路径，目录可能重叠。未观察到进程不能证明应用已退出。刷新后不保留上次计数。"
        }}{{ report.incomplete ? " 部分进程不可读。" : "" }}
      </p>
      <table v-if="filtered.length">
        <thead>
          <tr>
            <th>软件与安装位置</th>
            <th>发布者</th>
            <th>登记来源</th>
            <th v-if="report.sampled">观察到的进程</th>
            <th>登记大小</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="(app, i) in filtered.slice(page * 50, page * 50 + 50)"
            :key="i"
          >
            <td>
              <strong>{{ app.name }}</strong> · {{ app.version || "版本未知" }}
              <div>{{ app.location || "位置未登记或不适用" }}</div>
            </td>
            <td>{{ app.publisher || "未登记 · 待核对" }}</td>
            <td>
              {{ app.user ? "用户" : "系统" }} ·
              {{ app.view32 ? "WOW6432Node" : "默认" }}
            </td>
            <td v-if="report.sampled">
              {{
                stale
                  ? "已过期"
                  : app.observed === null
                    ? "未知"
                    : app.observed || "未观察到"
              }}
            </td>
            <td>{{ size(app.estimated) }}</td>
          </tr>
        </tbody>
      </table>
      <footer v-if="filtered.length > 50">
        <button :disabled="!page" @click="page--">上一页</button>第
        {{ page + 1 }} 页<button
          :disabled="(page + 1) * 50 >= filtered.length"
          @click="page++"
        >
          下一页
        </button>
      </footer>
    </section>
  </main>
</template>
<style scoped>
.preview {
  margin: 16px 0;
  font-size: 14px;
}
.preview summary {
  cursor: pointer;
  font-weight: 600;
}
.preview .tools {
  margin-top: 10px;
}
.tools {
  flex-wrap: wrap;
}
td {
  text-align: left;
  overflow-wrap: anywhere;
  white-space: normal;
}
td:first-child {
  width: 42%;
}
td div {
  font-size: 13px;
  color: #625b70;
  margin-top: 5px;
}
td:last-child {
  text-align: right;
}
</style>
