<script setup lang="ts">
import AskIcon from "./AskIcon.vue";

import { ref, computed, watch, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import {
  HardDrive,
  Layers,
  Folder,
  ScanLine,
  ArrowUp,
  ChevronRight,
  CircleAlert,
} from "@lucide/vue";

import { useInventory } from "./inventory";
import type { SpaceEntry as Entry, SpaceSelection } from "./space";
import SpaceRanking from "./SpaceRanking.vue";
const props = defineProps<{ id: number; size: (n: number | null) => string }>();
const store = useInventory();
const emit = defineEmits<{ select: [value: SpaceSelection] }>();
const ranking = defineModel<boolean>("ranking", { required: true });
const dirs = computed(() => store.mapDirs);
const root = ref<HTMLElement>();
watch(dirs, (next, old) => {
  if (!next.length && old.length && !restore) {
    offset.value = 0;
    parents.length = 0;
  }
});
const data = ref<Entry[]>([]),
  rows = ref<Entry[]>([]),
  error = ref(false),
  loading = ref(false),
  retry = ref(0),
  offset = ref(0);
const hovered = ref<Entry>();
const total = computed(() => data.value[0]?.total ?? 0);
const percent = (e: Entry) =>
  total.value ? ((e.bytes * 100) / total.value).toFixed(1) + "%" : "—";
const filtered = computed(() => !!(store.filter || store.modelsOnly));
const scope = computed(() =>
  JSON.stringify([props.id, store.filter, store.modelsOnly, store.archived]),
);
const cache = new Map<string, Entry[]>();
type Position = {
  offset: number;
  focus: string;
  top: number;
  files: number;
  ranking: boolean;
};
const parents: Position[] = [];
let moveFocus = false;
let remaining = false;
let restore: Position | undefined;
watch(scope, () => {
  moveFocus = false;
  remaining = false;
  cache.clear();
  parents.length = 0;
  offset.value = 0;
  restore = undefined;
});
function inspect(r: Entry, ask = false) {
  emit("select", {
    path: [...dirs.value, r.name].join("\\"),
    folder: r.folder,
    bytes: r.bytes,
    ask,
  });
}
function open(r: Entry, focus: string) {
  if (!r.folder) {
    inspect(r);
    return;
  }
  moveFocus = true;
  parents[dirs.value.length] = {
    offset: offset.value,
    focus,
    top: window.scrollY,
    ranking: ranking.value,
    files: store.offset,
  };
  offset.value = 0;
  restore = undefined;
  store.mapDirs = [...dirs.value, r.name];
}
function up(depth: number) {
  if (depth < 0 || depth >= dirs.value.length) return;
  moveFocus = true;
  restore = parents[depth];
  parents.length = depth;
  offset.value = restore?.offset ?? 0;
  ranking.value = restore?.ranking ?? ranking.value;
  store.mapDirs = dirs.value.slice(0, depth);
}
function navigate(e: KeyboardEvent) {
  if (e.altKey || e.ctrlKey || e.metaKey || (e.target as HTMLElement).closest("input,select,.duplicates")) return;
  if (e.key === "Backspace") {
    e.preventDefault();
    up(dirs.value.length - 1);
    return;
  }
  const a = Array.from(
    root.value!.querySelectorAll<HTMLButtonElement>(
      (e.target as HTMLElement).closest(".canvas")
        ? ".canvas [data-tile]"
        : "[data-index]",
    ),
  );
  const i = a.indexOf(e.target as HTMLButtonElement);
  if (
    i < 0 ||
    !["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight"].includes(e.key)
  )
    return;
  e.preventDefault();
  a[(i + (/Right|Down/.test(e.key) ? 1 : -1) + a.length) % a.length]?.focus();
}
async function rest() {
  ranking.value = true;
  if (offset.value) {
    remaining = true;
    offset.value = 0;
    return;
  }
  await nextTick();
  root.value?.querySelector<HTMLElement>('[data-index="12"]')?.focus();
}
watch(
  [scope, dirs, retry, offset],
  (_, __, stop) => {
    let active = true;
    const timer = setTimeout(() => {
      if (active) {
        active = false;
        error.value = true;
        loading.value = false;
      }
    }, 15000);
    stop(() => {
      active = false;
      clearTimeout(timer);
    });
    loading.value = true;
    error.value = false;
    hovered.value = undefined;
    rows.value = [];
    data.value = [];
    const prefix = dirs.value.join("\\");
    const page = async (start: number) => {
      const key = JSON.stringify([prefix, start]);
      const hit = cache.get(key);
      if (hit) return hit;
      const result = await invoke<Entry[]>("space_map", {
        id: props.id,
        prefix,
        offset: start,
        modelsOnly: store.modelsOnly,
        filter: store.filter,
        ...(store.archived ? { archive: true } : {}),
      });
      if (active) {
        if (cache.size >= 64) cache.delete(cache.keys().next().value!);
        cache.set(key, result);
      }
      return result;
    };
    async function load() {
      try {
        const first = await page(0);
        if (!active) return;
        const list = offset.value ? await page(offset.value) : first;
        if (!active) return;
        data.value = first;
        rows.value = list;
        loading.value = false;
        clearTimeout(timer);
        const pos = restore;
        restore = undefined;
        if (pos?.files) await store.load(pos.files);
        await nextTick();
        if (!active) return;
        const focus = moveFocus;
        moveFocus = false;
        if (remaining) {
          remaining = false;
          root.value?.querySelector<HTMLElement>('[data-index="12"]')?.focus();
        } else if (pos) {
          root.value
            ?.querySelector<HTMLElement>(pos.focus)
            ?.focus({ preventScroll: true });
          window.scrollTo(0, pos.top);
        } else if (focus)
          root.value
            ?.querySelector<HTMLElement>(
              offset.value ? "[data-index]" : "[data-up]",
            )
            ?.focus({ preventScroll: !offset.value });
      } catch {
        if (active) {
          error.value = true;
          loading.value = false;
          clearTimeout(timer);
        }
      }
    }
    const delay = setTimeout(load, store.filter ? 180 : 0);
    stop(() => clearTimeout(delay));
  },
  { immediate: true },
);
const palette = [
  "#277f80",
  "#95558c",
  "#4368ac",
  "#7952cb",
  "#4077a3",
  "#b16f51",
  "#467364",
  "#7962a0",
];
const tiles = computed(() => {
  const items = data.value.slice(0, 12).filter((e) => e.bytes > 0);
  const sum = (a: Entry[]) => a.reduce((n, r) => n + r.bytes, 0);
  const rest = total.value - sum(items);
  if (rest > 0)
    items.push({
      items: 0,
      name: "其余项目",
      bytes: rest,
      folder: false,
      total: total.value,
      files: 0,
    });
  const output: {
    entry: Entry;
    style: Record<string, string>;
    tiny: boolean;
  }[] = [];
  function split(rows: Entry[], x: number, y: number, w: number, h: number) {
    if (!rows.length) return;
    if (rows.length === 1) {
      output.push({
        entry: rows[0],
        tiny: w < 10 || h < 14,
        style: {
          left: x + "%",
          top: y + "%",
          width: w + "%",
          height: h + "%",
          background: palette[output.length % palette.length],
        },
      });
      return;
    }
    const all = sum(rows);
    let i = 1,
      n = rows[0].bytes;
    while (
      i < rows.length - 1 &&
      Math.abs(n + rows[i].bytes - all / 2) < Math.abs(n - all / 2)
    )
      n += rows[i++].bytes;
    const f = n / all;
    if (w * 2.7 > h) {
      split(rows.slice(0, i), x, y, w * f, h);
      split(rows.slice(i), x + w * f, y, w * (1 - f), h);
    } else {
      split(rows.slice(0, i), x, y, w, h * f);
      split(rows.slice(i), x, y + h * f, w, h * (1 - f));
    }
  }
  split(items, 0, 0, 100, 100);
  return output;
});
const display = (s: string) => s.replace(/^([A-Z])盘-\d+$/, "$1 盘");
</script>
<template>
  <div ref="root" @keydown="navigate">
    <div class="result-toolbar">
      <button
        data-up
        title="返回上级"
        aria-label="返回上级"
        :disabled="!dirs.length"
        @click="up(dirs.length - 1)"
      >
        <ArrowUp />
      </button>
      <nav class="result-path" aria-label="空间地图路径">
        <button :disabled="!dirs.length" @click="up(0)">
          {{ id < 0 ? "所有磁盘" : "本次扫描" }}
        </button>
        <template v-for="(part, i) in dirs" :key="i">
          <ChevronRight aria-hidden="true" />
          <button
            :title="part"
            :disabled="i === dirs.length - 1"
            @click="up(i + 1)"
          >
            {{ display(part) }}
          </button>
        </template>
      </nav>
      <slot name="controls" />
    </div>
    <slot name="duplicates" />
    <div class="result-status">
      <span v-if="store.last?.status === 'partial'"
        ><CircleAlert />部分完成 ·
        排名仅包含已读取的文件，未读取的项目可能更大。</span
      >
      <slot name="counts" />
    </div>
    <p v-if="filtered" class="meta">
      按当前筛选重新计算本层占比。
      <button
        @click="
          store.filter = '';
          store.modelsOnly = false;
        "
      >
        清除筛选
      </button>
    </p>
    <p v-if="loading" role="status">正在汇总本层空间…</p>
    <p v-else-if="error" role="alert">
      空间地图暂不可用，索引可能已失效。<button @click="retry++">
        重新读取
      </button>
    </p>
    <template v-else-if="data.length">
      <section class="measures">
        <div>
          <small
            ><HardDrive />{{
              filtered ? "匹配逻辑大小" : "本层逻辑大小"
            }}</small
          ><b>{{ size(total) }}</b>
        </div>
        <div>
          <small><Folder />本层项目</small
          ><b>{{ data[0].items ?? data.length }}</b>
        </div>
        <div>
          <small><Layers />最大项目</small
          ><b :title="data[0].name">{{ display(data[0].name) }}</b>
        </div>
        <div>
          <small><ScanLine />占本层</small><b>{{ percent(data[0]) }}</b>
        </div>
      </section>
    </template>
    <p v-else role="status">
      {{ filtered ? "当前目录没有匹配文件。" : "本层没有已索引文件。" }}
    </p>
    <section class="chart" v-if="data.length">
      <div class="canvas" v-if="tiles.length" :aria-busy="loading">
        <div
          class="tile"
          v-for="({ entry: r, style, tiny }, i) in tiles"
          :key="i"
          :style="style"
        >
          <button
            class="tile-open"
            :disabled="loading"
            :aria-label="r.name + ' ' + size(r.bytes)"
            :title="r.name + ' · ' + size(r.bytes)"
            @focus="hovered = r"
            @mouseenter="hovered = r"
            :data-tile="i"
            @click="
              i === 12 ? rest() : open(r, '[data-tile=&quot;' + i + '&quot;]')
            "
          >
            <template v-if="!tiny"
              ><b>{{ display(r.name) }}</b
              ><span>{{ size(r.bytes) }}</span></template
            >
          </button>
          <AskIcon
            v-if="!tiny && i !== 12 && !store.archived"
            :disabled="loading"
            @click="inspect(r, true)"
          />
        </div>
      </div>
      <small
        >{{
          hovered
            ? hovered.name +
              " · " +
              size(hovered.bytes) +
              " · " +
              percent(hovered)
            : "点击目录深入查看。展示本层最大的 12 项，其余合并显示。"
        }}
        · 逻辑大小不等于可释放空间</small
      >
      <button v-if="data.length > 12" class="outline" @click="rest">
        查看其余 {{ data[0].items - 12 }} 项
      </button>
      <AskIcon
        v-if="dirs.length && !store.archived"
        class="outline"
        @click="
          emit('select', {
            path: dirs.join('\\'),
            folder: true,
            bytes: total,
            ask: true,
          })
        "
      />
    </section>
    <nav class="result-tabs" aria-label="盘点视图">
      <button :aria-pressed="!ranking" @click="ranking = false">
        全部文件
      </button>
      <button data-folders :aria-pressed="ranking" @click="ranking = true">
        本层排名
      </button>
    </nav>
    <SpaceRanking
      v-if="ranking && rows.length"
      :rows="rows"
      :dirs="dirs"
      :id="id"
      :archived="store.archived"
      @ask="inspect($event, true)"
      :offset="offset"
      :size="size"
      @page="
        moveFocus = true;
        offset = $event;
      "
      @inspect="inspect"
      @open="
        open($event, '[data-index=&quot;' + rows.indexOf($event) + '&quot;]')
      "
    />
  </div>
</template>
<style scoped>
.canvas[aria-busy="true"] {
  opacity: 0.55;
  pointer-events: none;
}
.measures {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  padding: 18px 0;
  margin: 16px 0 20px;
}
.measures div {
  padding: 0 20px;
}
.measures div + div {
  border-left: 1px solid #edeaf4;
}
.measures b {
  display: block;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  font-size: 20px;
  margin-top: 6px;
}
.measures svg {
  width: 16px;
  height: 16px;
  color: #6642ba;
}
.chart {
  padding: 20px 24px;
  margin-bottom: 20px;
}
.chart > .inv-bar b,
.chart small {
  overflow-wrap: anywhere;
}
.canvas {
  position: relative;
  height: clamp(245px, 27vw, 350px);
  margin: 14px 0;
}
.tile {
  position: absolute;
  border-radius: 7px;
  overflow: hidden;
}
.tile .ask-icon {
  position: absolute;
  right: 5px;
  top: 5px;
  background: #ffffffec;
  min-height: 26px;
  width: 26px;
  padding: 4px;
}
.canvas .tile-open {
  background: transparent;
  width: 100%;
  height: 100%;
  min-height: 0;
  gap: 4px;
  overflow: hidden;
  flex-direction: column;
  align-items: flex-start;
  padding: 0;
  color: white;
  border: 2px solid white;
  border-radius: 7px;
  line-height: 1.35;
}
.canvas button:hover,
.canvas button:focus-visible {
  outline: 3px solid #291955;
  outline-offset: -4px;
}
.canvas b,
.canvas span {
  padding: 0 34px 0 12px;
  color: white;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  max-width: 100%;
}
.canvas b {
  padding-top: 10px;
}
@media (max-width: 850px) {
  .measures {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px;
  }
}
</style>
