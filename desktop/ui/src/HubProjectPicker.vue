<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { FolderKanban } from "@lucide/vue";
import {
  problems,
  sameRoute,
  selection,
  type HubSelection,
  type Catalog,
} from "./hubProjects";
const props = withDefaults(
  defineProps<{
    enabled: boolean;
    autoload?: boolean;
    currentAccess?: "ready" | "pending" | "legacy" | "unverified";
  }>(),
  { autoload: true },
);
const emit = defineEmits<{ selected: [HubSelection | null]; refresh: [] }>();
const view = ref<Catalog>({
  revision: 0,
  projects: [],
  selected: null,
  folder: null,
});
const busy = ref(false),
  message = ref(""),
  failed = ref(false),
  retry = ref(false);
const dialog = ref<HTMLDialogElement>(),
  binding = ref(false),
  index = ref(-1);
const rows = computed(() => view.value.projects);
const current = computed(() =>
  rows.value.findIndex((p) => sameRoute(p, view.value.selected)),
);
const pending = computed(
  () =>
    (!props.currentAccess || props.currentAccess === "pending") &&
    current.value >= 0 &&
    rows.value[current.value].access_pending &&
    rows.value[current.value].business_access,
);
const folder = computed(() => view.value.folder);
const chosen = computed(() =>
  props.currentAccess === "unverified" && index.value === current.value
    ? undefined
    : rows.value[index.value],
);
const bound = computed(() => folder.value?.binding);
const same = computed(
  () =>
    !!bound.value &&
    bound.value.origin === chosen.value?.origin &&
    bound.value.project_id === chosen.value?.project_id,
);
const details = computed(() => {
  if (!props.enabled) return "暂不能核对项目，目录绑定保留。";
  if (failed.value) return message.value;
  if (props.currentAccess === "unverified" && view.value.selected)
    return "当前项目访问待核实，目录绑定保留。";
  if (current.value >= 0 && props.currentAccess === "pending" && !pending.value)
    return "项目待同步，请刷新列表后核对。";
  if (
    current.value >= 0 &&
    props.currentAccess === "ready" &&
    rows.value[current.value].access_pending
  )
    return "同步状态已变化，请刷新列表。";
  if (message.value) return message.value;
  if (busy.value) return "正在核对项目…";
  if (view.value.selected && current.value < 0)
    return "原项目暂不可用，请刷新列表或选择其他项目。";
  if (pending.value) return "已授权 · 项目待同步";
  if (current.value >= 0 && !rows.value[current.value].business_access)
    return "旧版授权 · 仅原范围内的项目可用。";
  if (!view.value.selected) return "选择工作目标不会修改目录绑定。";
  return "当前项目 · " + rows.value.length + " 个可用项目";
});
let generation = 0;
async function request(
  kind: "list" | "select" | "folder" | "sync" | "bind",
  unlink = false,
) {
  if (busy.value || !props.enabled) return false;
  const seq = ++generation;
  const args =
    kind === "list" || kind === "folder"
      ? { kind }
      : {
          kind,
          revision: view.value.revision,
          index: kind === "sync" ? current.value : index.value,
          ...(kind === "bind" ? { unlink } : {}),
        };
  busy.value = true;
  message.value = "";
  failed.value = false;
  try {
    const result = await invoke<Catalog>("hub_projects", { request: args });
    if (seq !== generation) return false;
    view.value = result;
    if (kind === "list" || kind === "sync") index.value = current.value;
    if (kind === "sync")
      message.value = "同步完成。请选择要使用的项目，原目录绑定未变。";
    if (kind === "bind")
      message.value = unlink
        ? "已解除本机目录绑定，Hub 授权保留。"
        : "已确认本机目录绑定。";
    if (
      kind === "select" &&
      !rows.value[current.value]?.access_pending &&
      rows.value[current.value]?.business_access
    )
      message.value = "已切换工作目标，目录绑定未变。";
    retry.value =
      kind !== "sync" && kind !== "select" && retry.value && pending.value;
    emit("selected", selection(result));
    return true;
  } catch (error) {
    if (seq !== generation || error === "cancelled") return false;
    const code = typeof error === "string" ? error : "unavailable";
    failed.value = true;
    message.value = problems[code] || problems.unavailable;
    if (kind === "sync") {
      retry.value = true;
      message.value = "同步未完成。" + message.value;
    }
    if (kind === "list" || kind === "sync" || kind === "select")
      emit("refresh");
    if (kind === "list") view.value.projects = [];
    if (
      kind === "bind" &&
      ["unconfirmed", "changed", "directory"].includes(code)
    ) {
      view.value.folder = null;
      emit("selected", selection(view.value));
    }
    return false;
  } finally {
    if (seq === generation) busy.value = false;
  }
}
async function refresh() {
  return request("list");
}
function show(manage: boolean) {
  if (!props.enabled || busy.value) return;
  index.value = current.value;
  binding.value = manage;
  dialog.value?.showModal();
  if (!rows.value.length) void refresh();
}
function open() {
  show(true);
}
async function apply(unlink = false) {
  if (!chosen.value || (binding.value && !folder.value)) return;
  if (await request(binding.value ? "bind" : "select", unlink))
    dialog.value?.close();
}
function returned() {
  if (props.autoload && props.enabled && !dialog.value?.open && !busy.value)
    void refresh();
}
watch(
  () => props.enabled,
  (enabled) => {
    generation++;
    busy.value = false;
    if (!enabled) {
      dialog.value?.close();
      view.value.projects = [];
    } else if (props.autoload) void refresh();
  },
);
onMounted(() => {
  window.addEventListener("focus", returned);
  window.addEventListener("online", returned);
  returned();
});
onBeforeUnmount(() => {
  generation++;
  window.removeEventListener("focus", returned);
  window.removeEventListener("online", returned);
});
defineExpose({ open, refresh, busy, failed });
</script>
<template>
  <div class="wu-row project-picker">
    <FolderKanban aria-hidden="true" />
    <div class="wu-grow">
      <b>{{ view.selected?.name || "Hub 项目" }}</b>
      <p :class="{ 'wu-warn': failed }" role="status">{{ details }}</p>
    </div>
    <div class="project-actions">
      <button
        v-if="pending"
        class="primary"
        :disabled="busy || !enabled"
        @click="request('sync')"
      >
        {{ retry ? "重试同步" : "同步项目" }}
      </button>
      <button
        :class="pending ? 'outline' : 'primary'"
        :disabled="busy || !enabled"
        @click="show(false)"
      >
        选择项目
      </button>
    </div>
    <dialog
      ref="dialog"
      class="wu-dialog"
      aria-labelledby="hub-pick-title"
      @keydown.esc.stop
      @cancel="busy && $event.preventDefault()"
    >
      <h2 id="hub-pick-title">
        {{ binding ? "管理本机目录绑定" : "选择项目" }}
      </h2>
      <p>
        {{
          binding
            ? "选择要在此目录中使用的 Hub 项目。只更新本机绑定，Hub 仓库配置保持不变。"
            : "选择当前工作目标。切换项目不会改变本机目录或工作区授权。"
        }}
      </p>
      <div v-if="binding" class="folder">
        <b>{{ folder?.path || "尚未选择目录" }}</b>
        <p v-if="folder">
          {{
            bound
              ? "已绑定 · " +
                (rows.find(
                  (p) =>
                    p.origin === bound?.origin &&
                    p.project_id === bound?.project_id,
                )?.name || bound.project_id)
              : "此目录尚未绑定"
          }}
        </p>
        <button class="outline" :disabled="busy" @click="request('folder')">
          {{ folder ? "更换目录" : "选择本机目录" }}
        </button>
      </div>
      <fieldset v-if="rows.length" :disabled="busy">
        <legend>可用项目</legend>
        <label v-for="(row, i) in rows" :key="row.device_id + row.project_id">
          <input
            v-model="index"
            type="radio"
            :disabled="currentAccess === 'unverified' && i === current"
            name="project"
            :value="i"
            @keydown.enter.prevent.stop="!binding && apply()"
          />
          <span
            ><b>{{ row.name || row.project_id }}</b
            >{{ i === current ? " · 当前" : ""
            }}{{
              !row.business_access
                ? " · 旧版授权"
                : row.access_pending
                  ? " · 待同步"
                  : ""
            }}
            <small
              >{{ row.origin }} · 项目 {{ row.project_id.slice(0, 8) }} · 设备
              {{ row.device_id.slice(-6) }}</small
            ></span
          >
        </label>
      </fieldset>
      <p
        role="status"
        v-if="busy || message || !rows.length"
        :class="{ 'wu-warn': failed }"
      >
        {{ busy ? "正在核对…" : details }}
      </p>
      <div class="wu-actions">
        <button class="wu-link" :disabled="busy" @click="refresh">
          刷新列表
        </button>
        <button
          v-if="!binding"
          class="wu-link"
          :disabled="busy"
          @click="binding = true"
        >
          管理绑定
        </button>
        <button
          class="outline"
          autofocus
          :disabled="busy"
          @click="dialog?.close()"
        >
          取消
        </button>
        <button
          v-if="binding && same"
          class="outline"
          :disabled="busy"
          @click="apply(true)"
        >
          解除绑定
        </button>
        <button
          v-else
          class="primary"
          :disabled="busy || !chosen || (binding && !folder)"
          @click="apply(false)"
        >
          {{ binding ? (bound ? "确认改绑" : "绑定此目录") : "使用此项目" }}
        </button>
      </div>
    </dialog>
  </div>
</template>
<style scoped>
.project-picker {
  flex-wrap: wrap;
}
.project-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.project-picker :is(b, p, small) {
  overflow-wrap: anywhere;
}
dialog h2 {
  margin: 0 0 8px;
  font-size: 21px;
}
dialog p {
  margin: 6px 0 14px;
}
fieldset {
  border: 0;
  min-width: 0;
  margin: 16px 0 0;
  padding: 0;
  max-height: 36vh;
  overflow: auto;
}
legend {
  font-size: 14px;
  color: var(--wu-muted);
}
.project-picker dialog fieldset label {
  display: grid;
  grid-template-columns: 18px minmax(0, 1fr);
  width: 100%;
  margin: 0;
  text-align: left;
  gap: 12px;
  align-items: center;
  cursor: pointer;
  padding: 12px 4px;
}
label + label {
  border-top: 1px solid var(--wu-divider);
}
label:has(:checked) {
  color: var(--wu-accent);
}
.project-picker dialog fieldset label span,
.project-picker dialog fieldset label small {
  min-width: 0;
  max-width: none;
  width: 100%;
  overflow-wrap: anywhere;
  white-space: normal;
}
.project-picker dialog fieldset label small {
  display: block;
  color: var(--wu-muted);
  padding: 0;
}
.project-picker input[type="radio"] {
  width: 17px;
  height: 17px;
  flex: none;
  accent-color: var(--wu-accent);
}
.folder {
  background: #f7f6fa;
  padding: 14px;
  border-radius: 10px;
}
.folder button {
  margin-top: 8px;
}
.wu-actions {
  justify-content: flex-end;
}
</style>
