<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import AskIcon from "./AskIcon.vue";

import { onMounted, ref, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
defineEmits<{ analyze: [string, string] }>();
const props = defineProps<{
  auto?: boolean;
  explain?: boolean;
  initialDays?: number;
  focusKind?: string;
}>();
onMounted(() => {
  if (props.auto) void run();
});
const kinds = { container: "容器", image: "镜像", volume: "卷" };
type Row = {
  kind: keyof typeof kinds;
  id: string;
  name: string;
  state: string;
  size: string;
  eligible: boolean;
  protected?: boolean;
};
type Report = [number, { rows: Row[]; totals: string[][] }];
type Action =
  | { kind: "protect"; index: number; locked: boolean }
  | { kind: "remove"; index: number }
  | { kind: "prune_cache"; days?: number };
const status = {
  updated: "保护设置已保存，重新读取后生效。",
  removed: "已确认移除",
  cancelled: "已取消",
  pruned: "缓存清理命令已完成，卷清单未变。",
  unconfirmed: "操作未确认，请核对本机状态。不会自动重试。",
};
const view = ref<Report>(),
  busy = ref(false),
  info = ref(""),
  page = ref(0);
const days = ref(props.initialDays ?? 30);
const stale = ref(false);
const before = ref<string[][]>([]);
let turn = 0,
  timer = 0;
function reset() {
  ++turn;
  clearTimeout(timer);
  if (view.value || busy.value)
    void Promise.resolve(invoke("close_docker")).catch(() => {});
  view.value = undefined;
  info.value = "";
  before.value = [];
  page.value = 0;
}
async function run(action?: Action) {
  if (busy.value) return;
  const id = ++turn;
  const previous = view.value;
  const oldPage = page.value;
  view.value = undefined;
  info.value = "";
  before.value = [];
  clearTimeout(timer);
  busy.value = true;
  page.value = 0;
  try {
    if (!action) {
      const next = await invoke<Report | null>("read_docker");
      if (!next || id !== turn) return;
      view.value = next;
    } else if (previous) {
      const result = await invoke<{
        status: keyof typeof status;
        before: string[][];
        report: Report | null;
      }>("docker_action", {
        generation: previous[0],
        action,
      });
      if (id !== turn) return;
      info.value = status[result.status];
      if (!result.report) return;
      view.value = result.report;
      before.value = result.before;
      const rows = result.report[1].rows;
      let target = oldPage;
      if (action.kind === "remove") {
        const old = previous[1].rows;
        info.value += " · " + old[action.index].name;
        const neighbor = old[action.index + 1] ?? old[action.index - 1];
        const at = rows.findIndex(
          (r) => r.kind === neighbor?.kind && r.id === neighbor.id,
        );
        if (at >= 0) target = Math.floor(at / 30);
      }
      page.value = Math.min(
        target,
        Math.max(0, Math.ceil(rows.length / 30) - 1),
      );
    }
    stale.value = false;
    timer = window.setTimeout(() => {
      if (turn === id) {
        stale.value = true;
        info.value = "当前为历史数据，请重新读取后再操作。";
      }
    }, 120000);
  } catch {
    if (id === turn)
      info.value = action
        ? status.unconfirmed
        : "本机 Docker 不可用或版本未通过核验，其他功能仍可使用。";
  } finally {
    busy.value = false;
  }
}
function hide() {
  if (document.hidden) reset();
}
document.addEventListener("visibilitychange", hide);
onBeforeUnmount(() => {
  reset();
  document.removeEventListener("visibilitychange", hide);
});
</script>
<template>
  <section>
    <h2>
      {{ focusKind === "cache" ? tr('Docker 构建缓存') : focusKind === "images" ? tr('Docker 镜像与引用') : tr('本机 Docker') }}
    </h2>
    <p>{{ tr(' 默认保护所有容器。关联的镜像和卷不能移除。只连接本机管道。移除不会进入隔离区。运行中的容器和被引用的卷不能移除。 ') }}</p>
    <button class="outline" data-docker :disabled="busy" @click="run()">{{ tr(' 读取本机资源 ') }}</button>
    <button v-if="view" class="outline" @click="reset">{{ tr('清空快照') }}</button>
    <p v-if="busy || info" role="status">
      {{ busy ? tr('等待本机确认或核对…') : displayMessage(info) }}
    </p>
    <template v-if="view">
      <div v-if="before.length" class="notice">
        <b>{{ tr('操作前后 · Docker 报告容量') }}</b>
        <p v-for="group in before" :key="group[0]">
          {{ group[0] }} · {{ group[2] }} →
          {{ view[1].totals.find((t) => t[0] === group[0])?.[2] ?? tr('未报告') }}
        </p>
        <small
          >{{ tr('同一引擎两次读数，包含同期其他操作，不能推算宿主磁盘释放量。') }}</small
        >
      </div>
      <p class="notice">{{ tr(' 已保护 {0} 个容器。Docker 的估算包含已停止的受保护容器，不能作为实际可释放空间。请以下方逐项核对结果为准。 ', view[1].rows.filter((r) => r.kind === "container" && r.protected)
            .length) }}</p>
      <table>
        <thead>
          <tr>
            <th>{{ tr('类型') }}</th>
            <th>{{ tr('数量') }}</th>
            <th>{{ tr('容量') }}</th>
            <th>{{ tr('引擎估算（未扣保护）') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(group, n) in view[1].totals" :key="group[0]">
            <td v-for="(value, i) in group" :key="i">
              {{ value
              }}<AskIcon
                v-if="explain && !i"
                :disabled="stale"
                @click="
                  $emit(
                    'analyze',
                    ':docker-total:' + view[0] + ':' + n,
                    'Docker · ' + group[0],
                  )
                "
              />
            </td>
          </tr>
        </tbody>
      </table>
      <label
        >{{ tr('构建缓存 ') }}<select
          v-model.number="days"
          :disabled="stale"
          :aria-label="tr('构建缓存时间范围')"
        >
          <option v-for="d in [3, 7, 30, 90, 180]" :value="d" :key="d">{{ tr(' 超过 {0} 天未用 ', d) }}</option>
        </select></label
      >
      <button
        data-prune
        :disabled="stale"
        class="outline"
        @click="run({ kind: 'prune_cache', ...(days === 30 ? {} : { days }) })"
      >{{ tr(' 清理超过 {0} 天未用的构建缓存 ', days) }}</button>
      <p>{{ tr('{0} 项 · 快照保留 2 分钟', view[1].rows.length) }}</p>
      <table>
        <thead>
          <tr>
            <th>{{ tr('类型') }}</th>
            <th>{{ tr('名称') }}</th>
            <th>{{ tr('容量') }}</th>
            <th>{{ tr('状态或驱动') }}</th>
            <th>{{ tr('操作') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="(row, i) in view[1].rows.slice(page * 30, page * 30 + 30)"
            :key="i"
          >
            <td>{{ displayMessage(kinds[row.kind]) }}</td>
            <td>
              <AskIcon
                v-if="explain"
                :disabled="stale"
                @click="
                  $emit(
                    'analyze',
                    ':docker:' + view[0] + ':' + (page * 30 + i),
                    kinds[row.kind] + ' · ' + row.name,
                  )
                "
              />{{ row.name }}<br />{{ row.id.slice(0, 20) }}
            </td>
            <td>{{ row.size }}</td>
            <td>{{ displayMessage(row.state) }}</td>
            <td>
              <button
                class="outline"
                data-remove
                :disabled="stale || !row.eligible || row.protected"
                @click="run({ kind: 'remove', index: page * 30 + i })"
              >
                {{ row.eligible && !row.protected ? tr('移除') : tr('受保护') }}
              </button>
              <button
                :disabled="stale"
                @click="
                  run({
                    kind: 'protect',
                    index: page * 30 + i,
                    locked: !row.protected,
                  })
                "
              >
                {{ row.protected ? tr('解除保护') : tr('保护') }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <footer v-if="view[1].rows.length > 30">
        <button :disabled="!page" @click="page--">{{ tr('上一页') }}</button>{{ tr('第 ') }}{{ page + 1 }}{{ tr(' 页') }}<button
          :disabled="(page + 1) * 30 >= view[1].rows.length"
          @click="page++"
        >{{ tr(' 下一页 ') }}</button>
      </footer>
    </template>
  </section>
</template>
<style scoped>
section {
  margin-block: 1rem;
  padding: 20px 24px;
  overflow-x: auto;
}
td,
th {
  text-align: left;
  overflow-wrap: anywhere;
  white-space: normal;
}
section > label {
  display: flex;
  align-items: center;
  gap: 12px;
  margin: 18px 0 12px;
}
section > button {
  margin: 4px 8px 8px 0;
}
</style>
