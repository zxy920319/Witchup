<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { computed, nextTick, ref, watch } from "vue";
import { ArrowUpRight, GitPullRequest, ShieldAlert } from "@lucide/vue";

interface Pull {
  ref: string;
  repo: string;
  number: number;
  title: string;
  author: string;
  mine: boolean;
  requested: boolean;
  draft: boolean;
  bot: boolean;
  security: boolean;
  checks?: string;
  mergeable?: string;
  mergeState?: string;
  review?: string;
  url: string;
  time: number;
  head?: string;
  headRepo?: string;
  headBranch?: string;
}
const props = defineProps<{
  data: {
    scope: string;
    login: string;
    repoCount: number;
    shared?: boolean;
    partial: boolean;
    items: Pull[];
  };
  project: string;
  focusRef: string;
  related: {
    trees?: {
      items?: { id: string; github?: string; head?: string; branch?: string }[];
    };
    sessions?: {
      items?: {
        ref: string;
        prUrl?: string;
        request?: string;
        head?: string;
        key?: string;
        agent?: string;
      }[];
    };
  };
}>();
const emit = defineEmits<{
  open: [url: string];
  task: [request: string];
  jump: [source: "trees" | "sessions", id: string];
}>();
const repo = ref("");
const filter = ref("全部");
const size = 6;
const limit = ref(size);
const checks: Record<string, string> = {
  SUCCESS: "检查通过",
  FAILURE: "检查失败",
  ERROR: "检查出错",
  EXPECTED: "等待检查",
  PENDING: "检查中",
};
const reviews: Record<string, string> = {
  APPROVED: "已批准",
  REVIEW_REQUIRED: "需评审",
  CHANGES_REQUESTED: "要求修改",
};
const merge: Record<string, string> = {
  CLEAN: "满足合并条件",
  BLOCKED: "合并受阻",
  BEHIND: "需同步基线",
  DIRTY: "无法直接合并",
  UNSTABLE: "检查未全部通过",
  DRAFT: "待转为正式 PR",
  HAS_HOOKS: "合并需运行 Hook",
};
const failed = (p: Pull) => p.checks === "FAILURE" || p.checks === "ERROR";
const filters: Record<string, (p: Pull) => boolean> = {
  全部: () => true,
  待我评审: (p) => p.requested,
  我创建的: (p) => p.mine,
  检查异常: failed,
  有冲突: (p) => p.mergeable === "CONFLICTING",
  草稿: (p) => p.draft,
  机器人: (p) => p.bot,
  安全相关: (p) => p.security,
};
const all = computed(() =>
  props.data.items.filter((p) => !props.project || p.repo === props.project),
);
const repos = computed(() => [...new Set(all.value.map((p) => p.repo))].sort());
const base = computed(() =>
  all.value.filter((p) => !repo.value || repo.value === p.repo),
);
const counts = computed(() =>
  Object.entries(filters).map(([label, fn]) => ({
    label,
    count: base.value.filter(fn).length,
  })),
);
const folded = (p: Pull) =>
  p.bot &&
  !p.security &&
  !p.requested &&
  !failed(p) &&
  p.mergeable !== "CONFLICTING";
const collapsed = computed(() => base.value.filter(folded).length);
const rows = computed(() =>
  base.value.filter(
    (p) => filters[filter.value](p) && (filter.value !== "全部" || !folded(p)),
  ),
);
const focused = ref("");
const view = ref<HTMLElement>();
function select(label: string) {
  filter.value = label;
  focused.value = "";
  limit.value = size;
}
watch([() => props.project, () => props.data.scope], () => {
  repo.value = "";
  select("全部");
});
watch(repos, (values) => {
  if (!values.includes(repo.value)) repo.value = "";
});
watch(
  [() => props.focusRef, () => props.data],
  async () => {
    const item = all.value.find((p) => p.ref === props.focusRef);
    if (!item) {
      focused.value = "";
      return;
    }
    repo.value = item.repo;
    select(folded(item) ? "机器人" : "全部");
    focused.value = item.ref;
    await nextTick();
    view.value?.querySelector<HTMLButtonElement>(".pointed .pr-title")?.focus();
  },
  { immediate: true },
);
const page = computed(() => {
  const list = rows.value;
  const target = list.find((p) => p.ref === focused.value);
  return (target ? [target, ...list.filter((p) => p !== target)] : list).slice(
    0,
    limit.value,
  );
});
function trees(p: Pull) {
  return props.related?.trees?.items?.filter(
    (t) =>
      p.head &&
      t.head === p.head &&
      p.headRepo &&
      t.github?.toLowerCase() === p.headRepo.toLowerCase() &&
      p.headBranch &&
      t.branch === p.headBranch,
  );
}
function sessions(p: Pull) {
  return props.related?.sessions?.items?.filter(
    (s) => p.head && s.head === p.head && s.prUrl === p.url,
  );
}
</script>
<template>
  <div class="pr-view" ref="view">
    <div class="pr-scope">
      <span
        ><b>@{{ data.login }}</b> · {{ data.repoCount }}{{ tr(' 个') }}{{ data.shared ? tr('自有及协作') : tr('自有') }}{{ tr('仓库及跨仓发起、待评审项') }}</span
      >
      <select
        v-if="!project && repos.length"
        :aria-label="tr('按仓库筛选 PR')"
        v-model="repo"
        @change="select('全部')"
      >
        <option value="">{{ tr('所有仓库') }}</option>
        <option v-for="name in repos" :key="name" :value="name">
          {{ name }}
        </option>
      </select>
    </div>
    <div v-if="data.partial" role="status" class="pr-warn">{{ tr(' 仅载入 {0} 条，部分仓库或分页未能核实，请稍后刷新。 ', data.items.length) }}</div>
    <div class="pr-filters" :aria-label="tr('PR 分类')">
      <button
        v-for="f in counts"
        :key="f.label"
        :aria-pressed="filter === f.label"
        @click="select(f.label)"
      >
        <ShieldAlert v-if="f.label === '安全相关' && f.count" />
        {{ displayMessage(f.label) }} {{ f.count }}
      </button>
    </div>
    <div
      v-for="p in page"
      :key="p.ref"
      class="pr-item"
      :class="{ pointed: p.ref === focused }"
    >
      <div class="pr-line">
        <span>{{ p.repo }} #{{ p.number }}</span>
        <span v-if="p.author">@{{ p.author }}</span>
        <span v-if="p.draft">{{ tr('草稿') }}</span>
        <span v-if="p.bot">{{ tr('机器人') }}</span>
        <strong
          v-if="p.security"
          class="pr-warn"
          :title="tr('来自标题或标签的安全提示，请在 GitHub 核实')"
          >{{ tr('安全相关') }}</strong
        >
        <strong v-if="p.requested">{{ tr('待我评审') }}</strong>
        <time>{{ new Date(p.time * 1000).toLocaleDateString() }}</time>
      </div>
      <button
        class="pr-title"
        @click="emit('open', p.url)"
        :title="tr('在 GitHub 打开 {0} #{1}', p.repo, p.number)"
      >
        <GitPullRequest /><span>{{ p.title }}</span
        ><ArrowUpRight />
      </button>
      <div class="pr-line">
        <span :class="{ 'pr-warn': failed(p) }">{{ displayMessage(checks[p.checks || ""]) || tr('检查未知') }}</span>
        <span>{{ reviews[p.review || ""] || tr('评审结论未知') }}</span>
        <span :class="{ 'pr-warn': p.mergeable === 'CONFLICTING' }">
          {{ p.mergeable === "CONFLICTING" ? tr('有合并冲突') : p.mergeable === "MERGEABLE" ? tr('无合并冲突') : tr('冲突状态未知') }}
        </span>
        <span>{{ merge[p.mergeState || ""] || tr('合并条件未知') }}</span>
        <button
          v-for="tree in trees(p)"
          :key="tree.id"
          @click="emit('jump', 'trees', tree.id)"
        >{{ tr(' 工作树 ') }}</button>
        <button
          v-for="s in sessions(p)"
          :key="s.ref"
          @click="emit('jump', 'sessions', s.ref)"
        >
          {{ tr('{0} 会话 ', s.key || s.agent) }}</button>
        <template v-for="s in sessions(p)" :key="'delivery-' + s.ref">
          <button v-if="s.request" @click="emit('task', s.request)">
            {{ tr('{0} 执行与交付记录 ', s.key || s.agent) }}</button>
        </template>
      </div>
    </div>
    <div
      v-if="!rows.length && !(filter === '全部' && collapsed)"
      class="pr-empty"
    >
      {{ data.partial ? tr('已载入记录中没有匹配项') : tr('当前范围没有匹配的开放 PR') }}
    </div>
    <div class="pr-more">
      <button v-if="page.length < rows.length" @click="limit += size">{{ tr(' 加载更多 · 还有 {0} 条 ', rows.length - page.length) }}</button>
      <button v-if="filter === '全部' && collapsed" @click="select('机器人')">{{ tr(' 已折叠 {0} 条常规机器人更新 · 查看 ', collapsed) }}</button>
    </div>
  </div>
</template>
<style scoped>
.pr-view {
  font-size: 13px;
  color: var(--wu-muted);
  overflow-wrap: anywhere;
  min-width: 0;
}
.pr-scope,
.pr-line,
.pr-filters,
.pr-more {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 5px 10px;
}
.pr-scope {
  justify-content: space-between;
}
.pr-scope select {
  font: inherit;
  border: 1px solid var(--wu-divider);
  border-radius: 7px;
  color: var(--wu-ink);
  padding: 4px 6px;
  background: white;
  max-width: 100%;
}
.pr-filters {
  gap: 4px;
  padding: 10px 0;
}
.pr-view button {
  font-size: 13px;
  padding: 4px 7px;
  color: var(--wu-accent);
  gap: 4px;
  border-radius: 7px;
  max-width: 100%;
  text-align: left;
}
.pr-view button[aria-pressed="false"] {
  color: var(--wu-muted);
}
.pr-view button[aria-pressed="true"] {
  background: #eee7fb;
}
.pr-item {
  border-top: 1px solid var(--wu-divider);
  padding: 10px 0;
}
.pr-item.pointed {
  border-left: 3px solid var(--wu-accent);
  padding-left: 8px;
  background: #faf8ff;
}
.pr-item .pr-title {
  font-size: 14px;
  color: var(--wu-ink);
  margin: 4px 0;
  gap: 6px;
  padding-left: 0;
}
.pr-title span {
  min-width: 0;
}
.pr-line {
  font-size: 12px;
}
.pr-line time {
  margin-left: auto;
}
.pr-view svg {
  width: 15px;
  height: 15px;
}
.pr-line strong {
  color: var(--wu-accent);
}
.pr-view .pr-warn {
  color: #9e4512;
}
.pr-more {
  justify-content: space-between;
}
.pr-empty {
  padding: 8px 0;
}
</style>
