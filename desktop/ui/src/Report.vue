<script setup lang="ts">
import { computed, ref, onMounted, onBeforeUnmount } from "vue";
import { HardDrive, ChevronRight } from "@lucide/vue";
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
let mounted = true;
onBeforeUnmount(() => {
  mounted = false;
});
async function toggle() {
  if (busy.value || props.stale) return;
  if (props.enabled) return load("stop");
  // The host shows the exact scope before applying it. Never reuse an old plan.
  await load();
  if (!mounted || error.value || props.stale || props.enabled || !data.value)
    return;
  if (active.value) {
    emit("refresh");
    return;
  }
  await load("enable");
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
  alerts = ref(true),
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
    } else if (props.compact || !initialized) {
      persistent.value = false;
      alerts.value = true;
      hour.value = 0;
      volumes.value = [];
      limit.value = 20;
      delta.value = 50;
      thresholds.value = {};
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
      <div class="disk-icon"><HardDrive :size="21" aria-hidden="true" /></div>
      <div class="patrol-copy">
        <h2>自动巡检</h2>
        <p>
          {{
            enabled
              ? persistentActive
                ? "下次打开 WuMode 会继续巡检。"
                : "退出 WuMode 后停止巡检。"
              : "每小时检查磁盘，每天检查已保存的常用目录。空间不足或占用突增时提醒你。"
          }}
        </p>
      </div>
      <button class="patrol-details" :disabled="busy" @click="emit('details')">
        设置与报告 <ChevronRight :size="16" aria-hidden="true" />
      </button>
      <button
        type="button"
        class="patrol-switch"
        role="switch"
        aria-label="自动巡检"
        :aria-checked="!!enabled"
        :aria-busy="busy"
        :disabled="busy || stale"
        @click="toggle"
      >
        {{
          stale
            ? "待确认"
            : busy
              ? "处理中…"
              : enabled
                ? paused
                  ? "已暂停"
                  : "已开启"
                : "已关闭"
        }}
        <i aria-hidden="true"></i>
      </button>
    </div>
    <header v-else>
      <div>
        <h1 data-patrol-title>自动巡检与空间异常提醒</h1>
        <span>只查看文件信息，不会删除文件。</span>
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
    <p
      v-if="
        error ||
        (!compact && data?.result) ||
        (compact && !enabled && !active && data?.result) ||
        (!compact && !message && data?.plan.message)
      "
      role="status"
    >
      {{
        error ||
        data?.result ||
        (!compact && !message ? data?.plan.message : "")
      }}
    </p>
    <template v-if="data && !compact">
      <section>
        <template v-if="active">
          <strong>{{
            data.plan.persistent
              ? "下次打开 WuMode 时继续巡检"
              : "退出 WuMode 后停止巡检"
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
          <p>想换文件夹或调整提醒条件？先关闭巡检，再修改设置。</p>
          <button data-stop :disabled="busy" @click="load('stop')">
            关闭自动巡检
          </button>
        </template>
        <template v-else>
          <div class="setup">
            <h2>检查哪些位置？</h2>
            <label
              ><input
                v-model="alerts"
                type="checkbox"
                data-disks
              />每小时检查本机磁盘的剩余空间</label
            >
            <fieldset>
              <legend>每天检查这些文件夹</legend>
              <p v-if="!data.choices.some((c) => c.label)">
                还没有常用目录。可以先检查磁盘，想跟踪文件夹时，在「文件盘点」里保存常用目录。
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
              </div>
            </fieldset>
            <label class="persist"
              ><input
                type="checkbox"
                v-model="persistent"
                data-persistent
              />下次打开 WuMode 时继续巡检</label
            >
            <details class="advanced">
              <summary>调整检查时间和提醒条件</summary>
              <div
                class="scope"
                v-for="c in data.choices.filter(
                  (c) => c.label && selected.includes(c.id.join()),
                )"
                :key="c.id.join()"
              >
                <label
                  >{{ c.label }} · 增长多少时提醒（GiB）<input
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
                  <summary>为不同磁盘单独设置提醒</summary>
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
              <p>
                电脑空闲 5
                分钟后检查到期的文件夹。忙碌、全屏游戏或电量低时会延后。
              </p>
              <p v-if="alerts">
                一小时内可用空间减少约 30 GiB
                也会提醒。同级提醒一天只发一次，情况变严重时立即提醒。
              </p>
            </details>
            <p v-if="invalid" role="alert">
              {{
                !roots.length && !alerts
                  ? "请至少选择一个检查位置。"
                  : "请检查提醒数值。磁盘需填正整数，文件夹可以填 0。"
              }}
            </p>
            <button
              class="arm"
              data-arm
              :disabled="busy || stale || invalid"
              @click="load('enable')"
            >
              开启自动巡检
            </button>
          </div>
        </template>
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
  margin: 16px 0;
  padding: 16px 20px;
  background: #fff;
  border: 1px solid #e3deed;
  border-radius: 14px;
}
.patrol-row,
.patrol-details,
.patrol-switch {
  display: flex;
  align-items: center;
  gap: 14px;
}
.patrol-row {
  flex-wrap: wrap;
}
.disk-icon {
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  border-radius: 12px;
  color: #6442b7;
  background: #f1edfc;
}
.patrol-copy {
  flex: 1 1 270px;
}
.patrol-copy h2,
.setup h2 {
  margin: 0;
  font-size: 17px;
  font-weight: 650;
  line-height: 1.45;
}
.patrol-copy p {
  font-size: 13px;
  line-height: 1.6;
  color: #625b72;
  margin: 3px 0 0;
}
.patrol-row .patrol-details {
  color: #6241b6;
  gap: 3px;
  font-size: 14px;
  padding: 8px;
}
.patrol-row .patrol-switch {
  gap: 10px;
  padding: 8px 6px;
  min-height: 46px;
  color: #625b72;
  font-size: 14px;
  font-weight: 500;
  white-space: nowrap;
  margin-left: auto;
}
.patrol-switch i {
  display: block;
  position: relative;
  width: 48px;
  height: 28px;
  border-radius: 20px;
  background: #787485;
}
.patrol-switch i::after {
  content: "";
  position: absolute;
  inset: 4px auto auto 4px;
  width: 20px;
  height: 20px;
  border-radius: 50%;
  background: white;
  box-shadow: 0 1px 3px #241f4266;
}
.patrol-switch[aria-checked="true"] i {
  background: #6744bf;
}
.patrol-switch[aria-checked="true"] i::after {
  transform: translateX(20px);
}
.patrol-switch[aria-busy="true"] {
  cursor: wait;
}
@media (prefers-reduced-motion: no-preference) {
  .patrol-switch i {
    transition: background 0.16s;
  }
  .patrol-switch i::after {
    transition: transform 0.16s ease-out;
  }
}
.setup {
  width: 100%;
  display: grid;
  gap: 14px;
}
.setup label {
  cursor: pointer;
  min-height: 32px;
  overflow-wrap: anywhere;
}
.setup input[type="checkbox"] {
  width: 17px;
  height: 17px;
  flex-shrink: 0;
  accent-color: #6744bf;
}
.setup p {
  margin: 4px 0;
  color: #625b72;
  font-size: 14px;
}
.setup fieldset {
  margin: 0;
  padding: 10px 14px;
  border-color: #e3deed;
}
.setup .advanced {
  border-top: 1px solid #e3deed;
  padding-top: 12px;
}
.advanced summary {
  color: #6341b7;
  font-weight: 600;
  padding: 5px 0;
}
.advanced label {
  flex-wrap: wrap;
  margin: 8px 0;
}
.setup .arm {
  justify-self: start;
  background: #6442b7;
  color: white;
  padding: 10px 22px;
}
.setup .arm:hover {
  background: #50319e;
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
