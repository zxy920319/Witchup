<script setup lang="ts">
import { invoke } from "@tauri-apps/api/core";
import { ref } from "vue";
type Broker = {
  address: string;
  topic: string;
  username: string;
  password: string;
};
const empty = (): Broker => ({
  address: "",
  topic: "rp4/hosts/rp4/state",
  username: "",
  password: "",
});
const form = ref(empty()),
  saved = ref(false),
  busy = ref(false),
  note = ref(""),
  enabled = ref(false);
async function manage(action: "read" | "save" | "forget") {
  if (busy.value) return;
  busy.value = true;
  note.value = "";
  try {
    const result = await invoke<Broker | null>("monitor_broker", {
      action,
      config: action === "save" ? form.value : null,
    });
    if (action === "read" && result) {
      form.value = result;
      saved.value = true;
    }
    if (action === "save") {
      saved.value = true;
      form.value.password = "";
    }
    if (action === "forget") {
      saved.value = false;
      form.value = empty();
      note.value = "已移除保存的连接。";
    }
  } catch {
    note.value =
      action === "save"
        ? "无法保存，请核对地址、主题和登录信息。"
        : "无法读取或移除已保存的连接，请重试。";
  } finally {
    busy.value = false;
  }
}
function toggle() {
  if (enabled.value && !saved.value && !form.value.address) void manage("read");
  if (!enabled.value) form.value.password = "";
}
function config() {
  if (!enabled.value) return null;
  if (
    busy.value ||
    !/^mqtts?:\/\/[^\s/@?#]+\/?$/.test(form.value.address) ||
    !form.value.topic.endsWith("/state") ||
    /[+#]/.test(form.value.topic) ||
    (!form.value.username && form.value.password)
  )
    throw new Error();
  return { broker: { ...form.value }, saved: saved.value };
}
defineExpose({ config });
</script>
<template>
  <div class="setup">
    <label
      ><input
        type="checkbox"
        data-host
        v-model="enabled"
        @change="toggle"
        :disabled="busy"
      />连接 Hub 服务器或树莓派 4（MQTT，可选）</label
    >
    <template v-if="enabled">
      <p>
        请使用只读账号。示例主题适用于 Smart Home 的 RP4
        采集器，请核对它是否对应 Hub 所在主机。
      </p>
      <div class="fields">
        <label
          >代理地址<input
            v-model.trim="form.address"
            placeholder="mqtts://broker.example.org:8883"
            :disabled="busy || saved"
        /></label>
        <label
          >状态主题<input v-model.trim="form.topic" :disabled="busy || saved"
        /></label>
        <label
          >用户名<input
            autocomplete="off"
            v-model="form.username"
            :disabled="busy || saved"
        /></label>
        <label
          >密码<input
            type="password"
            autocomplete="new-password"
            v-model="form.password"
            :placeholder="saved ? '已保存在 Windows 本机' : ''"
            :disabled="busy || saved"
        /></label>
      </div>
      <p v-if="form.address.startsWith('mqtt://')" class="caution">
        MQTT 明文会传输账号和密码，仅在可信私网或加密隧道内使用。
      </p>
      <p v-else>推荐 mqtts:// 使用 TLS。已有私网代理可填写 mqtt:// 和端口。</p>
      <button
        type="button"
        class="outline"
        :disabled="busy"
        @click="manage(saved ? 'forget' : 'save')"
      >
        {{ saved ? "移除已保存的连接" : "加密保存到本机（可选）" }}
      </button>
      <p v-if="note" role="status">{{ note }}</p>
    </template>
  </div>
</template>
<style scoped>
.setup {
  width: min(100%, 640px);
  text-align: left;
}
.fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(240px, 100%), 1fr));
  gap: 12px;
}
.fields label {
  display: grid;
  gap: 4px;
  min-width: 0;
}
.fields input {
  width: 100%;
  padding: 8px;
  border: 1px solid #c8c0d7;
  border-radius: 6px;
  color: inherit;
}
p {
  font-size: 13px;
  color: #625b72;
}
.caution {
  color: #884109;
}
</style>
