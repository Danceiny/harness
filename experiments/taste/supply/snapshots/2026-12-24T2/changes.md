# Taste T04 两期变化表（2026-12-24 → 2026-12-24T2）

- A: `2026-12-24` fetched_at=2026-12-24T12:33:20Z snapshot_digest=d2aa77f04dbc
- B: `2026-12-24T2` fetched_at=2026-12-24T12:33:56Z snapshot_digest=a34600de7f44
- 三个轨（供给 / 下载 / 新产品样本）分开统计，绝不相加。

## 供给轨 · npm-search

| period | search_total | verified_sample | coverage | new | updated | unchanged | exited |
|---|---|---|---|---|---|---|---|
| A | 1444 | 25 | 0.0173 | - | - | - | - |
| B | 1444 | 25 | 0.0173 | 0 | 0 | 25 | 0 |

## 供给轨 · wordpress-themes

| period | search_total (primary / all terms) | verified_sample | coverage | new | updated | unchanged | exited |
|---|---|---|---|---|---|---|---|
| A | 6 / {'glassmorphism': 6, 'glass': 43} | 43 | 1 | - | - | - | - |
| B | 6 / {'glassmorphism': 6, 'glass': 43} | 43 | 1 | 0 | 0 | 43 | 0 |

## 新产品样本轨 · producthunt-feed（滚动窗口，feed 漏采）

| period | entries in rolling window | feed_updated | new | updated | unchanged | exited_from_feed (not deleted) | metadata_touched (updated timestamp only, content unchanged) |
|---|---|---|---|---|---|---|---|
| A | 50 | 2026-12-24T00:01:00-08:00 | - | - | - | - | - |
| B | 50 | 2026-12-24T00:01:00-08:00 | 1 | 0 | 49 | 1 | 2 |

说明：`updated` 只按实质内容（标题或正文摘要）变化计；Atom `updated` 时间戳变化但内容未变时记 `metadata_touched`，不算内容更新。
feed_window_note: Product Hunt Atom feed is a rolling window of ~50 recent entries (best category), not a complete census: entries in an earlier snapshot but absent now are exited_from_feed (rolled out of the window), not deleted; older or outside products are a known feed miss and cannot be counted from this feed.

## 下载轨 · npm-downloads（窗口值，重叠不相加）

- A 行数：20；B 行数：20
- 两期窗口若重叠，只逐期报告，绝不相加（`sum_downloads` 对重叠窗口报 `overlapping_window`）。

规则：`exited`（npm/WordPress）= 上一期已核验样本中有、本期已核验样本中无（下架/改名或超出页限），原因 `absent_or_beyond_page_limit`，不是删除；`new` = 上一期样本中无、本期样本中有（可能早已存在，只是本期才进入样本/页窗口）。
