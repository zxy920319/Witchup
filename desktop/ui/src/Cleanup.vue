<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const inventory = useInventory();
type Rule = { id: number; path: string; kind: string };
type Held = {
  id: number;
  relative: string;
  bytes: number;
  phase: string;
  at: number;
};
type Row = { entry: number; relative: string; bytes: number; kind: string };
type Preview = { number: number; rows: Row[] };
const names: Record<string, string> = {
  protect: "保护",
  exclude: "排除",
  allow: "白名单",
};
type Audit = {
  id: number;
  object: string;
  action: string;
  outcome: string;
  at: number;
};
const outcomes: Record<string, string> = {
  unconfirmed: "当时未确认",
  verified: "已核验",
  failed: "未完成",
  cancelled: "已取消",
};
const records = ref<{ rules: Rule[]; holds: Held[]; audit?: Audit[] }>({
  rules: [],
  holds: [],
});
const preview = ref<Preview>(),
  selected = ref<number[]>([]),
  busy = ref(false),
  message = ref(""),
  failed = ref<string[]>([]);
const bytes = computed(
  () =>
    preview.value?.rows.reduce(
      (n, r) => n + (selected.value.includes(r.entry) ? r.bytes : 0),
      0,
    ) || 0,
);
let active = true;
function discard(p = preview.value) {
  if (p) void invoke("cleanup_discard", { number: p.number }).catch(() => {});
  preview.value = undefined;
  selected.value = [];
}
watch(
  () => inventory.last?.id,
  () => discard(),
);
onUnmounted(() => {
  active = false;
  discard();
});
const locations = ref<Record<number, string>>({});
async function probe(id: number) {
  if (busy.value) return;
  busy.value = true;
  delete locations.value[id];
  try {
    const result = await invoke<boolean | null>("cleanup_probe", { id });
    if (result !== null)
      locations.value[id] = result
        ? "隔离文件在位，恢复时将核对内容。"
        : "此位置未找到隔离文件，请核对原位置。";
  } catch {
    locations.value[id] =
      "无法确认位置，请检查原卷是否在线、根目录或访问权限。";
  } finally {
    busy.value = false;
  }
}
async function load() {
  locations.value = {};
  try {
    records.value = await invoke("cleanup_records");
  } catch {
    message.value = "无法读取本机规则和隔离记录。";
  }
}
onMounted(load);
async function act(action: string, id = 0) {
  if (busy.value) return;
  busy.value = true;
  message.value = "";
  failed.value = [];
  try {
    if (action === "hold") {
      const p = preview.value!;
      const ids = [...selected.value];
      const blocked = await invoke<number[] | null>("cleanup_hold", {
        number: p.number,
        entries: ids,
      });
      if (blocked) {
        failed.value = p.rows
          .filter((r) => blocked.includes(r.entry))
          .map((r) => r.relative);
        message.value =
          "已隔离 " +
          (ids.length - blocked.length) +
          " 项，未确认 " +
          blocked.length +
          " 项。请重新扫描核对。";
      } else message.value = "已取消隔离。";
      discard();
    } else {
      discard();
      const result = await invoke<Preview | null>("cleanup_pick", {
        action,
        id,
      });
      if (result && action === "preview") {
        if (!active || inventory.last?.id !== id) discard(result);
        else preview.value = result;
      } else if (result)
        message.value =
          action === "restore"
            ? "已核对原位置并恢复。"
            : "规则已更新，请重新预览。";
    }
  } catch {
    discard();
    message.value =
      "操作未完成。请检查扫描根目录、卷、占用或同名冲突。原记录可重新核对。";
  } finally {
    await load();
    busy.value = false;
  }
}
</script>
<template>
  <main>
    <header>
      <div>
        <h1>清理与恢复</h1>
        <span>只处理最近内容扫描中的临时文件，隔离后可恢复。</span>
      </div>
      <button
        class="primary"
        data-preview
        :disabled="busy || !inventory.last || inventory.busy"
        @click="act('preview', inventory.last?.id)"
      >
        生成预览
      </button>
    </header>
    <p role="status" v-if="message">{{ message }}</p>
    <p v-for="name in failed" :key="name">未确认 · {{ name }}</p>
    <section v-if="preview">
      <div class="tools">
        <h2>清理预览</h2>
        <span
          >已选 {{ selected.length }} 项 ·
          {{ bytes.toLocaleString() }} 字节</span
        >
        <button
          class="outline"
          :disabled="busy || !selected.length"
          @click="act('hold')"
        >
          确认隔离
        </button>
      </div>
      <p v-if="!preview.rows.length">
        没有可核验的候选。请开启内容检测并检查规则。
      </p>
      <p v-else>最多显示 200 项，每批最多选择 20 项。清单不自动勾选。</p>
      <label v-for="row in preview.rows" :key="row.entry"
        ><input
          type="checkbox"
          v-model="selected"
          :value="row.entry"
          :disabled="
            busy || (selected.length >= 20 && !selected.includes(row.entry))
          "
        />{{ row.relative }} · {{ row.bytes.toLocaleString() }} 字节 ·
        {{ row.kind === "low" ? "低风险" : "人工复核" }}</label
      >
    </section>
    <section>
      <div class="tools">
        <h2>隔离区 · {{ records.holds.length }}</h2>
        <button data-refresh-holds @click="load" :disabled="busy">刷新</button>
      </div>
      <p v-if="!records.holds.length">暂无隔离文件</p>
      <p v-else>
        隔离文件仍占用磁盘空间。自动清除已关闭，满 30 天也不会自动删除。
      </p>
      <p v-if="records.holds.some((h) => h.phase !== 'held')" role="alert">
        上次操作中断。请重新选择原扫描目录核对文件。即使文件已在原位置，也需核对内容后才能结清记录。遇到同名冲突时会保留双方文件。
      </p>
      <div class="line" v-for="h in records.holds" :key="h.id">
        <div>
          <span>#{{ h.id }}</span> {{ h.relative }}<br /><span
            >{{
              h.phase === "held"
                ? "已隔离"
                : h.phase === "returning"
                  ? "恢复中断"
                  : "隔离中断"
            }}
            · {{ h.bytes.toLocaleString() }} 字节 ·
            {{ new Date(h.at * 1000).toLocaleString("zh-CN") }}</span
          >
        </div>
        <span role="status">{{ locations[h.id] }}</span>
        <button :disabled="busy" @click="probe(h.id)">检查位置</button>
        <button :disabled="busy" @click="act('restore', h.id)">
          {{ h.phase === "held" ? "恢复原位置" : "核对并恢复" }}
        </button>
      </div>
    </section>
    <section>
      <div class="tools">
        <h2>清理规则</h2>
        <button
          v-for="(label, kind) in names"
          :key="kind"
          :disabled="busy"
          @click="act(String(kind))"
        >
          添加{{ label }}
        </button>
      </div>
      <p>
        仅限本机 Temp 或白名单内至少 14
        天未修改的候选。保护和排除优先，同一目录需要先移除保护或排除规则才能加入白名单。满
        30 天的 .tmp 标为低风险。
      </p>
      <div class="line" v-for="r in records.rules" :key="r.id">
        <div>{{ names[r.kind] }} · {{ r.path }}</div>
        <button :disabled="busy" @click="act('remove', r.id)">移除</button>
      </div>
    </section>
    <section v-if="records.audit?.length">
      <div class="tools">
        <h2>近期操作</h2>
        <span>最多 100 条 · 仅本机</span>
      </div>
      <p>
        隔离记录使用扫描号和条目号，恢复记录使用隔离编号。中断时的记录保留原状态，请以最新核验为准。
      </p>
      <div class="line" v-for="a in records.audit" :key="a.id">
        <span>{{ a.action === "hold" ? "隔离" : "恢复" }} {{ a.object }}</span>
        <span>{{ outcomes[a.outcome] || "待核对" }}</span>
        <time>{{ new Date(a.at * 1000).toLocaleString("zh-CN") }}</time>
      </div>
    </section>
  </main>
</template>
<style scoped>
section {
  margin-bottom: 18px;
  padding-bottom: 12px;
}
p,
label,
.line {
  margin: 8px 22px;
  overflow-wrap: anywhere;
}
.line {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid #eeeaf5;
  padding-top: 8px;
}
button,
input {
  flex-shrink: 0;
}
p {
  font-size: 14px;
  color: #625a73;
}
</style>
