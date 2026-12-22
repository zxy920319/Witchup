<script setup lang="ts">
import { computed, ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
const props = defineProps<{
  size: (n: number) => string;
  notice?: string | null;
  compact?: boolean;
  enabled?: boolean;
  persistentActive?: boolean;
  snoozed?: boolean;
  hasAlert?: boolean;
  trends?: string[];
  message?: string | null;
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
type Rule = { id: number[]; threshold: number };
type Volume = { letter: string; limit: number; delta: number; rapid: number };
type View = {
  choices: { id: number[]; label: string | null }[];
  rows: Row[];
  plan: {
    roots: Rule[];
    next?: number;
    hour?: number;
    persistent: boolean;
    volumes: Volume[];
    alerts: boolean;
    limit: number;
    delta: number;
    message: string | null;
  };
  result: string | null;
};
let initialized = false;
const data = ref<View>(),
  busy = ref(false),
  error = ref(""),
  period = ref("day"),
  selected = ref<string[]>([]),
  thresholds = ref<Record<string, number>>({}),
  volumes = ref<Volume[]>([]),
  persistent = ref(false),
  hour = ref(0),
  alerts = ref(!!props.compact),
  limit = ref(20),
  delta = ref(50);
const roots = computed(() =>
  (data.value?.choices ?? [])
    .filter((c) => c.label && selected.value.includes(c.id.join()))
    .map((c) => ({ id: c.id, threshold: thresholds.value[c.id.join()] ?? 30 })),
);
const letters = computed(() =>
  Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ").filter(
    (l) => !volumes.value.some((v) => v.letter === l),
  ),
);
const nextLetter = ref("C");
function addVolume() {
  if (!letters.value.includes(nextLetter.value)) return;
  volumes.value.push({
    letter: nextLetter.value,
    limit: limit.value,
    delta: delta.value,
    rapid: 30,
  });
  nextLetter.value = letters.value.includes("D")
    ? "D"
    : (letters.value[0] ?? "");
}
function valid(value: number, min = 1) {
  return Number.isInteger(value) && value >= min && value <= 4294967295;
}
const invalid = computed(
  () =>
    (!roots.value.length && !alerts.value) ||
    roots.value.some((r) => !valid(r.threshold, 0)) ||
    (alerts.value &&
      (!valid(limit.value) ||
        !valid(delta.value) ||
        volumes.value.some(
          (v) => ![v.limit, v.delta, v.rapid].every((n) => valid(n)),
        ))),
);
const max = computed(() =>
  Math.max(1, ...(data.value?.rows ?? []).map((r) => r.bytes)),
);
const active = computed(
  () => !!(data.value?.plan.roots?.length || data.value?.plan.alerts),
);
async function load(kind = "read") {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  const action =
    kind === "enable"
      ? {
          kind,
          root: null,
          hour: roots.value.length ? hour.value : 0,
          ...(roots.value.length ? { roots: roots.value } : {}),
          ...(persistent.value ? { persistent: true } : {}),
          ...(alerts.value && volumes.value.length
            ? { volumes: volumes.value }
            : {}),
          alerts: alerts.value,
          limit: alerts.value ? limit.value : 20,
          delta: alerts.value ? delta.value : 50,
        }
      : kind === "export"
        ? { kind, scan: data.value?.rows.at(-1)?.scan }
        : { kind };
  try {
    data.value = await invoke<View>("patrol", { action, period: period.value });
    const plan = data.value.plan;
    if (active.value) {
      selected.value = (plan.roots ?? []).map((r) => r.id.join());
      for (const rule of plan.roots ?? [])
        thresholds.value[rule.id.join()] = rule.threshold;
      persistent.value = !!plan.persistent;
      alerts.value = plan.alerts;
      limit.value = plan.limit ?? 20;
      delta.value = plan.delta ?? 50;
      hour.value = plan.hour ?? 0;
      volumes.value = (plan.volumes ?? []).map((v) => ({ ...v }));
      nextLetter.value = letters.value[0] ?? "";
    } else if (!initialized && props.compact) {
      // Initial suggestions only. Never implicitly add a newly saved directory to an existing plan.
      const choices = data.value.choices.filter((c) => c.label);
      const path = (s: string) => s.toLowerCase().replace(/\\+$/, "") + "\\";
      selected.value = choices
        .filter(
          (c) =>
            !choices.some(
              (o) => o !== c && path(c.label!).startsWith(path(o.label!)),
            ),
        )
        .map((c) => c.id.join());
    }
    initialized = true;
    for (const choice of data.value.choices)
      thresholds.value[choice.id.join()] ??= 30;
  } catch (e) {
    error.value = String(e);
  } finally {
    if (kind !== "read" && kind !== "export") {
      emit("refresh");
      if (data.value && !error.value) configuring.value = false;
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
        <p>
          每天检查所选目录，每小时检查磁盘容量。{{
            persistentActive ? "下次启动自动恢复。" : "可选择本次或持续授权。"
          }}
        </p>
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
        <h1 data-patrol-title>自动巡检与空间异常提醒</h1>
        <span>仅盘点文件属性，清理操作由你决定</span>
      </div>
      <button :disabled="busy" @click="load()">刷新</button>
    </header>
    <template v-if="!snoozed">
      <slot />
      <p v-for="line in trends" :key="line">{{ line }}</p>
    </template>
    <div v-if="hasAlert && !snoozed" class="ops">
      <button :disabled="busy" @click="load('later')">一小时后提醒</button>
      <button :disabled="busy" @click="load('ignore')">忽略本次全部提醒</button>
    </div>
    <p v-if="snoozed">提醒已暂缓一小时</p>
    <p v-if="message">{{ message }}</p>
    <p v-if="notice && !snoozed" role="alert">{{ notice }}</p>
    <p role="status">
      {{
        error ||
        data?.result ||
        (!compact && !message ? data?.plan.message : "")
      }}
    </p>
    <template v-if="data && (!compact || (configuring && !enabled))">
      <section>
        <template v-if="active">
          <strong>{{
            data.plan.persistent
              ? "持续授权 · 下次启动自动恢复"
              : "本次授权 · 退出后停止"
          }}</strong>
          <p v-if="data.plan.hour">每天 {{ data.plan.hour }} 点后空闲时巡检</p>
          <div class="scope" v-for="r in data.plan.roots" :key="r.id.join()">
            <span>{{
              data.choices.find((c) => c.id.join() === r.id.join())?.label ||
              "目录不可用"
            }}</span>
            <span>{{
              r.threshold ? "增长 " + r.threshold + " GiB 提醒" : "只记录"
            }}</span>
          </div>
          <p v-if="data.plan.alerts">
            每小时检查磁盘 · 默认剩余不足 {{ data.plan.limit }} GiB 或一天减少
            {{ data.plan.delta }} GiB
          </p>
          <p v-for="v in data.plan.volumes" :key="v.letter">
            {{ v.letter }} 盘 · 剩余不足 {{ v.limit }} GiB 或一小时减少
            {{ v.rapid }} GiB、一天减少 {{ v.delta }} GiB
          </p>
          <p v-if="data.plan.alerts && data.plan.next">
            下次容量检查最早在
            {{ new Date(data.plan.next * 1000).toLocaleString("zh-CN") }}
          </p>
          <p>需调整范围或阈值时，先停止巡检，再修改并重新授权。</p>
          <button data-stop :disabled="busy" @click="load('stop')">
            停止巡检和提醒
          </button>
        </template>
        <template v-else>
          <fieldset>
            <legend>常用目录 · 每 24 小时检查一次</legend>
            <p v-if="!data.choices.length">
              还没有常用目录，可先只启用容量提醒。
            </p>
            <div class="scope" v-for="c in data.choices" :key="c.id.join()">
              <label
                ><input
                  type="checkbox"
                  v-model="selected"
                  :value="c.id.join()"
                  :disabled="!c.label"
                  data-root
                />{{ c.label || "目录不可用" }}</label
              >
              <label v-if="selected.includes(c.id.join())"
                >增长提醒（GiB）<input
                  type="number"
                  min="0"
                  v-model.number="thresholds[c.id.join()]"
                  data-threshold
              /></label>
            </div>
            <label v-if="selected.length"
              >常规巡检时间
              <select v-model.number="hour">
                <option :value="0">空闲时自动安排</option>
                <option v-for="h in 23" :key="h" :value="h">
                  每天 {{ h }} 点后空闲时
                </option>
              </select>
            </label>
            <p v-if="selected.length">
              0 表示只记录。默认增长 30 GiB 提醒，增长 10 GiB 且超过或等于 30%
              时在应用内提示。满 100 GiB 为严重增长。
            </p>
          </fieldset>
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
            <details>
              <summary>按盘符设置阈值</summary>
              <div v-for="(v, i) in volumes" :key="v.letter" class="ops">
                <strong>{{ v.letter }} 盘</strong>
                <label
                  >剩余不足<input
                    type="number"
                    min="1"
                    v-model.number="v.limit"
                /></label>
                <label
                  >一小时减少<input
                    type="number"
                    min="1"
                    v-model.number="v.rapid"
                /></label>
                <label
                  >一天减少<input
                    type="number"
                    min="1"
                    v-model.number="v.delta"
                /></label>
                <button
                  @click="
                    volumes.splice(i, 1);
                    nextLetter = v.letter;
                  "
                >
                  恢复默认
                </button>
              </div>
              <div class="ops" v-if="letters.length">
                <select v-model="nextLetter" aria-label="盘符">
                  <option v-for="l in letters" :key="l" :value="l">
                    {{ l }} 盘
                  </option>
                </select>
                <button @click="addVolume">添加规则</button
                ><small>仅用于本地固定磁盘，单位 GiB</small>
              </div>
            </details>
          </template>
          <label class="persist"
            ><input
              type="checkbox"
              v-model="persistent"
              data-persistent
            />持续授权，下次启动 WuMode 时自动恢复</label
          >
          <button v-if="compact" :disabled="busy" @click="configuring = false">
            取消
          </button>
          <button
            data-arm
            :disabled="busy || stale || invalid"
            @click="load('enable')"
          >
            {{ persistent ? "确认持续授权" : "确认本次授权" }}
          </button>
        </template>
        <p>
          从文件盘点页保存目录。到期后空闲 5
          分钟再检查，忙碌、全屏游戏或低电量时延后。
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
fieldset,
details,
.persist {
  flex-basis: 100%;
  min-width: 0;
}
fieldset {
  border: 1px solid #879a9b50;
  border-radius: 12px;
  padding: 12px;
}
.ops,
.scope {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  margin: 8px 0;
}
.scope {
  justify-content: space-between;
  width: 100%;
  overflow-wrap: anywhere;
}
.scope label:first-child {
  flex: 1 1 200px;
  min-width: 0;
}
input[type="number"] {
  width: 86px;
  margin-left: 6px;
}
summary {
  cursor: pointer;
}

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
