# 自动升级

[English](updates.md)

只要在用 harness，就会保持在最新稳定版。不用运行什么，也不用回答什么。

## 过程

1. 安装好的发布版，运行任何 `harness` 命令或 hook 时都会启动一次检查，最多每小时一次，并且不等它完成。
2. 检查时向 GitHub 询问最新发布是哪个。草稿和预发布版不会被采用。
3. 下载这个版本，与随发布公布的校验和核对，再试运行一次。
4. 都通过后，一步替换掉已安装的程序。这期间运行的命令要么用旧版，要么用新版。进行中的工作不受影响。
5. 新版本刷新已经为你接入的 hook、约定和技能。没接入的工具不会被接入，仓库里的文件不动。
6. 下一次会话会告诉你改了什么：先说可能影响你的，再说最多三项新内容。Claude Code 直接显示给你；其他 Agent 会被要求转告。在你自己的终端里，它跟在下一条命令后面。

任何一步失败，现有版本都保持不变，下一小时内继续使用时会再试。`harness doctor` 会写明失败原因。

## 细看、退回、关闭

| 你想 | 这样做 |
|---|---|
| 看全部改动 | `harness self changes` |
| 退回 | `harness self rollback`：那个版本不会再自动装上，下一个发布会 |
| 马上升级 | `harness self update` |
| 关闭自动升级 | `engineer.toml` 里写 `[update] auto = false`，或设环境变量 `HARNESS_UPDATE=off` |

## 先在一台机器上试

新版本可以先只在一台机器上跑，那边的人认可后，其他机器才装。几台机器要共用一个 git 仓库（→ [传到另一台机器](concepts.zh-CN.md#传到另一台机器)）。在每台要等的机器上，由人在 `engineer.toml` 里写：

```toml
[update]
after = "@ada"               # several with commas: all of them have to say so
```

先试的那台什么都不用改，照上面的过程升级。用新版本做过一些事之后：

```sh
harness self trial                   # this release against the one before, by the tasks closed with each
harness self vouch --from M-12       # let the others have it; the human's to say
harness self vouch --withdraw        # take that back
harness exchange sync                # hand either over
```

- **对比的依据**是[完成记录](record.zh-CN.md)：平均每个任务被关卡拦下、被人纠正、结论被退回、由人手工收尾、卡住、请求授权、豁免检查各几次。新旧版本各要有 3 个已关闭的任务才能比。任务本身不同，所以它只说明发生了什么，不说明原因，也不下结论。`vouch` 至少要有一个用新版本关闭的任务。
- **等待的机器**在每小时的检查里看有没有认可，安装大家都认可的最新版本，不会超过它，`harness self update` 也一样。读不到仓库时，保持现有版本。
- **先试的那台会知道谁在等**：`harness exchange sync` 和 `harness self trial` 都会写明。`harness exchange list` 显示哪台在跑哪个版本。
- **收回认可后**，已经装上的机器会提醒一次，`harness doctor` 里也有。它不会自己退回。在先试的那台上运行 `harness self rollback`，也会一并收回认可。
- **认可只能指向已发布的版本。** 能向仓库写入的人，可以让某个发布提前装到这里，但换不了别的程序。从源码构建的 harness 不能认可，要先发布。

目前的测试是在一台 Linux 机器上，用各自独立的主目录、安装目录和一个本地发布服务器做的，还没有用真实发布在真实机器上跑过。

## 哪些不会自动升级

- **0.2.7 及更早的版本。** 它们没有这个能力。再跑一次安装脚本，之后就会自己升级。用 Claude Code 插件的话，新版插件会替你完成这一步，但插件何时更新由 Claude Code 决定。
- **在等另一台机器认可的**（`[update] after`），认可之前不升级。
- **从源码构建的**（`--source` 或本地检出）。后台检查只提醒。安装器复制的源码构建可用 `harness self update` 升级到经校验的新版正式包，之后跟随正式版更新。`harness self rollback` 可恢复此前的源码构建。原地构建的检出目录不受影响。旧版若只提示源码构建，请用 `--release --no-integrate --no-setup` 参数重新运行一次[安装器](../install.sh)。在检出里工作的会话还会在简报中得知：`PATH` 上的 `harness` 比这个检出旧（→ [会话简报](concepts.zh-CN.md#会话简报)）。
- **CI 环境**（设置了 `CI`），避免任务中途换版本。
- **你没有写权限的安装位置。** `harness doctor` 会指出来。
