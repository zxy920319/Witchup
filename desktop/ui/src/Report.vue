<script setup lang="ts">
import { computed, ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{
  size: (n: number) => string;
  notice?: string | null;
  compact?: boolean;
  enabled?: boolean;
  stale?: boolean;
  paused?: boolean;
}>();
const emit = defineEmits<{ refresh: []; details: [] }>();
const configuring = ref(false);
function toggle() {
  if (busy.value || props.stale) return;
  if (props.enabled) void load("stop");
  else {
    configuring.value = !configuring.value;
    if (configuring.value) void load();
    else error.value = "";
  }
}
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
  alerts = ref(!!props.compact),
  limit = ref(20),
  delta = ref(50),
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
          limit: alerts.value ? limit.value : 20,
          delta: alerts.value ? delta.value : 50,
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
    if (kind === "enable" || kind === "stop") {
      emit("refresh");
      if (data.value) configuring.value = false;
    }
    busy.value = false;
  }
}
onMounted(() => {
  if (!props.compact) void load();
});
</script>
<template>
  <component
    :is="compact ? 'div' : 'main'"
    :class="{ 'patrol-panel': compact }"
  >
    <div v-if="compact" class="patrol-row">
      <div>
        <strong>自动巡检</strong>
        <span>{{
          stale
            ? "状态待确认"
            : enabled
              ? paused
                ? "已开启 · 已暂停"
                : "已开启"
              : "已关闭"
        }}</span>
        <p>按授权范围每日扫描目录或每小时检查磁盘容量。退出后需重新授权。</p>
      </div>
      <button class="inv-link" :disabled="busy" @click="emit('details')">
        巡检与报告
      </button>
      <button
        type="button"
        class="patrol-switch"
        role="switch"
        aria-label="自动巡检"
        :aria-checked="!!enabled"
        :disabled="busy || stale"
        :aria-expanded="configuring"
        @click="toggle"
      >
        <span />
      </button>
    </div>
    <header v-else>
      <div>
        <h1>自动巡检与空间异常提醒</h1>
        <span>本机时间 · 退出后须重新授权</span>
      </div>
      <button :disabled="busy" @click="load()">刷新</button>
    </header>
    <slot />
    <p v-if="notice" role="alert">{{ notice }}</p>
    <p role="status">
      {{ error || data?.result || (!compact ? data?.plan.message : "") }}
    </p>
    <template v-if="data && (!compact || (configuring && !enabled))">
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
          <label
            ><input v-model="alerts" type="checkbox" />
            本地固定磁盘容量提醒</label
          >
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
          <button v-if="compact" :disabled="busy" @click="configuring = false">
            取消
          </button>
          <button
            data-arm
            :disabled="
              busy ||
              stale ||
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
          从文件盘点页保存目录。错过时间会在当天空闲时补扫元数据。
          <template v-if="active ? data.plan.alerts : alerts">
            启用容量提醒后每小时检查一次，约一小时减少 30 GiB 也会提醒。
            <template v-if="(active ? data.plan.limit : limit) === 20"
              >剩余不足 50 GiB 时先提示关注。</template
            >
            同级容量提醒 24 小时内不重复，风险升级时立即提示。
          </template>
        </p>
      </section>
      <template v-if="!compact">
        <nav>
          <select
            v-model="period"
            :disabled="busy"
            data-period
            @change="load()"
          >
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
    </template>
  </component>
</template>
<style scoped>
.patrol-panel {
  margin: 14px 0;
  padding: 14px 16px;
  border: 1px solid #879a9b50;
  border-radius: 12px;
}
.patrol-row {
  display: flex;
  gap: 16px;
  align-items: center;
  flex-wrap: wrap;
}
.patrol-row > div {
  flex: 1 1 240px;
}
.patrol-row strong {
  margin-right: 10px;
}
.patrol-row p,
.patrol-row span {
  font-size: 13px;
  opacity: 0.8;
  margin: 4px 0 0;
}
.patrol-row .patrol-switch {
  display: flex;
  justify-content: flex-start;
  padding: 3px;
  width: 44px;
  height: 26px;
  min-height: 0;
  border: none;
  background: #687678;
  border-radius: 16px;
}
.patrol-switch[aria-checked="true"] {
  background: #087968;
}
.patrol-switch span {
  display: block;
  width: 20px;
  height: 20px;
  margin: 0;
  border-radius: 50%;
  background: white;
  opacity: 1;
}
.patrol-switch[aria-checked="true"] span {
  transform: translateX(18px);
}
.patrol-switch:focus-visible {
  outline: 2px solid currentColor;
  outline-offset: 3px;
}
.patrol-panel section {
  margin-top: 12px;
}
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
