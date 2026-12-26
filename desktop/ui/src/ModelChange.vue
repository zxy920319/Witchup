<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { invoke } from "@tauri-apps/api/core";
import { onBeforeUnmount, ref, useId } from "vue";
const dialog = ref<HTMLDialogElement>();
const label = ref("");
const title = useId();
let resolve: ((accepted: boolean) => void) | undefined;
function settle(accepted: boolean) {
  const done = resolve;
  resolve = undefined;
  if (dialog.value?.open) dialog.value.close();
  done?.(accepted);
}
function confirm(scope: string) {
  if (resolve || !dialog.value) return Promise.resolve(false);
  label.value = scope;
  dialog.value.showModal();
  return new Promise<boolean>(done => { resolve = done; });
}
onBeforeUnmount(() => settle(false));
async function review(purpose: string, scope: string) {
  let timer = 0;
  try {
    const active = await Promise.race([
      invoke<boolean>("model_settings_impact", {purpose}),
      new Promise<never>((_, reject) => {timer = window.setTimeout(reject, 5000);}),
    ]);
    if (active === false) return "idle";
    if (active !== true) throw new Error();
    return (await confirm(scope)) ? "confirmed" : "cancelled";
  } finally { clearTimeout(timer); }
}
defineExpose({confirm, review});
</script>
<template>
  <dialog ref="dialog" class="model-change" :aria-labelledby="title" @cancel.prevent="settle(false)">
    <h2 :id="title">{{ tr('仍有任务在使用 AI，确定更改吗？') }}</h2>
    <p>{{ displayMessage(label) }}</p>
    <p>{{ tr('更改后，使用旧配置的分析或审核结果可能被丢弃。可以等任务结束后再改。') }}</p>
    <div>
      <button class="outline" autofocus @click="settle(false)">{{ tr('保留当前配置') }}</button>
      <button class="primary" data-confirm-change @click="settle(true)">{{ tr('继续更改') }}</button>
    </div>
  </dialog>
</template>
<style scoped>
.model-change { width:min(440px,90vw); border:0; border-radius:16px; padding:24px; color:#211934; }
.model-change::backdrop { background:#21183466; }
.model-change h2 { margin:0; font-size:18px; }
.model-change p { color:#564967; line-height:1.6; overflow-wrap:anywhere; }
.model-change div { display:flex; gap:12px; justify-content:flex-end; margin-top:22px; }
</style>
