<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useInventory } from "./inventory";
const store = useInventory();
const pending = ref(false);
const notice = ref("");
const request = ref("");
const plan = computed(() => store.state.schedule);
const event = computed(() => store.state.binding_event);
const label = {
  confirmed: "上次核对时 Hub 已确认绑定",
  unconfirmed: "上次未能确认绑定，可能离线或授权已变化",
  revoked: "Hub 已确认撤销本次绑定",
};
async function probe() {
  const target = plan.value;
  if (
    !target?.origin ||
    !target.paired_locally ||
    store.state.paused ||
    store.state.pairing ||
    pending.value
  )
    return;
  pending.value = true;
  notice.value = "";
  request.value = target.request;
  try {
    if (!(await invoke<boolean>("probe_local", { request: target.request })))
      notice.value = "未执行核对。";
  } catch {
    notice.value = "未确认，未重新申请授权。";
  } finally {
    await store.refresh();
    pending.value = false;
  }
}
</script>
<template>
  <div v-if="plan || event" data-binding>
    <p v-if="store.state.paused">{{ tr('已暂停新任务，暂不核对 Hub。') }}</p>
    <p v-if="event">
      {{ displayMessage(label[event.state]) }} ·
      {{ new Date(event.at * 1000).toLocaleString(language()) }}
    </p>
    <p v-else-if="plan?.paired_locally">{{ tr('仅已核对本机配对，Hub 状态未知。') }}</p>
    <p v-else>{{ tr('尚未核对本次 Hub 绑定。') }}</p>
    <button
      class="outline"
      v-if="plan?.origin && plan.paired_locally"
      data-probe
      :disabled="pending || store.state.paused || store.state.pairing"
      @click="probe"
    >{{ tr(' 只读核对 Hub 绑定 ') }}</button>
    <p role="status" v-if="plan?.request === request && (notice || pending)">
      {{ pending ? tr('等待确认或核对…') : displayMessage(notice) }}
    </p>
  </div>
</template>
