# 快速追问

[English](followup.md)

长连接宿主可为每个工程师、项目单独启动一个 `harness followup stream` 进程。每行发送一个本地请求，另支持 `hint`（host、session、task、text）。逐行读取 ok 与 result 或 error，关闭输入退出。切换身份或项目须重启进程。

在已初始化的项目中调用 `harness followup request`。每次从标准输入读取一个 JSON 对象。以下每行分别调用一次。只记录允许本地保存的非敏感事实，受限内容留在来源系统。

```json
{"op":"record","env":"uat","id":"latency","version":"v1","observed":1798400000,"detail":"P99 420 ms","evidence":"perf-run-37"}
{"op":"bind","host":"demo","session":"A","task":"release","answer":"a1","items":[{"claim":"P99 > 300 ms","facts":[{"env":"uat","id":"latency","version":"v1"}]}]}
{"op":"expand","host":"demo","session":"A","position":1}
{"op":"expand","task":"release","answer":"a1","position":1}
{"op":"lookup","env":"uat","id":"latency"}
{"op":"ask","intent":"current","host":"demo","session":"A","position":1,"question":"q","revision":1,"source":"latency"}
```

绑定事项时可填写 source 供现状查询使用，填写 complete_source 供完整决策核验使用。安装适配器后，“现在呢”可刷新唯一绑定项，“第二项现在怎么样”则定位原答第二项。任务不匹配或指代不明时需要先澄清。

## 回看原始依据

工作时逐步记录事实，使用不可变版本和以 Unix 秒表示的观测时间。按实际展示顺序将各项结论绑定到事实版本。会话默认展开最近绑定的回答，指定任务和回答编号可以追溯旧回答。项目查询默认返回该环境中观测时间最新的版本，也可指定版本。三种查询均返回历史记录。出现更新观测时，相关结论会标明已有更新。

本地检查会自动记录退出码、超时状态及代码版本。若顶层列表每一项都在同一行引用本地证据编号，回合结束钩子可绑定该列表。下次提问时，提示钩子可以展开“第二项”等单一指代。其他宿主和格式需显式绑定。证据编号不能保证原始日志仍可访问。

## 刷新与投递

追问依据时使用 history。询问现状时，向[后台执行器](followup-worker.zh-CN.md)提供稳定的问题编号和递增修订号。决策请求使用 decision，并提供 complete_source，适配器必须复查全部前提，包括新增阻塞项。首次响应明确标记现状未核实。缺少适配器时任务保持待处理，不能声称已送达。

另见[团队权限](followup-team.zh-CN.md)与[宿主验收](followup-hosts.zh-CN.md)。本地读取耗时不含模型生成与界面显示时间。
