---
version: 1
slug: "desktop-ui-src-modelsettings-vue"
primary_target: "desktop/ui/src/ModelSettings.vue"
related_targets: []
---

# 配置模型弹窗

- **Target:** `desktop/ui/src/ModelSettings.vue` inside the `AiPage.vue` dialog.
- **Scope:** 只重做“配置模型”弹窗（包括它自己的标题区、正文和操作条）。不改“我的 AI”页面、命令行工具弹窗或其他设置。
- **Mode:** Operate
- **Audience:** 正在为默认模型、本机分析或工单审核选择服务与模型的 Windows 用户。
- **Job:** 先确定配置用途，再填好服务与模型，确认保存范围后保存；需要时能重新读取或清除这份用途配置。
- **Success:** 打开弹窗几秒内能分清当前用途和保存状态，知道三个本机预设会做什么，能看懂地址与凭据边界，并在不怀疑“到底保存到哪里”的情况下完成保存。命令行托管的配置不会再展示成 HTTP 表单。
- **Constraints:** 保留全部既有 IPC 名称、修订数校验、超时、校验规则、错误降级和清除行为；不新增网络请求；不把密钥写入表单；只改该弹窗。

## Direction contract

**THESIS**  
把一次模型配置变成一张有秩序的本地连接工作台：左侧是用途与本机运行器，右侧是模型和服务；它拒绝旧界面的白纸式平铺、空白散乱和主次不明的按钮群。

**OWN-WORLD**  
WuMode 的深靛紫与品牌紫从侧栏延伸进弹窗的选中态与主操作；白色工作面、淡紫分区底、系统字体 Aptos / Segoe UI / Microsoft YaHei 与 Lucide 线性图标。窄边线、10–14px 圆角、紧凑的 4/8px 节奏；视觉记忆点是“左侧本地运行器台阶 + 右侧模型连接字段”的不对称工作台。

**STORY**  
用户先看到这次只改哪个用途和当前保存版本，再选一个本机运行器或直接填写模型与服务地址，确认地址和凭据边界，最后保存。需要清除时，操作被明确隔开到操作条右侧；命令行托管时，界面如实说明并把人送回“管理本机工具”。

**FIRST VIEWPORT**  
在 1140×760 的桌面窗口里，约 740px 宽的弹窗居中：简洁的标题区；上方一条范围说明；正文两栏（左 200px 的淡紫“用途 / 本机运行器”，右 1fr 的“模型与连接”）；底部固定操作条，左侧保存主按钮，旁边重新读取，最右是较弱的清除操作。

**FORM**  
Established Operate surface; the user fixed the scope to this one dialog. Concept-seed is skipped under new-work's narrow local-extension allowance. seed: none (not rolled).

**FINISH**  
"unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance"
