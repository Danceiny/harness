# 项目关系

[English](project-relations.md)

关系从使用方指向提供方。每位成员在本机保留自己的视图。例如，前端发现订单页仍读取 `cancelFee`，记录这项依赖。后端准备删除字段时，就能沿关系找到消费者。

## 在使用方记录

```sh
harness relation projects
harness relation scan
harness relation record --kind api --component orders --target git:example.test/orders/back --resource cancelFee --version 2 --environment test --confidence observed --evidence src/orders.ts:31 --detail '订单页需要取消费'
harness relation list --query cancelFee
```

目标标识以目标项目实际输出为准。仓库主机、完整路径和仓库内的项目目录共同区分项目。同一来源的多个工作树共用标识。本地目录或包名只能提供线索。发现一个项目不会自动检出仓库、授予访问权或指定接单节点。

初始化读取依赖声明和本机任务索引。检查点还读取当前任务、交接和有限范围的改动。维护过程不额外调用模型，由当前 Agent 及时记录证据的含义。接口依赖用 `api`，其他依赖用 `depends`，组件归属用 `owns`，工具使用用 `uses`，历史协作用 `history`，一般关联用 `related`。无法归类时用 `other` 并写明含义。默认置信度为 `inferred`，有直接依据时可用 `observed` 或 `confirmed`。置信度本身不会触发修复。

同一来源和范围可以重新记录以更正描述。其他版本、环境、独立来源的观察同时保留。用 `harness relation show --id L-example` 查看有权读取的观察，用 `harness relation withdraw --id L-example` 撤回本地观察。查询为空也可能只是本机掌握的信息有限。

## 共享获准披露的结论

团队成员需要有相同且明确的组织身份。由人分别在前端和后端配置权限和接单节点。前端执行以下命令。

```sh
harness relation access --target git:example.test/orders/front --member back --mode all
harness relation route --target git:example.test/orders/front --member front --epoch 1
```

后端执行以下命令。

```sh
harness relation access --target git:example.test/orders/front --member front --mode all
harness relation route --target git:example.test/orders/front --member front --epoch 1
```

每次设置会替换该项目对该成员的旧权限。按需选择最窄范围。只发用 `share`，只收用 `view`，双向用 `both`，仅协作用 `work`，双向并允许协作用 `all`，撤权用 `off`。只有允许披露关系两端、范围和描述时，才在记录时加 `--share`。原始证据和本地任务号保留在来源端。接收方不能通过此机制继续转发收到的观察。

团队监听进程直接交换各自有权提供的视图。用 `harness relation sync` 刷新或重试。团队服务不保留关系索引。离线成员在权限或快照过期前可能看到旧记录。新成员需要等待有权提供数据的来源上线。新快照替换相同来源的旧视图，包括撤回。

## 在提供方调查影响

在后端任务中执行 `harness relation trace --resource cancelFee --version 2 --environment test`。如果还不确定影响，可以就某个步骤发起协查。

```sh
harness relation assess --id L-example --outcome check --version 2 --environment test --step remove-fee --goal '检查缺少取消费时的解析结果'
harness relation waits --task T-example
```

示例中的观察号、任务号需要替换为实际输出。协查本身不创建修复任务。接收方用 `harness relation waits` 查看请求，核实兼容后可用 `harness relation reply --id REQUEST --verdict clear --version 2 --environment test --result "解析通过"` 按范围答复。`unknown` 和 `affected` 保持等待。匹配的 `clear` 或修复后的 `fixed` 解除对应依赖，发起方仍要验收。撤回的请求不会唤醒步骤。需为同一范围、目标和请求类型重新发起协查或修复。重试同一步骤的其他请求不能解除等待。工作区修订变化或观察撤回后需要重新评估。

直接作出结论时，应把真实检查绑定到当前任务、观察、追查输出的修订、版本、环境和结论。将下面的示例命令换成项目实际的兼容性检查。复现故障时，检查应当断言故障确实发生。

```sh
harness prove --on relation=L-example --on revision=REV --on version=2 --on environment=test --on outcome=contract -- ./check-parser-conflict
harness relation assess --id L-example --version 2 --environment test --outcome contract --evidence E-example --step remove-fee --goal '订单解析兼容缺少取消费的响应'
```

`clear` 结束本条路径，`propagate` 继续追查下游。明确的契约冲突用 `contract`，实际运行故障用 `runtime`，两者都会向指定节点提交修复请求。每次请求描述一项可独立验收的结果。按项目、组件、资源、版本、环境和目标匹配，多个来源应使用一致的目标表述。回执丢失后重试沿用预留任务号。接单回执 `accepted` 携带共享派发编号。收到回执时步骤仍需等待，每个来源单独验收。接单任务终结后，新的请求会开启新一轮工作。

自动识别只覆盖受支持的字段写法和限定范围内的 Git 已跟踪文件差异。未跟踪文件和大规模改动需要另行检查。成员直连同步的单项目快照上限为 8 MiB，离线副本到期前仍可能可读，最长一天。

## 移交接单节点

接单节点离线时可以继续独立步骤。先在旧节点用 `harness relation route --target git:example.test/orders/front --member freeze --epoch 1` 冻结接单，再以 `--member export:bob --epoch 2` 导出给接替成员的密封文件。按授权流程在新节点恢复原有任务和派发编号。新节点需事先指向旧成员，使用 `--member import:front --epoch 2 --file PATH` 导入，再以 `--member bob --epoch 2` 启用。协作方同步更新接单配置。旧节点无法联系时，不自动接管。
