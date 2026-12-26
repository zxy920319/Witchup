<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed, nextTick, ref, watch } from "vue";
import {
  ChevronRight,
  GitBranch,
  GitPullRequest,
  MessagesSquare,
} from "@lucide/vue";

type Tree = {
  id: string;
  repoId?: string;
  repo?: string;
  path: string;
  project: string;
  github?: string;
  branch?: string;
  head?: string;
  main?: boolean;
  error?: string;
  locked?: boolean;
  prunable?: boolean;
  active?: boolean;
  busy?: string;
  observed?: number;
  time?: number;
  title?: string;
  aliases?: string[];
  ahead?: number;
  behind?: number;
  changed?: number;
  untracked?: number;
  conflicts?: number;
  upstream?: string;
  target?: string;
  contained?: boolean;
};
const props = defineProps<{
  data: any;
  project: string;
  focusRef: string;
  related: any;
}>();
const emit = defineEmits<{
  manage: [path: string];
  jump: [source: "pulls" | "sessions", ref: string];
}>();
const expanded = ref("");
const all = ref(false);
const filter = ref("");
const list = ref<HTMLElement>();
const stamp = (s?: number) =>
  s
    ? new Date(s * 1000).toLocaleString(language(), {
        month: "numeric",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      })
    : "时间未知";
const modified = (t: Tree) =>
  (t.changed ?? 0) + (t.untracked ?? 0) + (t.conflicts ?? 0);
const attention = (t: Tree) =>
  !!(modified(t) || t.ahead || t.error || t.active || t.busy || t.prunable);
const items = computed(() => {
  const match = filter.value.trim().toLowerCase();
  return ((props.data?.items || []) as Tree[])
    .filter(
      (t) =>
        (!props.project || props.project === t.project) &&
        (!match ||
          [t.branch, t.project, t.path].some((s) =>
            s?.toLowerCase().includes(match),
          )),
    )
    .sort(
      (a, b) =>
        Number(attention(b)) - Number(attention(a)) ||
        (b.time ?? 0) - (a.time ?? 0) ||
        a.path.localeCompare(b.path),
    );
});
const visible = computed(() =>
  all.value ? items.value : items.value.slice(0, 5),
);
function sync(t: Tree) {
  if (t.ahead === undefined || t.behind === undefined)
    return t.upstream ? "跟踪记录不完整" : "无跟踪信息";
  if (t.ahead && t.behind) return "已分叉 ↑" + t.ahead + " ↓" + t.behind;
  if (t.ahead) return "领先 " + t.ahead;
  if (t.behind) return "落后 " + t.behind;
  return "与本机跟踪记录一致";
}
function links(t: Tree) {
  if (!t.github || !t.head || !t.branch || t.error) return [];
  const exact = (repo: string, head: string, branch: string) =>
    repo?.toLowerCase() === t.github!.toLowerCase() &&
    head === t.head &&
    branch === t.branch;
  const pulls = (props.related?.pulls?.items ?? [])
    .filter((p: any) => exact(p.headRepo, p.head, p.headBranch))
    .map((p: any) => ({
      source: "pulls",
      id: p.id,
      label: p.repo + " #" + p.number,
    }));
  const sessions = (props.related?.sessions?.items ?? [])
    .filter((s: any) => exact(s.project, s.head, s.branch))
    .map((s: any) => ({
      source: "sessions",
      id: s.ref,
      label: [s.agent || "关联会话", s.key, stamp(s.time)]
        .filter(Boolean)
        .join(" · "),
    }));
  return [...pulls, ...sessions];
}
watch(
  () => props.project,
  () => {
    filter.value = "";
    all.value = false;
    expanded.value = "";
  },
);
watch(
  [() => props.focusRef, () => props.data],
  async ([id]) => {
    if (!id || !props.data?.items?.some((t: Tree) => t.id === id)) return;
    all.value = true;
    filter.value = "";
    expanded.value = id;
    await nextTick();
    list.value
      ?.querySelector<HTMLButtonElement>('[aria-expanded="true"]')
      ?.focus();
  },
  { immediate: true },
);
</script>

<template>
  <div ref="list" class="tree-feed">
    <div v-if="data?.items?.length" class="tree-tools">
      <span
        >{{ tr('{0} 个检出 · {1} 个需复核', items.length, items.filter(attention).length) }}</span
      >
      <input
        v-if="data.items.length > 5"
        v-model="filter"
        type="search"
        :aria-label="tr('筛选仓库、分支或路径')"
        :placeholder="tr('仓库、分支或路径')"
      />
    </div>
    <p v-if="!items.length" class="tree-note">
      {{ data?.items?.length ? tr('没有匹配的工作树') : tr('还没有可核验的仓库。请在管理中检查常用目录和盘点结果。') }}
    </p>
    <div v-for="t in visible" :key="t.id" class="tree-entry">
      <button
        type="button"
        class="tree-toggle"
        :aria-expanded="t.id === expanded"
        @click="expanded = expanded === t.id ? '' : t.id"
      >
        <GitBranch class="tree-icon" aria-hidden="true" />
        <span class="tree-text">
          <span class="tree-title"
            ><strong>{{ t.project }}</strong
            ><span v-if="t.main">{{ tr('主仓库') }}</span></span
          >
          <span v-if="t.branch || t.head" class="tree-branch"
            >{{ t.branch || tr('游离 HEAD') }} · {{ t.head?.slice(0, 8) }}</span
          >
          <span class="tree-line" :class="{ warn: attention(t) }">
            <template v-if="t.error"
              >{{ displayMessage(t.error) }}{{ t.prunable ? tr(' · 失效登记') : "" }}</template
            >
            <template v-else>
              {{ displayMessage(sync(t)) }}<template v-if="t.changed">{{ tr(' · 修改 {0}', t.changed) }}</template
              ><template v-if="t.untracked">{{ tr(' · 未跟踪 {0}', t.untracked) }}</template
              ><template v-if="t.conflicts">{{ tr(' · 冲突 {0}', t.conflicts) }}</template>
            </template>
            <template v-if="t.busy">{{ tr(' · 进程占用') }}</template>
            <template v-else-if="t.active">{{ tr(' · 盘点时有活动') }}</template>
            <template v-if="t.locked">{{ tr(' · 已锁定') }}</template>
          </span>
          <span v-if="t.time" class="tree-last"
            >{{ tr('{0} 提交 · {1}', displayMessage(stamp(t.time)), t.title) }}</span
          >
        </span>
        <ChevronRight class="tree-chevron" aria-hidden="true" />
      </button>
      <div v-if="t.id === expanded" class="tree-detail">
        <p>{{ t.path }}</p>
        <p
          v-for="alias in t.aliases?.filter(
            (a) => a.replaceAll('/', '\\') !== t.path,
          )"
          :key="alias"
        >{{ tr(' 登记路径 · {0}', alias) }}
        </p>
        <template v-if="!t.error">
          <p v-if="data.fetchedAt">{{ tr(' Git 工作区 · {0} 核对 · {1}', displayMessage(stamp(data.fetchedAt)), modified(t) ? tr('有本地变更，发生时间未知') : tr('未检出可见变更')) }}
          </p>
          <p>{{ tr(' 跟踪分支 · {0} · {1}。远端实时状态未知。 ', t.upstream || tr('未知'), displayMessage(sync(t))) }}</p>
          <p>{{ tr(' 目标分支 · {0} · {1}', t.target || tr('未知'), t.contained === undefined ? tr('合入情况未知') : t.contained ? tr('本地目标已包含此提交') : tr('本地目标未包含此提交')) }}
          </p>
          <p>
            {{ t.busy || (t.active ? tr('盘点时有活动或占用迹象') : tr('当前占用未知')) }}<template v-if="t.observed">{{ tr(' · 盘点于 {0}', displayMessage(stamp(t.observed))) }}</template
            >
          </p>
          <p
            v-if="t.contained && (modified(t) || t.active || t.busy)"
            class="warn"
          >{{ tr(' 提交已合入，仍有本地内容或活动需复核。 ') }}</p>
        </template>
        <div class="tree-links">
          <button
            type="button"
            v-for="link in links(t)"
            :key="link.source + link.id"
            @click="emit('jump', link.source, link.id)"
          >
            <component
              :is="link.source === 'pulls' ? GitPullRequest : MessagesSquare"
              aria-hidden="true"
            />
            {{ displayMessage(link.label) }}
          </button>
          <button type="button" @click="emit('manage', t.path)">{{ tr(' 进入管理 → ') }}</button>
        </div>
      </div>
    </div>
    <button
      v-if="items.length > 5"
      type="button"
      class="tree-more"
      @click="all = !all"
    >
      {{ all ? tr('收起') : tr('展开全部 {0} 个检出', items.length) }}
    </button>
    <p v-if="items.length" class="tree-note">{{ tr(' 依据本机 Git 记录，未联网同步。仅统计可见变更。 ') }}</p>
    <p v-if="data?.outside" class="tree-note">
      {{ tr('{0} 条登记位于授权范围之外，未读取。 ', data.outside) }}</p>
  </div>
</template>

<style scoped>
.tree-feed {
  font-size: 13px;
  line-height: 1.55;
  min-width: 0;
  color: var(--wu-ink);
}
.tree-tools,
.tree-title,
.tree-links {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.tree-tools {
  justify-content: space-between;
  margin-bottom: 8px;
  color: var(--wu-muted);
}
.tree-tools input {
  width: 160px;
  max-width: 100%;
  padding: 5px 8px;
  border: 1px solid var(--wu-divider);
  border-radius: 7px;
}
.tree-entry {
  border-top: 1px solid var(--wu-divider);
}
.tree-toggle {
  text-align: left;
  width: 100%;
  align-items: flex-start;
  font-weight: 400;
  padding: 10px 4px;
  line-height: inherit;
}
.tree-text {
  min-width: 0;
  overflow-wrap: anywhere;
  flex: 1;
  display: grid;
  gap: 2px;
}
.tree-title strong {
  font-size: 14px;
}
.tree-title span,
.tree-last,
.tree-note {
  font-size: 12px;
  color: var(--wu-muted);
}
.tree-last {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.tree-icon,
.tree-chevron {
  color: var(--wu-accent);
  margin-top: 2px;
  width: 16px;
  height: 16px;
}
.tree-chevron {
  color: var(--wu-muted);
}
.tree-toggle[aria-expanded="true"] .tree-chevron {
  transform: rotate(90deg);
}
.tree-branch {
  color: var(--wu-accent);
  font-family: Consolas, monospace;
}
.tree-line,
.tree-detail {
  color: var(--wu-muted);
}
.tree-feed .warn {
  color: #92531c;
}
.tree-detail {
  padding: 8px 12px;
  border-radius: 8px;
  background: #f8f6fc;
  overflow-wrap: anywhere;
  margin-bottom: 10px;
}
.tree-detail p,
.tree-note {
  margin: 4px 0;
}
.tree-links button,
.tree-more {
  font-size: 13px;
  color: var(--wu-accent);
  gap: 4px;
  padding: 5px;
}
.tree-links button svg {
  width: 15px;
  height: 15px;
}
</style>
