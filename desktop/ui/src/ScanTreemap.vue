<script setup lang="ts">
import { ref, computed, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { HardDrive, Layers, Folder, ScanLine, CornerLeftUp } from "@lucide/vue";
const props = defineProps<{ id: number; size: (n: number | null) => string }>();
type Entry = {
  name: string;
  folder: boolean;
  bytes: number;
  files: number;
  total: number;
};
const dirs = defineModel<string[]>("dirs", { default: () => [] });
const data = ref<Entry[]>([]),
  error = ref(false),
  loading = ref(false),
  retry = ref(0);
const cache = new Map<string, Entry[]>();
let scan = props.id;
const hovered = ref<Entry>();
const total = computed(() => data.value[0]?.total ?? 0);
const percent = (e: Entry) =>
  total.value ? ((e.bytes * 100) / total.value).toFixed(1) + "%" : "—";
watch(
  [() => props.id, dirs, retry],
  (_, __, stop) => {
    let active = true;
    stop(() => {
      active = false;
    });
    loading.value = true;
    error.value = false;
    hovered.value = undefined;
    if (scan !== props.id) {
      scan = props.id;
      cache.clear();
      data.value = [];
    }
    const key = dirs.value.join("\\");
    const saved = cache.get(key);
    if (saved) {
      data.value = saved;
      loading.value = false;
      return;
    }
    invoke<Entry[]>("space_map", {
      id: props.id,
      prefix: dirs.value.join("\\"),
      offset: 0,
      modelsOnly: false,
      filter: "",
    })
      .then((rows) => {
        if (active) {
          data.value = rows ?? [];
          if (cache.size >= 64) cache.delete(cache.keys().next().value!);
          cache.set(key, data.value);
        }
      })
      .catch(() => {
        if (active) {
          error.value = true;
          data.value = [];
        }
      })
      .finally(() => {
        if (active) loading.value = false;
      });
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
  <p v-if="loading" role="status">正在汇总本层空间…</p>
  <p v-else-if="error">
    空间地图暂不可用。<button @click="retry++">重新读取</button>
  </p>
  <template v-else-if="data.length">
    <section class="measures">
      <div>
        <small><HardDrive />本次覆盖</small><b>{{ size(total) }}</b>
      </div>
      <div>
        <small><Folder />本层项目</small
        ><b>{{ data.length > 50 ? "50+" : data.length }}</b>
      </div>
      <div>
        <small><Layers />最大项目</small><b>{{ display(data[0].name) }}</b>
      </div>
      <div>
        <small><ScanLine />占当前范围</small><b>{{ percent(data[0]) }}</b>
      </div>
    </section>
  </template>
  <section class="chart" v-if="dirs.length || tiles.length">
    <div class="inv-bar">
      <b>本次扫描 {{ dirs.map(display).join(" / ") }}</b
      ><button
        class="outline"
        :disabled="!dirs.length"
        @click="dirs = dirs.slice(0, -1)"
      >
        <CornerLeftUp />返回上级
      </button>
    </div>
    <div class="canvas" v-if="tiles.length" :aria-busy="loading">
      <button
        v-for="({ entry: r, style, tiny }, i) in tiles"
        :key="i"
        :disabled="loading"
        :style="style"
        :aria-label="r.name + ' ' + size(r.bytes)"
        :title="r.name + ' · ' + size(r.bytes)"
        @focus="hovered = r"
        @mouseenter="hovered = r"
        @click="r.folder ? (dirs = [...dirs, r.name]) : (hovered = r)"
      >
        <template v-if="!tiny"
          ><b>{{ display(r.name) }}</b
          ><span>{{ size(r.bytes) }}</span></template
        >
      </button>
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
  </section>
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
.canvas button {
  position: absolute;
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
  padding: 0 12px;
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
