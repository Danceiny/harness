import { coverageKey, percentile } from '../worker.mjs';
import registry from '../registry.json' with { type: 'json' };
import { css } from './style.mjs';

const threshold = 5;
const allowed = new Set(registry.features);
const stamp = (d) => new Date(d).toISOString().slice(0, 10);
const offset = (date, days) => stamp(Date.parse(date) + days * 86400000);
const windows = { rolling: '近 30 天', seven: '近 7 天', week: '上周', month: '上月' };
export function windowFor(today, q = new URLSearchParams()) {
    const period = ['week', 'month'].includes(q.get('period'))
        ? q.get('period')
        : q.get('days') === '7'
          ? 'seven'
          : 'rolling';
    let end = today,
        start = offset(today, period === 'seven' ? -6 : -29);
    if (period === 'week') {
        end = offset(today, -((new Date(today).getUTCDay() + 6) % 7) - 1);
        start = offset(end, -6);
    } else if (period === 'month') {
        end = offset(today.slice(0, 7) + '-01', -1);
        start = end.slice(0, 7) + '-01';
    }
    return {
        period,
        end,
        start,
        ops: q.get('view') === 'ops',
        weighted: q.get('mode') === 'weighted',
    };
}
const bands = (arr) => arr.map((x) => [x.replace('>', 'gt_').replace('≤', 'le_'), x]);
const command = bands(['≤100', '≤500', '≤1000', '≤2000', '≤3000', '≤5000', '≤10000', '>10000']);
const lookup = bands(['≤1ms', '≤5ms', '≤10ms', '≤100ms', '≤1s', '≤2s', '≤3s', '≤5s', '>5s']);
const sum = (m, ...keys) => keys.reduce((total, k) => total + (m[k] || 0), 0);
const number = (n) => Math.round(n).toLocaleString('en-US');
const count = (n) => (n >= threshold ? number(n) : '—');
const percent = (n, d) => (d > 0 && n >= 0 && n <= d ? ((100 * n) / d).toFixed(1) + '%' : '—');
const record = () => ({ raw: Object.create(null), selected: Object.create(null) });
function aggregate(rows, opts) {
    const features = new Map(),
        daily = new Map(),
        total = record();
    const coverage = { batches: 0, days: 0, latest: '', counts: Object.create(null), releases: new Map() };
    let legacy = 0,
        delayed = 0,
        reports = 0;
    for (const row of rows) {
        if (['_release_0.2', '_release_other'].includes(row.feature)) {
            const n = JSON.parse(row.metrics).attempts;
            if (Number.isSafeInteger(n) && n >= threshold)
                coverage.releases.set(row.feature === '_release_0.2' ? '0.2.x' : '其他', n);
            continue;
        }
        if (row.feature === coverageKey) {
            if (opts.ops || !(row.period >= opts.start && row.period <= opts.end)) continue;
            const stats = JSON.parse(row.metrics);
            if (!Number.isSafeInteger(row.reports) || row.reports <= 0 ||
                Object.values(stats).some((n) => !Number.isSafeInteger(n) || n < 0 || n > row.reports) ||
                (stats.protocol_1 || 0) + (stats.protocol_2 || 0) !== row.reports) continue;
            coverage.batches += row.reports;
            coverage.days++;
            if (row.period > coverage.latest) coverage.latest = row.period;
            for (const [key, n] of Object.entries(stats))
                coverage.counts[key] = (coverage.counts[key] || 0) + n;
            continue;
        }
        if (
            !allowed.has(row.feature) ||
            !/^[-a-z0-9_]+$/.test(row.feature) ||
            /^(op|ui)_/.test(row.feature) !== opts.ops
        )
            continue;
        if (!opts.ops && !(row.period >= opts.start && row.period <= opts.end)) continue;
        const values = JSON.parse(row.metrics);
        if (!features.has(row.feature)) features.set(row.feature, record());
        const group = features.get(row.feature);
        const targets = [group];
        if (!['mission', 'quality'].includes(row.feature)) {
            targets.push(total);
            if (!opts.ops) {
                if (!daily.has(row.period)) daily.set(row.period, record());
                targets.push(daily.get(row.period));
            }
        }
        reports += row.reports;
        delayed += values.delay_2_7d || 0;
        legacy += Math.max(0, row.reports - sum(values, 'delay_0d', 'delay_1d', 'delay_2_7d'));
        for (const [k, v] of Object.entries(values)) {
            if (
                !Number.isSafeInteger(v) ||
                v <= 0 ||
                k.startsWith('estimate_') ||
                k.startsWith('delay_')
            )
                continue;
            const estimate = values['estimate_' + k];
            const weight =
                opts.weighted && Number.isFinite(estimate) && estimate >= v ? estimate : v;
            for (const t of targets) {
                t.raw[k] = (t.raw[k] || 0) + v;
                t.selected[k] = (t.selected[k] || 0) + weight;
            }
        }
    }
    return { features, total, daily, reports, legacy, delayed, coverage };
}
function ratio({ raw, selected }, num, den) {
    const keys = Array.isArray(den) ? den : [den];
    return sum(raw, ...keys) < threshold
        ? '—'
        : percent(selected[num] || 0, sum(selected, ...keys));
}
function p95(group, prefix, buckets) {
    const samples = sum(group.raw, ...buckets.map(([suffix]) => prefix + suffix));
    return samples >= 20 ? percentile(group.selected, prefix, buckets) : '—';
}
const card = (name, value, note) =>
    `<section><span>${name}</span><strong>${value}</strong><small>${note}</small></section>`;
const grid = (cards) =>
    '<div class="grid ' + (cards.length === 5 ? 'five' : '') + '">' + cards.join('') + '</div>';
function table(columns, rows) {
    return (
        '<div class="scroll"><table><thead><tr>' +
        columns.map((h) => '<th>' + h + '</th>').join('') +
        '</tr></thead><tbody>' +
        rows
            .map((row) => '<tr>' + row.map((v) => '<td>' + v + '</td>').join('') + '</tr>')
            .join('') +
        '</tbody></table></div>'
    );
}
function coveragePanel({ batches, days, latest, counts, releases }, windowDays) {
    const intro = '<article><h2>接入与上报覆盖</h2>';
    if (batches < threshold) return intro +
        '<p>当前窗口内可统计的去重批次不足 5 个。旧记录没有批次汇总，不补算为零。</p></article>';
    // Suppress both sides of a small split so the total cannot reveal it by subtraction.
    function split(key) {
        const present = counts[key] || 0;
        const absent = batches - present;
        if ([present, absent].some((n) => n > 0 && n < threshold)) return ['—', '—', '—'];
        return [number(present), percent(present, batches), percent(absent, batches)];
    }
    const classes = [
        ['基础功能与性能', 'basic'],
        ['命令动作与请求结果', 'operations'],
        ['任务质量与反馈', 'mission'],
        ['桌面、Orca 与插件', 'surfaces'],
        ['业务里程碑', 'business'],
        ['人工投入', 'effort'],
    ];
    return intro + grid([
        card('去重批次', number(batches), '统计窗口内的有效批次'),
        card('有上报的天数', days + ' / ' + windowDays, '按 UTC 日历日'),
        card('最近数据日', latest.slice(5), latest.slice(0, 4) + ' 年 · 窗口内，可能有补投'),
        card('启用采样的批次', split('sampled')[1], '核心采样率低于 100%'),
    ]) + table(
        ['数据类别', '出现批次', '批次覆盖率', '未出现占比'],
        classes.map(([label, key]) => [label, ...split(key)]),
    ) + (releases.size
        ? table(['客户端版本系列', '采样命令次数'], [...releases].map(([v,n]) => [v, number(n)]))
        : '<p>客户端版本分布不可用。仅汇总模式不采集版本明细，样本不足时也不展示。</p>') +
    `<p>仅统计启用批次汇总后收到的去重批次，不按采样率放大。同一批次可包含多类信号。若一侧只有 1 至 4 个批次，两侧均隐藏。</p>
    <p>未出现可能源于未触发、未授权、旧版、采样或拆包。无法据此判断用户授权率、团队参与率或实际丢失率。接收端无法统计未送达的请求，因此无法计算上报成功率。</p></article>`;
}
function surfacePanel(features) {
    const rows = [['Desktop', 'desktop'], ['Orca', 'orca'], ['插件', 'plugin']].map(([name, id]) => {
        let attempts = 0, ok = 0;
        for (const [key, { raw }] of features) {
            if (!key.startsWith('ui_' + id + '_')) continue;
            attempts += raw.attempts || 0;
            ok += raw.success || 0;
        }
        return [name, count(attempts), attempts >= threshold ? percent(ok, attempts) : '—'];
    });
    return '<article><h2>各宿主的界面使用情况</h2>' +
        table(['宿主', '操作次数', '操作成功率'], rows) +
        '<p>按已收到的界面事件汇总，未按采样率放大。插件合并统计，命令行调用不计入。不能据此推算安装数量。</p></article>';
}
function delivery(g) {
    if (!g || (!g.raw.closures && !g.raw.reviews)) return '';
    const value = k => g.raw[k] >= threshold ? number(g.selected[k]) : '—';
    return `<article><h2>自动整理复核材料</h2>
 ${grid([
     card('带检查记录的关单占比', ratio(g, 'with_checks', 'closures'), '含无记录的关单共 ' + value('closures') + ' 次'),
     card('检查非零退出占比', ratio(g, 'failed_checks', 'checks'), '关单时共记录 ' + value('checks') + ' 次检查'),
     card('重试后通过的命令', value('recovered_commands'), '每次关单按命令去重'),
     card('日常复核展示次数', value('reviews'), '只计实际展示检查记录的复核'),
 ])}
 <p>重复复核会重复计数。非零退出含超时和中止。上述计数无法确定使用方是否验收，也无法换算节省的人工时间。</p></article>`;
}

function mission(g) {
    const { selected: m, raw } = g;
    const reported = (keys) => keys.split(' ').map((k) => {
        const key = 'outcome_' + k;
        return raw[key] >= threshold ? number(m[key]) : '—';
    });
    const scored = raw.closure_scored >= threshold;
    const burden =
        scored && raw.decision_count >= threshold
            ? ((100 * (m.closure_qualified || 0)) / m.decision_count).toFixed(1)
            : '—';
    const metrics = [
        ['验收通过', 'dod_ok'],
        ['按期完成', 'clock_ok'],
        ['注意力达标', 'attention_ok'],
        ['请示合规', 'asks_hygiene_ok'],
    ];
    return `<article><h2>交付质量与注意力</h2>${grid([
        card(
            '四项同时达标',
            ratio(g, 'closure_qualified', 'closure_scored'),
            '已评分关闭样本 ' + count(raw.closure_scored),
        ),
        card(
            '关闭评分覆盖',
            ratio(g, 'closure_scored', 'task_closed'),
            '关闭事件 ' + count(raw.task_closed),
        ),
        card('每百次决策的合格交付', burden, '仅统计已评分的关闭事件'),
        card(
            '每次评分对应的催促',
            scored && raw.nudge_count >= threshold
                ? (m.nudge_count / m.closure_scored).toFixed(2)
                : '—',
            '单位为次，人工时长另按自报区间统计',
        ),
    ])}
 ${
     scored
         ? table(
               metrics.map(([name]) => name),
               [metrics.map(([, key]) => ratio(g, key, 'closure_scored'))],
           )
         : '<p>评分样本不足。关闭事件不能代表全部启动任务的交付率。</p>'
 }
 <p>同时达标要求同一次关闭通过全部四项检查。跨期任务、取消和重新激活会影响期间计数。</p>
 <h3>自主交付</h3>
 ${grid([
     card('合格且无需催促', ratio(g,'qualified_without_nudge','autonomy_scored'), '同一次关闭 · 新版评分样本 ' + count(raw.autonomy_scored)),
     card('合格且无需人工决策',ratio(g,'qualified_without_decision','autonomy_scored'),'需要授权的决策应保留'),
     card('七日内返工',ratio(g,'outcome_rework_7d',['outcome_rework_7d','outcome_stable_7d']),'仅含明确回访的交付'),
     card('反馈有帮助',ratio(g,'outcome_helpful',['outcome_helpful','outcome_unhelpful']),'仅含主动反馈'),
 ])}
 <h3>业务结果与人工投入</h3>
 ${table(['想法','已交付','客户试用','成交','反馈已应用'],[reported('idea delivered trial sale feedback_applied')])}
 ${table(['人工 0 分钟','1–15 分钟','16–60 分钟','超过 60 分钟'],[reported('human_0m human_1_15m human_16_60m human_gt_60m')])}
 <p>业务里程碑、人工用时、七日回访与帮助度来自主动填报。未关联客户或任务，不能计算销售转化率或节省工时。横线表示未报或样本不足。</p>
 <details><summary>任务流转与持续改进</summary>${table(
     ['创建', '取消', '取消后重开', '外部等待', '纠正记录', '改进准备', '需负责人', '保留', '回滚'],
     [
         [
             'task_created',
             'task_cancelled',
             'task_reopened',
             'waited_external',
             'correction_recorded',
             'rsi_prepared',
             'rsi_needs_owner',
             'evolve_kept',
             'evolve_reverted',
         ].map((k) => count(m[k] && raw[k] >= threshold ? m[k] : 0)),
     ],
 )}
 <p>各列是独立事件，不据此推算转化率、收益或因果关系。</p></details>
 <details><summary>Token 用量分布</summary>${table(
     ['≤ 1 万', '1 万至 10 万', '10 万至 100 万', '超过 100 万', '用量未知'],
     [
         ['usage_le_10k', 'usage_le_100k', 'usage_le_1m', 'usage_gt_1m', 'usage_unknown'].map((k) =>
             count(raw[k]),
         ),
     ],
 )}
 <p>仅计主动查询用量时得到的原始观测。重复查询会重复计入，无法据此推算任务总成本。</p></details></article>`;
}
function followup(g, mcp) {
    const { raw } = g;
    const requests = ['request_ok', 'request_error'];
    const layers = ['l1', 'l2', 'l3'];
    const hits = layers.map((x) => x + '_hit'),
        all = [...hits, ...layers.map((x) => x + '_miss')];
    return `<article><h2>金字塔追问与 MCP</h2>
 ${!Object.keys(raw).length ? '<p>尚无金字塔追问样本。</p>' : ''}
 ${grid([
     card(
         '追问请求正常返回率',
         ratio(g, 'request_ok', requests),
         '请求样本 ' + count(sum(raw, ...requests)),
     ),
     card(
         'MCP 请求正常返回率',
         ratio(mcp, 'request_ok', requests),
         '请求样本 ' + count(sum(mcp.raw, ...requests)),
     ),
     card(
         '回答绑定成功率',
         ratio(g, 'bind_ok', ['bind_ok', 'bind_error']),
         '绑定样本 ' + count(sum(raw, 'bind_ok', 'bind_error')),
     ),
     card(
         '三级查询命中率',
         sum(raw, ...all) >= threshold
             ? percent(sum(g.selected, ...hits), sum(g.selected, ...all))
             : '—',
         '命中与未命中合计 ' + count(sum(raw, ...all)),
     ),
     card('本地查询 P95', p95(g, 'lookup_', lookup), '不含模型生成和展示耗时'),
 ])}
 ${table(
     ['层级', '查询样本', '命中率'],
     layers.map((k, i) => {
         const keys = [k + '_hit', k + '_miss'];
         return [
             ['L1 · 会话', 'L2 · 任务', 'L3 · 项目'][i],
             count(sum(raw, ...keys)),
             ratio(g, keys[0], keys),
         ];
     }),
 )}
 <details><summary>证据状态与异步补投</summary>${table(
     [
         '查询出错',
         '证据已更新',
         '排队',
         '已接收',
         '已展示',
         '已合并',
         '离线',
         '拒绝',
         '验证重试',
         '回执重试',
     ],
     [
         [
             'lookup_error',
             'superseded',
             'queued',
             'accepted',
             'shown',
             'merged',
             'offline',
             'denied',
             'verify_retry',
             'receipt_retry',
         ].map((k) => count(raw[k])),
     ],
 )}
 <p>事件按原始次数统计。接收和展示可能属于同一次投递，不能相加。正常返回与缓存命中均不能证明用户问题已解决。</p></details></article>`;
}
function trend(days, daily) {
    const max = Math.max(1, ...days.map((date) => daily.get(date)?.selected.attempts || 0));
    const bars = days
        .map((date) => {
            const group = daily.get(date);
            const n = (group?.raw.attempts || 0) >= threshold ? group.selected.attempts : 0;
            const label = date + ' · ' + (n ? number(n) : '未上报或样本不足');
            return `<div title="${label}" aria-label="${label}"><i style="height:${((n * 100) / max).toFixed(2)}%"></i></div>`;
        })
        .join('');
    return `<article><h2>每日命令调用</h2><div class="bars">${bars}</div><footer><span>${days[0]}</span><span>${days.at(-1)}</span></footer>
 <p>空白表示未上报或样本不足。命令只计一次，操作明细不会重复计入。</p></article>`;
}
// Only new clients report typed outcomes. Never subtract these from mixed-version
// command failures. An explicit refusal and a negative verdict share exit code 2.
function acceptance(features, ops) {
    if (!ops) {
        const groups = [...features].filter(([k]) => k !== 'hook');
        const n = groups.reduce((a,[,g]) => a + (g.raw.attempts || 0),0);
        const ok = groups.reduce((a,[,g]) => a + (g.raw.success || 0),0);
        return '<article><h2>非 Hook 命令</h2>' +
            grid([card('原始样本',count(n),'不含自动钩子'),card('正常退出率',n >= threshold ? percent(ok,n) : '—','按原始样本计算')]) +
            '<p>dod check 与 done 在验收未通过时也会非零退出。请在「操作」查看验收判定与其他退出原因。</p></article>';
    }
    const rows = [];
    for (const key of ['op_dod_check','op_done']) {
        const m = features.get(key)?.raw || {};
        const decided = m.request_ok || 0, passed = m.dod_ok || 0;
        const refused = m.denied || 0, errors = m.request_error || 0;
        const total = decided + refused + errors;
        if (passed > decided || total > (m.attempts || 0) || total < threshold) continue;
        const cells = [passed, decided - passed, refused, errors];
        // Suppress a complementary large cell too when a small cell could be inferred.
        const hide = cells.some(n => n > 0 && n < threshold);
        rows.push([key === 'op_done' ? 'done' : 'dod check', number(total),
            ...cells.map(n => hide ? '—' : number(n))]);
    }
    return '<article><h2>验收判定与退出原因</h2>' +
        (rows.length ? table(['操作','已分类','通过','未通过','拒绝或待授权','其他错误'],rows) :
        '<p>暂无达到展示门槛的分类样本。</p>') +
        '<p>仅统计新版按操作记录的原始结果。未通过表示命令已作出判定，可能仍缺证据或交付条件。其他错误包括任务状态和输入问题。旧数据不回推；小样本及可反推的分项隐藏。</p></article>';
}
function ranking({ features }, ops) {
    const rows = [...features]
        .filter(([, g]) => g.raw.attempts >= threshold)
        .sort(([a, x], [b, y]) => y.selected.attempts - x.selected.attempts || a.localeCompare(b))
        .map(([k, g]) => {
            const base = [
                ops ? (k.startsWith('ui_') ? '界面 · ' : '') + k.slice(3) : k,
                number(g.raw.attempts),
                number(g.selected.attempts),
                ratio(g, 'success', 'attempts'),
            ];
            return ops
                ? base
                : [
                      ...base,
                      p95(g, 'latency_', command),
                      ratio(g, 'returned_7d', 'eligible_7d'),
                      ratio(g, 'returned_30d', 'eligible_30d'),
                  ];
        });
    const columns = [ops ? '操作' : '命令族', '原始样本', '调用量', '正常退出率'];
    if (!ops) columns.push('命令 P95 · ms', '7 天复用', '30 天复用');
    return `<article><h2>${ops ? '操作' : '命令族'}排行</h2>
 ${rows.length ? table(columns, rows) : '<p>暂无达到展示门槛的数据。</p>'}
 <p>${ops ? '操作由注册的命令路径归一化，旧客户端没有操作明细。' : '复用率仅覆盖之后仍有活动、能完成本机结算的窗口，无法代表全体用户留存。'} 正常退出不代表业务成功。</p></article>`;
}
function navigation(o) {
    const link = (label, change) => {
        const { period, weighted, ops } = { ...o, ...change };
        const q = [
            period === 'seven' ? 'days=7' : period === 'rolling' ? '' : 'period=' + period,
            weighted ? 'mode=weighted' : '',
            ops ? 'view=ops' : '',
        ].filter(Boolean);
        const active = Object.entries(change).every(([k, v]) => o[k] === v);
        return (
            '<a ' +
            (active ? 'aria-current="page" ' : '') +
            'href="/' +
            (q.length ? '?' + q.join('&amp;') : '') +
            '">' +
            label +
            '</a>'
        );
    };
    return `<nav><div>${Object.entries(windows)
        .map(([period, label]) => link(label, { period }))
        .join(
            '',
        )}</div><div>${link('原始观测', { weighted: false })}${link('采样估算', { weighted: true })}</div><div>${link('全局', { ops: false })}${link('操作', { ops: true })}</div></nav>`;
}
export function render(rows, today, opts = windowFor(today)) {
    const data = aggregate(rows, opts);
    const { features, total, daily, legacy, delayed, reports } = data;
    const days = [];
    for (let day = opts.start; day <= opts.end; day = offset(day, 1)) days.push(day);
    const g = features.get('mission') || record();
    const q = features.get('quality')?.raw || {};
    const overview = grid([
        card(opts.ops ? '操作样本' : '命令样本', number(total.raw.attempts || 0), '原始观测次数'),
        card(
            opts.weighted ? '估计调用量' : '正常退出率',
            opts.weighted
                ? number(total.selected.attempts || 0)
                : ratio(total, 'success', 'attempts'),
            opts.weighted ? '按采样概率加权' : '以命令退出码为准',
        ),
        card('功能报告数', number(reports), '不代表独立人数'),
        opts.ops
            ? card(
                  '上榜操作',
                  number([...features.values()].filter((x) => x.raw.attempts >= threshold).length),
                  '原始观测至少 5 次',
              )
            : card(
                  '收到命令的天数',
                  days.filter((k) => daily.get(k)?.raw.attempts).length + ' / ' + days.length,
                  'UTC 日历日',
              ),
    ]);
    // Historical feature reports do not carry the deduplicated batch denominator.
    const historical = !data.coverage.batches && !opts.ops && reports >= threshold
        ? `按功能报告逐项统计，缺少发生日、按接收日计入的报告占 ${percent(legacy, reports)}。`
        : '';
    const completeness = `<article><h2>统计质量</h2><p>${historical}有发生日时按发生日统计，延迟 2 至 7 天的功能报告有 ${count(delayed)} 份。近期数据可能因补投变化。</p>
 ${
     opts.ops
         ? ''
         : `<p>客户端报告的队列丢弃次数为 ${count(q.queue_drop)}，锁等待丢弃次数为 ${count(q.lock_drop)}。命令解析错误为 ${count(q.usage_error)} 次。没有上报不能推断为零损失。</p>
 <details><summary>审批和交接</summary>${table(['批准', '拒绝', '交接检查', '可移交率'], [[count(g.raw.approval_granted), count(g.raw.approval_denied), count(g.raw.handoff_checked), ratio(g, 'handoff_portable', 'handoff_checked')]])}<p>审批事件取原始次数。正常拒绝可阻止风险操作，不能计作任务失败。</p></details>`
 }
 </article>`;
    return `<!doctype html><html lang="zh-CN"><head><meta charset=utf-8><meta name=viewport content="width=device-width,initial-scale=1"><meta http-equiv=refresh content=3600><title>Harness · 使用情况</title><style>${css}</style></head>
 <body><header><b>Harness</b><span>私有汇总 · UTC</span></header>
 <main><h1>${opts.ops ? '操作使用情况' : '交付与使用情况'}</h1><p>${opts.start} 至 ${opts.end} · ${windows[opts.period]}</p>
 ${navigation(opts)}<div class="summary">${overview}</div>
 <p>${opts.weighted ? '调用量和比率按采样概率倒数加权，缺少权重时沿用原始计数。样本量和报告数始终为原始观测。' : '仅显示实际收到的观测。若各批次采样率不同，请同时查看采样估算。'} 明细和比率至少需要 5 个原始样本，P95 至少需要 20 个耗时样本。— 表示样本不足、缺测或不可计算。</p>
 ${opts.ops ? surfacePanel(features) : coveragePanel(data.coverage, days.length) + mission(g) + delivery(features.get('delivery')) + trend(days, daily) + followup(features.get('followup') || record(), features.get('mcp') || record())}
 ${acceptance(features, opts.ops)}
 ${ranking(data, opts.ops)}${completeness}
 <p>页面每小时刷新，汇总可能缓存 10 分钟。仅含汇总，不展示用户、项目或命令参数。</p></main></body></html>`;
}
