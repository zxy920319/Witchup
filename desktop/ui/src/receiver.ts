export const receiverFailures = {
  RPC_PIN_MISSING: "此安装包缺少任务协议配置，请更新 WuMode。",
  CLIENT_NOT_FOUND: "未找到任务 Client，请安装已批准的 Client。",
  CLIENT_HASH_MISMATCH: "Client 与 WuMode 版本不匹配，请安装兼容的组件。",
  CLIENT_SIGNATURE_INVALID: "Client 签名未通过验证，请从可信来源重新安装。",
  CLIENT_CHECK_FAILED: "无法核验 Client，请检查文件访问权限和安装路径。",
  client: "任务 Client 未通过启动检查，请在高级设置中检查组件。",
};

export function receiverMessage(code?: string) {
  return code && Object.hasOwn(receiverFailures, code)
    ? receiverFailures[code as keyof typeof receiverFailures]
    : "";
}

export function receptionReady(check?: string, model?: string) {
  return check === "verified" && !!model;
}
