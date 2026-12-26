# 本机 Token 用量

在工作总览选「Token 用量」，选择一份本机 Codex JSONL。更新时重新选择文件。只校验已读前缀并解析新增事件，轮转、改写或重建会重新解析。超过 4 MiB 的单行跳过并提示。缓存保存在当前 Windows 用户的控制库，包含摘要、增量进度和归类，使用 DPAPI 保护。移除不会删除原文件。

每个响应的总量为输入加输出，非缓存口径为输入减缓存再加输出。推理包含在输出内。遇到无法确定的值保留未知，已记录的部分与完整总量有别。没有可靠标识的 Hook、等待时间及其他工具不补造 Token。问题和活动各按响应分组，未归类参与对账。手动修正只对同一份可核对的响应保留。模型只看匿名数字和工具类别，不知道问题原文，问题分组和重试建议仅供复核。

## 本地标准输入

以 `--local-service` 运行已授权的桌面端。先发一行 `{"action":"start"}`，获取当次 epoch。下例的 123 替换为实际值，每条请求一行。只在本机使用，不要把记录发到 Hub。

```json
{"action":"token_meter","epoch":123,"request":{"action":"list"}}
{"action":"token_meter","epoch":123,"request":{"action":"import","selected":true,"path":"D:\\example\\chosen.jsonl"}}
{"action":"token_meter","epoch":123,"request":{"action":"read"}}
```

- 只有用户选定文件才能设置 selected。rebuild 同 import。read 可指定 session，省略时读取最近一次保存。结果在 workspace 中，session 是本地摘要，version 是乐观锁。
- correct 传 session、version、响应 id、issue（1 至 48 字）和 category（开发、修复、测试、环境、协作、重试、未归类）。forget 传 session、version。冲突后重读，避免覆盖他人修正。
- 先展示 read 返回的 preview，用户选择模型并同意后才能调用 analyze。传 session、version、previewConfirmed 为 true、model 和 endpoint。支持 ollama 的 11434，compatible 的 1234、8080 或 11434，固定 127.0.0.1，无云端回退。取消可在桌面发起，已发出的请求可能等到本段结束才返回。标准输入串行处理，不能用同一条阻塞管道抢占分析。
- 拒绝或过期后核对当前会话和启动代次。分析失败、取消或服务断开时重读，未完整通过校验的结果不会覆盖原统计。

## 从 AI 会话查看用量

在同一台电脑导入对应会话后，返回「AI 会话」刷新，按需点「核对 Hub 会话」。仅对当前设备和项目已授权的受托执行，使用执行记录中的原生会话引用比对本地摘要。缺少活动流时可依据同项目的已授权会话历史与原委托显示记录，历史存在本身不表示正在工作。原文、计量和手动问题名不会传给 Hub。

选择「查看问题与轮次」进入已导入记录。多个执行共用同一原生会话时，只在 Token 用量页查看整份记录，避免把同一消耗分给多张票。独立启动且没有受托执行绑定的记录仍可单独导入。删除本机统计后刷新，活动保留，用量回到不可用。
