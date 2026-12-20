<script setup lang="ts">
import { computed, ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
defineProps<{ size: (n: number) => string; notice?: string | null }>();
type Row = {
  period: string;
  days: number;
  scan: number;
  bytes: number;
  files: number;
  delta: number | null;
  started: number;
  errors: number;
  excluded: number;
  links: number;
  offline: number;
};
type View = {
  choices: { id: number[]; label: string | null }[];
  rows: Row[];
  plan: {
    root: number[] | null;
    hour: number;
    alerts: boolean;
    limit: number;
    delta: number;
    message: string | null;
  };
  result: string | null;
};
const data = ref<View>(),
  busy = ref(false),
  error = ref(""),
  period = ref("day"),
  root = ref<number[] | null>(null),
  alerts = ref(false),
  limit = ref(100),
  delta = ref(20),
  hour = ref(10);
const max = computed(() =>
  Math.max(1, ...(data.value?.rows ?? []).map((r) => r.bytes)),
);
const active = computed(
  () => !!(data.value?.plan.root || data.value?.plan.alerts),
);
async function load(kind = "read") {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  const action =
    kind === "enable"
      ? {
          kind,
          root: root.value,
          hour: hour.value,
          alerts: alerts.value,
          limit: alerts.value ? limit.value : 100,
          delta: alerts.value ? delta.value : 20,
        }
      : kind === "export"
        ? { kind, scan: data.value?.rows.at(-1)?.scan }
        : { kind };
  try {
    data.value = await invoke<View>("patrol", { action, period: period.value });
  } catch (e) {
    data.value = undefined;
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
onMounted(() => load());
</script>
<template>
  <main>
    <header>
      <div>
        <h1>巡检与报告</h1>
        <span>本机时间 · 退出后须重新授权</span>
      </div>
      <button :disabled="busy" @click="load()">刷新</button>
    </header>
    <p v-if="notice" role="alert">{{ notice }}</p>
    <p role="status">{{ error || data?.result || data?.plan.message }}</p>
    <template v-if="data">
      <section>
        <template v-if="active"
          ><strong
            >{{
              data.plan.root
                ? "每日 " + data.plan.hour + " 点后扫描一次"
                : "未安排扫描"
            }}{{ data.plan.alerts ? " · 容量提醒已开" : "" }}</strong
          >
          <p v-if="data.plan.alerts">
            可用空间低于 {{ data.plan.limit }} GiB 或一天减少至少
            {{ data.plan.delta }} GiB
          </p>
          <button data-stop :disabled="busy" @click="load('stop')">
            停止巡检和提醒
          </button></template
        >
        <template v-else>
          <label
            >每日目录
            <select v-model="root">
              <option :value="null">不扫描</option>
              <option
                v-for="c in data.choices"
                :key="c.id.join()"
                :value="c.id"
                :disabled="!c.label"
              >
                {{ c.label || "不可用" }}
              </option>
            </select></label
          >
          <label v-if="root"
            >起始小时
            <input v-model.number="hour" type="number" min="0" max="23"
          /></label>
          <label><input v-model="alerts" type="checkbox" /> C 盘容量提醒</label>
          <template v-if="alerts">
            <label
              >剩余不足（GiB）<input
                type="number"
                v-model.number="limit"
                min="1"
                data-limit
            /></label>
            <label
              >一天减少至少（GiB）<input
                type="number"
                v-model.number="delta"
                min="1"
                data-delta
            /></label>
          </template>
          <button
            data-arm
            :disabled="
              busy ||
              (!root && !alerts) ||
              (alerts &&
                ![limit, delta].every(
                  (n) => Number.isInteger(n) && n >= 1 && n <= 4294967295,
                ))
            "
            @click="load('enable')"
          >
            确认本次授权
          </button>
        </template>
        <p>
          从文件盘点页保存目录。错过时间会在当天空闲时补扫元数据。启用容量提醒后每十分钟核对一次，应用内提醒间隔超过一小时。
        </p>
      </section>
      <nav>
        <select v-model="period" :disabled="busy" data-period @change="load()">
          <option value="day">日报</option>
          <option value="week">周报</option>
          <option value="month">月报</option>
        </select>
        <button
          data-export
          :disabled="busy || !data.rows.length"
          @click="load('export')"
        >
          导出 Markdown 并定位
        </button>
      </nav>
      <p v-if="!data.rows.length">暂无完整扫描记录。</p>
      <template v-else>
        <p>最新完整范围 · 每期最后一次样本 · 差量相对上次有效基线</p>
        <div class="periods">
          <table>
            <thead>
              <tr>
                <th>周期起点</th>
                <th>记录天数</th>
                <th>文件数</th>
                <th>逻辑大小</th>
                <th>差量</th>
                <th>排除 / 链接 / 错误 / 离线</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="r in data.rows" :key="r.period">
                <td>
                  {{ r.period }}<br /><small>扫描 #{{ r.scan }}</small>
                </td>
                <td>{{ r.days }}</td>
                <td>{{ r.files }}</td>
                <td>
                  <meter :min="0" :max="max" :value="r.bytes" />
                  {{ size(r.bytes) }}
                </td>
                <td>
                  {{
                    r.delta === null
                      ? "未知"
                      : (r.delta < 0 ? "−" : "+") + size(Math.abs(r.delta))
                  }}
                </td>
                <td>
                  {{ r.excluded }} / {{ r.links }} / {{ r.errors }} /
                  {{ r.offline }}
                </td>
              </tr>
            </tbody>
          </table>
        </div></template
      >
    </template>
  </main>
</template>
<style scoped>
section,
nav {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
select {
  max-width: 320px;
}
section p {
  flex-basis: 100%;
}
.periods {
  overflow: auto;
  min-height: 120px;
}
meter {
  accent-color: teal;
}
</style>
