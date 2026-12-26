# 本机 Token 用量

在工作总览选「Token 用量」。用「选择或更新文件」一次性导入本机 Codex JSONL。更新时重新选择文件。校验已读前缀并解析新增事件，轮转、改写或重建会重新解析。超过 4 MiB 的单行跳过并提示。缓存保存在当前 Windows 用户的控制库，包含摘要、增量进度和归类，使用 DPAPI 保护。移除不会删除原文件。

## 跟踪一个正在写入的文件

点「开始跟踪」并选择这次允许持续读取的 JSONL。已有记录只作起点。点「新增」查看起点之后的响应，点「明确失败」筛选带失败记录的响应，按轮次去重计数。「已标测试相关」只加总已有测试标签的新增响应，展开明细可修正分类。没有标签时显示尚未识别。失败记录不能证明在重复同一问题。

服务约每两秒核对一次文件身份和大小、修改时间。空闲时不读取正文，变化时校验已读前缀，正常追加只解析新事件。前台页面另每两秒检查服务状态。上次检查、数据更新和最后事件可能不同。工具活动可能先于原生计量，未计量和实际零分开。没有新事件不能说明执行卡住。

关窗后继续，停止跟踪不会停止 Codex。暂停应用、服务重启、退出、移除记录或来源断开后需重新选择文件。跟踪期间先停止再切换来源、手动导入、重建或用模型分析。路径和跟踪权限不写入统计库。

每个响应的总量为输入加输出，非缓存口径为输入减缓存再加输出。推理包含在输出内。遇到无法确定的值保留未知，已记录的部分与完整总量有别。没有可靠标识的 Hook、等待时间及其他工具不补造 Token。问题和活动各按响应分组，未归类参与对账。手动修正只对同一份可核对的响应保留。模型只看匿名数字和工具类别，不知道问题原文，问题分组和重试建议仅供复核。

## 本地标准输入

以 `--local-service` 运行已授权的桌面端。先发一行 `{"action":"start"}`，获取当次 epoch。下例的 123 替换为实际值，每条请求一行。只在本机使用，不要把记录发到 Hub。

```json
{"action":"token_meter","epoch":123,"request":{"action":"list"}}
{"action":"token_meter","epoch":123,"request":{"action":"import","selected":true,"path":"D:\\example\\chosen.jsonl"}}
{"action":"token_meter","epoch":123,"request":{"action":"read"}}
```

- 只有用户选定文件才能设置 selected。rebuild 同 import。read 可指定 session，省略时读取最近一次保存。结果在 workspace 中，session 是本地摘要，version 是乐观锁。
- 持续读取须用户明确选定并同意。保持标准输入连接，使用下列请求。用 track_start 返回的 tracking.grant 替换 7，旧编号不能停止新一轮跟踪。track_status 只查询进程内状态，不触发文件读取。version 变化后用 read 和 session 获取最新明细。from 为起点之前的响应数，bytesRead 为累计逻辑读取字节（含前缀校验）。跟踪中断后状态为 disconnected，保留上次已保存的记录。

```json
{"action":"token_meter","epoch":123,"request":{"action":"track_start","selected":true,"path":"D:\\example\\chosen.jsonl"}}
{"action":"token_meter","epoch":123,"request":{"action":"track_status"}}
{"action":"token_meter","epoch":123,"request":{"action":"track_stop","grant":7}}
```

- correct 传 session、version、响应 id、issue（1 至 48 字）和 category（开发、修复、测试、环境、协作、重试、未归类）。forget 传 session、version。冲突后重读，避免覆盖他人修正。
- 先展示 read 返回的 preview，用户选择模型并同意后才能调用 analyze。传 session、version、previewConfirmed 为 true、model 和 endpoint。支持 ollama 的 11434，compatible 的 1234、8080 或 11434，固定 127.0.0.1，无云端回退。取消可在桌面发起，已发出的请求可能等到本段结束才返回。标准输入串行处理，不能用同一条阻塞管道抢占分析。
- 拒绝或过期后核对当前会话和启动代次。分析失败、取消或服务断开时重读，未完整通过校验的结果不会覆盖原统计。

## 从 AI 会话查看用量

在同一台电脑导入对应会话后，返回「AI 会话」刷新，按需点「核对 Hub 会话」。仅对当前设备和项目已授权的受托执行，使用执行记录中的原生会话引用比对本地摘要。缺少活动流时可依据同项目的已授权会话历史与原委托显示记录，历史存在本身不表示正在工作。原文、计量和手动问题名不会传给 Hub。

选择「查看问题与轮次」进入已导入记录。多个执行共用同一原生会话时，只在 Token 用量页查看整份记录，避免把同一消耗分给多张票。独立启动且没有受托执行绑定的记录仍可单独导入。删除本机统计后刷新，活动保留，用量回到不可用。
