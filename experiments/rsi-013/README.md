# RSI-013 · 同一批证据，三项投资决定

[RSI-008 的冻结结果](../rsi-008/results/analysis.json)支持三个不同的决定。把它们合成一句“压缩有效吗”，就可能为了省 Token 推广一个未达标的方案，也可能因此丢掉一个值得修的审批问题。

| 研究对象 | 建议 | 依据与下一步 |
| --- | --- | --- |
| 以节省 30% 首轮输入为由推广原版式改动 | `stop` | brief 字符数中位降幅为 37.7%，真实首轮输入 Token 中位降幅只有 2.1%。保留反例，停止按这个理由推广。 |
| 保留待审批编号 | `now` | 留出场景 H1-long-compact 中，冻结默认版丢了 `R-20261218-dc93b2`，裁剪版保留了它。立即找负责人核对原请求。样例的 `authorization: required` 仍然有效。 |
| 投入下一轮压缩研究 | `wait` | 示例假设等一周可省 60 分钟，协调与复查共花 25 分钟。若实测 brief 输入占比或每周调用量翻倍，提前复查。仅模型降价不触发。到 12 月 29 日仍无变化就关闭提案。 |

[输入文件](timing.json)把观察结果和判断时点固定下来。前三项引用同一份历史记录，`#` 后是 JSON Pointer。CLI 根据给出的信号和成本给建议，引用由[集成测试](../../rust/tests/rsi_013.rs)核对。所有工时、触发阈值、授权状态和试验上限均为示例假设。

## 换一个条件，结论会变吗？

- **先试**（`pilot`）。缩短 H1 的输入能否让审批编号重新出现？建议只做一次本地长短对照，最多 1,000 Token、100 微美元，先碰到哪条上限就停。回放不会执行这项试验。
- **现在做**（`now`）。验收条件不变，等一周最多省 3 工时，却要多花 5 工时协调。
- **请负责人判断**（`owner_review`）。同一交付若缺少协调记录，填 `unknown` 并说明原因。先补工时依据，不能把缺失值算成零。

## 离线回放

从仓库根目录运行，使用本地已缓存的 Rust 依赖。只读查询不调用模型，也不会重跑 RSI-008 的付费实验。

```sh
(cd rust && cargo test --offline --locked --test rsi_013)
(
  export HOME="$(mktemp -d)"
  export HARNESS_HOME="$HOME/state"
  target/debug/harness evolve queue --timing experiments/rsi-013/timing.json
  target/debug/harness evolve queue --timing experiments/rsi-013/timing.json --json
  rmdir "$HOME"
)
```
