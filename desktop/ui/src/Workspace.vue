<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref } from "vue";
import Worktrees from "./Worktrees.vue";
import WorkspaceOverview from "./WorkspaceOverview.vue";

const overview = ref(new URLSearchParams(location.search).has("overview"));
const manager = ref<InstanceType<typeof Worktrees>>();
const opened = ref(!overview.value);
const visited = ref(overview.value);
async function manage(path = "") {
  opened.value = true;
  overview.value = false;
  await nextTick();
  if (path) await manager.value?.reveal(path);
}
function showOverview() {
  if (!overview.value && manager.value && !manager.value.canLeave()) return;
  visited.value = true;
  overview.value = true;
}
async function showPending() {
  await manage();
  await manager.value?.revealPending();
}
const showManage = () => void manage();
onMounted(() => {
  window.addEventListener("wumode-overview", showOverview);
  window.addEventListener("wumode-pending", showPending);
  window.addEventListener("wumode-manage", showManage);
});
onUnmounted(() => {
  window.removeEventListener("wumode-overview", showOverview);
  window.removeEventListener("wumode-pending", showPending);
  window.removeEventListener("wumode-manage", showManage);
});
</script>
<template>
  <WorkspaceOverview
    v-if="visited"
    v-show="overview"
    :active="overview"
    @manage="manage"
  />
  <Worktrees
    v-if="opened"
    ref="manager"
    v-show="!overview"
    @overview="showOverview"
  />
</template>
