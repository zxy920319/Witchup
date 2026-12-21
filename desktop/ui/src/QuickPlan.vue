<script setup lang="ts">
import { computed, ref, watch, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import {
  ChevronRight,
  ShieldCheck,
  ArrowLeft,
  CheckCircle,
  RefreshCw,
} from "@lucide/vue";
const props = defineProps<{
  recent: boolean;
  days: number;
  disabled: boolean;
}>();
const emit = defineEmits<{ lock: [boolean]; finished: []; prepare: [] }>();
type FileRow = {
  relative: string;
  entry: number;
  bytes: number;
  kind: string;
  created_seconds: number | null;
  idle_seconds: number | null;
};
type Cache = {
  files: number;
  bytes: number;
  tool_found: boolean;
  unavailable: boolean;
  skipped: number;
  truncated: boolean;
};
type Preview = {
  files: { number: number; rows: FileRow[] } | null;
  partial: boolean;
  caches: [string, Cache | null, boolean][];
};
type Resource = {
  kind: string;
  name: string;
  id: string;
  eligible: boolean;
  protected: boolean;
  size: string;
};
type Docker = [number, { rows: Resource[]; totals: string[][] }];
const groups = [
  {
    id: "files",
    name: "临时文件与日志",
    help: "当前用户 Temp 顶层 · 最多预览 200 个候选，默认隔离，可恢复",
  },
  {
    id: "build",
    name: "Docker 构建缓存",
    help: "仅清理超过所选天数未使用的构建缓存",
  },
  {
    id: "tools",
    name: "开发工具缓存",
    help: "uv、pip、npm、pnpm · 按工具维护整个默认缓存，不限时间",
  },
  {
    id: "images",
    name: "未引用的 Docker 镜像",
    help: "不限时间 · 跳过有引用、受保护或身份不明确的镜像",
  },
];
const tools: Record<string, string> = {
  uv: "清理未使用项",
  pip: "清空整个默认缓存",
  npm: "校验并回收",
  pnpm: "清理未引用项",
};
const wanted = ref(["files"]),
  pending = ref(false),
  review = ref(false),
  running = ref(false);
const report = ref<Preview>(),
  docker = ref<Docker>(),
  issues = ref<string[]>([]),
  results = ref<string[]>([]);
const selected = ref<string[]>([]),
  permanent = ref(false),
  expired = ref(false);
const size = (n: number) =>
  n >= 1073741824
    ? (n / 1073741824).toFixed(2) + " GiB"
    : n >= 1048576
      ? (n / 1048576).toFixed(1) + " MiB"
      : n >= 1024
        ? (n / 1024).toFixed(1) + " KiB"
        : n + " B";
const matches = (f: FileRow) =>
  props.recent
    ? !props.days ||
      (f.created_seconds != null && f.created_seconds <= props.days * 86400)
    : f.idle_seconds != null && f.idle_seconds > props.days * 86400;
type Item = {
  key: string;
  label: string;
  note: string;
  bytes?: number;
  index?: number;
  low?: boolean;
  blocked?: boolean;
};
const sections = computed(() =>
  groups
    .filter((g) => wanted.value.includes(g.id))
    .map((g) => {
      const items: Item[] = [];
      const rows = docker.value?.[1].rows ?? [];
      let empty = "没有符合条件的项目";
      if (g.id === "files") {
        if (!report.value?.files) empty = "未完成检查，未选入";
        for (const f of report.value?.files?.rows ?? [])
          if (matches(f))
            items.push({
              key: "f" + f.entry,
              index: f.entry,
              label: f.relative,
              note:
                size(f.bytes) +
                (f.bytes === 0 ? " · 空文件，默认不选" : "") +
                (f.kind === "low" ? " · 可选永久清除" : " · 仅可隔离"),
              bytes: f.bytes,
              low: f.kind === "low",
            });
      } else if (g.id === "tools") {
        for (const [name, p, allowed] of report.value?.caches ?? []) {
          const reason = !p
            ? "无法核对"
            : p.unavailable
              ? "默认目录不可用"
              : !allowed
                ? "保护或排除规则限制"
                : !p.tool_found
                  ? "未找到工具"
                  : p.skipped || p.truncated
                    ? "仅部分可读"
                    : !p.files
                      ? "缓存为空"
                      : "";
          items.push({
            key: "t" + name,
            label: name + " · " + tools[name],
            note:
              (p && !p.unavailable
                ? "约 " + size(p.bytes) + " · " + p.files + " 个文件"
                : "") + (reason ? " · " + reason : ""),
            bytes: p?.bytes,
            blocked: !!reason,
          });
        }
      } else if (!docker.value) empty = "未读取 Docker，未选入";
      else if (g.id === "build") {
        const line = docker.value[1].totals.find((t) => t[0] === "Build Cache");
        if (line && Number(line[1]) > 0)
          items.push({
            key: "build",
            label: "超过 " + props.days + " 天未使用",
            note: "缓存总量 " + line[2] + " · 实际回收量由 Docker 决定",
          });
      } else {
        rows.forEach((r, index) => {
          if (
            r.kind === "image" &&
            r.eligible &&
            !r.protected &&
            rows.filter((x) => x.kind === "image" && x.id === r.id).length === 1
          )
            items.push({
              key: "i" + index,
              index,
              label: r.name,
              note: r.size + " · " + r.id.slice(0, 19),
            });
        });
      }
      return {
        ...g,
        items,
        empty,
        hint:
          g.id === "build"
            ? items[0]?.label
            : g.id === "images"
              ? items.length + " 个无引用镜像"
              : g.id === "files"
                ? "可隔离 " +
                  size(items.reduce((s, i) => s + (i.bytes ?? 0), 0))
                : "缓存估算 " +
                  size(
                    items
                      .filter((i) => !i.blocked)
                      .reduce((s, i) => s + (i.bytes ?? 0), 0),
                  ),
        available: items.filter((i) => !i.blocked).slice(0, 20),
      };
    }),
);
const chosen = computed(() =>
  sections.value.flatMap((g) =>
    g.items.filter((i) => !i.blocked && selected.value.includes(i.key)),
  ),
);
const files = computed(() => chosen.value.filter((i) => i.key.startsWith("f")));
const canDelete = computed(
  () => files.value.length > 0 && files.value.every((i) => i.low),
);
const irreversible = computed(
  () => permanent.value || chosen.value.length > files.value.length,
);
const amount = computed(() =>
  size(files.value.reduce((n, i) => n + (i.bytes ?? 0), 0)),
);
const step = ref("");
let epoch = 0,
  timer = 0;
function cancelRead() {
  if (!pending.value || running.value) return;
  clear();
  pending.value = false;
  emit("lock", false);
  issues.value = ["已取消预览，没有执行清理。"];
}
function clear() {
  if (pending.value) {
    void invoke("clear_installed").catch(() => {});
    void invoke("close_docker").catch(() => {});
  }
  epoch++;
  clearTimeout(timer);
  if (report.value?.files)
    void invoke("cleanup_discard", { number: report.value.files.number }).catch(
      () => {},
    );
  if (docker.value) void invoke("close_docker").catch(() => {});
  report.value = undefined;
  docker.value = undefined;
  review.value = false;
  selected.value = [];
  expired.value = false;
  permanent.value = false;
  issues.value = [];
}
defineExpose({ reset: clear });
function hide() {
  if (document.hidden && !running.value) {
    clear();
    pending.value = false;
    emit("lock", false);
  }
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", hide);
  clear();
});
watch(
  () => [props.recent, props.days],
  (next, old) => {
    if (!running.value) {
      if (review.value && next[0] === old[0]) {
        selected.value = selected.value.filter(
          (key) => !key.startsWith("f") && key !== "build",
        );
        permanent.value = false;
        return;
      }
      clear();
      results.value = [];
      if (props.recent)
        wanted.value = wanted.value.filter((x) => x !== "build");
    }
  },
);
function pick(items: Item[], on: boolean) {
  permanent.value = false;
  const other = selected.value.filter((k) => !items.some((i) => i.key === k));
  selected.value = on
    ? [
        ...other,
        ...items
          .filter((i) => !i.blocked)
          .slice(0, 20)
          .map((i) => i.key),
      ]
    : other;
}
async function preview() {
  if (pending.value || running.value || props.disabled || !wanted.value.length)
    return;
  clear();
  results.value = [];
  emit("prepare");
  emit("lock", true);
  pending.value = true;
  const n = epoch,
    has = (key: string) => wanted.value.includes(key);
  try {
    if (has("files") || has("tools")) {
      try {
        step.value = "正在检查本机文件和缓存…";
        const p = await invoke<Preview | null>("quick_inventory", {
          files: has("files"),
          tools: has("tools"),
        });
        if (n !== epoch) {
          if (p?.files)
            void invoke("cleanup_discard", { number: p.files.number });
          return;
        }
        if (!p) {
          issues.value.push("已取消本机检查。");
          return;
        }
        report.value = p;
        if (p.partial)
          issues.value.push(
            "部分临时文件正被占用、不可读或超过检查上限，已跳过。",
          );
      } catch {
        if (n !== epoch) return;
        issues.value.push("本机检查未完成，请确认没有其他扫描正在运行。");
      }
    }
    if (has("images") || has("build")) {
      try {
        step.value = "正在核对本机 Docker 资源…";
        const d = await invoke<Docker | null>("read_docker");
        if (n !== epoch) return;
        if (d) docker.value = d;
        else issues.value.push("未读取 Docker。");
      } catch {
        if (n !== epoch) return;
        issues.value.push(
          "无法读取 Docker，请检查 Docker Desktop 是否已启动。",
        );
      }
    }
    if (!report.value && !docker.value) return;
    review.value = true;
    for (const g of sections.value)
      pick(
        g.id === "files" ? g.items.filter((i) => i.bytes !== 0) : g.items,
        true,
      );
    timer = window.setTimeout(
      () => (expired.value = true),
      docker.value ? 115000 : 270000,
    );
  } finally {
    if (n === epoch) {
      pending.value = false;
      emit("lock", false);
    }
  }
}
async function execute() {
  if (
    !review.value ||
    !chosen.value.length ||
    expired.value ||
    running.value ||
    props.disabled ||
    (permanent.value && !canDelete.value)
  )
    return;
  const n = epoch;
  running.value = true;
  emit("lock", true);
  results.value = [];
  const log = (s: string) => {
    if (n === epoch) results.value.push(s);
  };
  const live = () => n === epoch && !document.hidden && !expired.value;
  try {
    if (files.value.length && live()) {
      const entries = files.value.map((i) => i.index);
      const blocked = await invoke<number[] | null>("cleanup_hold", {
        number: report.value!.files!.number,
        entries,
        ...(permanent.value ? { permanent: true } : {}),
      });
      if (!blocked) {
        log("临时文件操作已取消。");
        return;
      }
      log(
        (permanent.value ? "永久清除" : "已隔离") +
          " " +
          (entries.length - blocked.length) +
          " 项 · 未确认 " +
          blocked.length +
          " 项",
      );
      if (blocked.length) return;
    }
    if (docker.value && live()) {
      const images = chosen.value.filter((i) => i.key.startsWith("i")),
        build = selected.value.includes("build");
      const labels = [
        ...(build ? ["构建缓存"] : []),
        ...images.map((i) => i.label),
      ];
      if (labels.length) {
        const done = await invoke<string[]>("quick_docker", {
          generation: docker.value[0],
          images: images.map((i) => i.index),
          days: build ? props.days : null,
        });
        for (const [i, label] of labels.entries()) {
          const ok = done[i] === (build && i === 0 ? "pruned" : "removed");
          log(
            label +
              " · " +
              (ok ? "已处理" : done[i] === "cancelled" ? "已取消" : "未确认"),
          );
          if (!ok) return;
        }
      }
    }
    for (const item of chosen.value.filter((i) => i.key.startsWith("t"))) {
      if (!live()) return;
      const kind = item.key.slice(1);
      const r = await invoke<{
        code: number;
        before: number;
        after: number | null;
      } | null>("cache_apply", { kind });
      if (!r || r.code !== 0 || r.after == null) {
        log(kind + (r ? " · 结果未确认" : " · 已取消"));
        return;
      }
      log(kind + " · " + size(r.before) + " → " + size(r.after));
    }
    if (live()) log("已处理选中内容。隔离文件可在清理记录中恢复。");
  } catch {
    log("操作未确认。请先核对清理记录和本机状态。");
  } finally {
    if (n === epoch) {
      if (!results.value.at(-1)?.startsWith("已处理选中"))
        log("已停止，后续操作未继续。");
      clear();
      running.value = false;
      emit("lock", false);
      emit("finished");
    }
  }
}
</script>
<template>
  <div class="plan">
    <p v-if="review" class="lead">
      <ShieldCheck />清理预览 · 可展开逐项选择。容器和卷不会被移除。<span
        v-if="docker"
        >受保护容器
        {{
          docker[1].rows.filter((r) => r.kind === "container" && r.protected)
            .length
        }}
        个</span
      >
    </p>
    <fieldset :disabled="running || pending || disabled" v-if="!review">
      <label
        v-for="g in groups"
        :key="g.id"
        :class="{ muted: recent && g.id === 'build' }"
      >
        <input
          type="checkbox"
          v-model="wanted"
          :value="g.id"
          :disabled="recent && g.id === 'build'"
          :data-want="g.id"
        />
        <span
          ><b>{{ g.name }}</b
          ><small>{{
            recent && g.id === "build"
              ? "请切换到「长期未用」按使用时间清理"
              : g.help
          }}</small></span
        >
      </label>
    </fieldset>
    <template v-else
      ><div v-for="g in sections" :key="g.id" class="part">
        <label
          ><input
            type="checkbox"
            :disabled="running || !g.available.length"
            :checked="
              !!g.available.length &&
              g.items.filter((i) => selected.includes(i.key)).length ===
                g.available.length
            "
            :indeterminate="
              g.items.some((i) => selected.includes(i.key)) &&
              g.items.filter((i) => selected.includes(i.key)).length <
                g.available.length
            "
            @change="pick(g.items, ($event.target as HTMLInputElement).checked)"
          />
          <span
            ><b>{{ g.name }}</b
            ><small>{{
              g.items.length
                ? g.items.filter((i) => selected.includes(i.key)).length +
                  " / " +
                  g.items.length +
                  " 项 · " +
                  (g.id === "files" && g.items.every((i) => i.bytes === 0)
                    ? "均为空文件，默认不选"
                    : g.hint) +
                  " · " +
                  g.help
                : g.empty
            }}</small></span
          ></label
        >
        <details
          v-if="g.items.length"
          :open="g.id === 'tools' && g.items.some((i) => i.blocked)"
        >
          <summary>
            <ChevronRight />查看明细{{
              g.items.length > 20 ? " · 每次最多选择 20 项" : ""
            }}
          </summary>
          <div class="scroll">
            <label v-for="i in g.items" :key="i.key"
              ><input
                type="checkbox"
                v-model="selected"
                :value="i.key"
                :disabled="
                  running ||
                  i.blocked ||
                  (!selected.includes(i.key) &&
                    g.items.filter((x) => selected.includes(x.key)).length >=
                      20)
                "
                @change="permanent = false"
              /><span
                >{{ i.label }}<small>{{ i.note }}</small></span
              ></label
            >
          </div>
        </details>
      </div> </template
    ><label v-if="canDelete" class="hard"
      ><input
        type="checkbox"
        v-model="permanent"
        :disabled="running"
      />永久清除所选低风险临时文件，无法恢复</label
    >
    <p v-for="s in issues" :key="s" role="status">{{ s }}</p>
    <p v-for="(s, i) in results" :key="i" role="status">
      <CheckCircle v-if="s.startsWith('已处理选中')" />{{ s }}
    </p>
    <div class="actions">
      <div v-if="!review">
        <b>{{ pending ? step : "已选 " + wanted.length + " 类" }}</b><small
          >下一步只读检查，可逐项取消。</small
        >
      </div>
      <div v-else>
        <b>{{
          expired ? "预览已过期" : "已选 " + chosen.length + " 项"
        }}</b><small v-if="files.length"
          >{{ permanent ? "永久清除" : "可恢复隔离" }} {{ amount
          }}{{ permanent ? "" : " · 不释放空间" }}</small
        ><small v-if="irreversible" class="hard"
          >缓存维护和永久移除无法撤销，实际释放量以执行结果为准。</small
        >
      </div>
      <button class="outline" v-if="pending" @click="cancelRead">
        取消检查
      </button>
      <button class="outline" v-if="review" :disabled="running" @click="clear">
        <ArrowLeft />返回选择
      </button>
      <button
        class="primary"
        data-quick-preview
        v-if="!review || expired"
        :disabled="disabled || pending || !wanted.length"
        @click="preview"
      >
        <RefreshCw v-if="expired" />{{ expired ? "重新检查" : "预览清理" }}
      </button>
      <button
        v-else
        class="primary"
        data-quick-run
        :disabled="running || disabled || !chosen.length"
        @click="execute"
      >
        {{ running ? "处理中…" : "继续确认" }}
      </button>
    </div>
  </div>
</template>
<style scoped>
.plan {
  font-size: 15px;
  line-height: 1.55;
}
fieldset {
  border: 0;
  min-width: 0;
  margin: 0;
  padding: 0;
}
label,
.actions,
.part,
p {
  padding: 16px 24px;
  margin: 0;
  border-top: 1px solid #eeebf4;
}
label {
  display: flex;
  flex-wrap: nowrap;
  align-items: center;
  gap: 15px;
  cursor: pointer;
  font-size: 15px;
}
label span {
  min-width: 0;
  overflow-wrap: anywhere;
}
label input {
  flex: none;
}
.muted {
  color: #766e87;
}
.part > label {
  padding: 0;
  border: 0;
}
details {
  margin: 8px 0 0 32px;
}
summary {
  cursor: pointer;
  display: flex;
  align-items: center;
  gap: 5px;
  color: #6042b3;
  font-size: 14px;
  padding: 6px 0;
}
details[open] summary svg {
  transform: rotate(90deg);
}
.scroll {
  max-height: 245px;
  overflow: auto;
  background: #faf9fd;
  border: 1px solid #e9e5f2;
  border-radius: 10px;
  margin-top: 8px;
}
.scroll label {
  font-size: 14px;
  padding: 12px 16px;
}
.actions,
.lead,
p {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
.actions {
  background: #fbfaff;
}
.actions div {
  flex: 1 1 200px;
}
.actions button {
  display: inline-flex;
  gap: 6px;
}
.lead,
p {
  color: #523892;
  background: #f6f3ff;
  font-size: 14px;
}
svg {
  width: 17px;
  height: 17px;
}
.plan .hard {
  color: #a63634;
}
</style>
