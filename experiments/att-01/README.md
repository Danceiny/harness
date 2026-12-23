# ATT-01 · Read-only decision queue / 人类注意力调度

[Issue #155](https://github.com/Danceiny/harness/issues/155)

Replay 20 synthetic events. Actual harm comes first, then earliest deadline, then irreversible decisions. Five decisions remain visible, four need reminders. Only explicit notification receipts suppress reminders for that revision. Restart requires the full ordered log. No live adapters, notifications or approvals.

回放 20 条模拟事件。先排正在发生的损害，再排最早截止时间，同期限优先不可逆决策。保留 5 项决策，其中 4 项待提醒。仅明确的提醒回执抑制对应版本的重复提醒。重启需要完整有序日志。未接入真实数据、通知和审批。

```sh
python3 -B test_decisions.py | python3 -B decisions.py
python3 -B -m unittest -v
```
