import test from 'node:test';
import assert from 'node:assert/strict';
import worker, { render } from './index.mjs';
test('unconfigured and signed out do not query D1', async () => {
    const r = await worker.fetch(new Request('https://example.org/'), {});
    assert.equal(r.status, 403);
    assert.match(r.headers.get('cache-control'), /no-store/);
});
test('gaps, lookup and command bands, reuse', () => {
    const html = render(
        [
            {
                period: '2027-01-01',
                feature: 'followup',
                reports: 1,
                metrics: JSON.stringify({
                    attempts: 20,
                    success: 10,
                    latency_le_1000: 20,
                    lookup_le_10ms: 20,
                    l1_hit: 10,
                    l2_miss: 20,
                    returned_7d: 5,
                    eligible_7d: 20,
                }),
            },
        ],
        '2027-01-01',
    );
    for (const s of ['1 / 30', '≤1000', '≤10ms', '50.0%', '33.3%', '25.0%'])
        assert.ok(html.includes(s));
    assert.ok(render([], '2027-01-01').includes('未上报'));
});
import { companyEmail } from './index.mjs';
test('only exact verified company domain', () => {
    assert.ok(companyEmail('member@HOTELBYTE.COM', 'hotelbyte.com'));
    for (const input of [
        undefined,
        '@hotelbyte.com',
        'someone@other@hotelbyte.com',
        'member@sub.hotelbyte.com',
        'member@hotelbyte.com.example',
        'member@gmail.com',
    ]) {
        assert.equal(companyEmail(input, 'hotelbyte.com'), false);
    }
});
test('Access identity gates aggregate reads', async () => {
    const req = new Request('https://example.org/');
    let reads = 0;
    const env = {
        EMAIL_DOMAIN: 'hotelbyte.com',
        DB: {
            prepare: () => ({
                bind: () => ({
                    all: () => {
                        reads++;
                        return { results: [] };
                    },
                }),
            }),
        },
    };
    const fetch = (email) =>
        worker.fetch(req, env, { access: { getIdentity: async () => ({ email }) } });
    assert.equal((await fetch('visitor@example.org')).status, 403);
    assert.equal(reads, 0);
    assert.equal((await fetch('staff@hotelbyte.com')).status, 200);
    assert.equal(reads, 1);
});

import { windowFor } from './report.mjs';
import { dailySQL, operationsSQL } from './index.mjs';

const today = '2027-01-01';
const row = (feature, metrics, period = today) => ({
    feature,
    period,
    metrics: JSON.stringify(metrics),
    reports: 1,
});
const windowWith = (query) => windowFor(today, new URLSearchParams(query));
test('closed UTC weeks and months including leap day', () => {
    const { start, end } = windowWith('period=week');
    assert.deepEqual([start, end], ['2026-12-21', '2026-12-27']);
    assert.equal(windowFor('2024-03-03', new URLSearchParams('period=month')).end, '2024-02-29');
    assert.equal(windowWith('days=7').start, '2026-12-26');
    assert.equal(windowWith('days=-99999').start, '2026-12-03');
});
test('mission uses joint score, coverage and decisions; requests differ from exits', () => {
    const html = render(
        [
            row('mission', {
                task_closed: 25,
                closure_scored: 20,
                closure_qualified: 12,
                decision_count: 30,
            }),
            row('followup', {
                request_ok: 3,
                request_error: 9,
                attempts: 10,
                success: 10,
                lookup_le_5ms: 24,
            }),
            row('mcp', { request_ok: 9, request_error: 1 }),
        ],
        today,
    );
    for (const text of ['60.0%', '80.0%', '40.0', '25.0%', '100.0%', '≤5ms', '90.0%'])
        assert.ok(html.includes(text), text);
});
test('do not reveal sub-threshold operation names, low latency samples or arbitrary values', () => {
    const html = render(
        [
            row('op_task_list', { attempts: 4 }),
            row('op_task_new', { attempts: 20, success: 17 }),
            row('op_untrusted', { attempts: 50 }),
        ],
        today,
        windowWith('view=ops'),
    );
    assert.ok(html.includes('task_new'));
    assert.doesNotMatch(html, /task_list|untrusted/);
    const sparse = render(
        [
            row('version', { attempts: 1, latency_le_1000: 1, success: 1 }),
            row('<script>', { attempts: 10 }),
        ],
        today,
    );
    assert.doesNotMatch(sparse, /version|≤1000|100\.0%|<script>/);
    assert.match(sparse, /命令样本<\/span><strong>1</);
});
test('raw and weighted rates use matched denominators, omit op duplicates and nonwindow data', () => {
    const rows = [
        row('task', { attempts: 20, success: 5, estimate_attempts: 80, estimate_success: 40 }),
        row('op_task_new', { attempts: 20, success: 5 }),
        row('task', { attempts: 20 }, '2024-05-05'),
    ];
    const weighted = render(rows, today, windowWith('mode=weighted'));
    assert.match(weighted, /<td>task<\/td><td>20<\/td><td>80<\/td><td>50\.0%/);
    assert.match(render(rows, today), /<td>task<\/td><td>20<\/td><td>20<\/td><td>25\.0%/);
});
test('daily and operation SQL remain bounded, exclude breakdowns and merge observed dates', async (t) => {
    if (Number(process.versions.node.split('.')[0]) < 22) return t.skip('Node SQLite unavailable');
    const { DatabaseSync } = await import('node:sqlite');
    const db = new DatabaseSync(':memory:');
    db.exec(
        'CREATE TABLE totals(period TEXT,feature TEXT,dimension TEXT,category TEXT,reports INTEGER,metrics TEXT)',
    );
    const insert = db.prepare('INSERT INTO totals VALUES(?,?,?,?,1,?)');
    for (const date of ['2026-12-31', today, '2020-01-01']) {
        for (const feature of ['op_task_new', 'task']) {
            for (const dim of ['all', 'host'])
                insert.run(
                    date,
                    feature,
                    dim,
                    'all',
                    '{"attempts":7,"estimate_attempts":10.5,"delay_1d":1}',
                );
        }
    }
    const ops = db.prepare(operationsSQL).all('2026-12-30', today);
    assert.equal(ops.length, 1);
    assert.equal(ops[0].reports, 2);
    assert.equal(JSON.parse(ops[0].metrics).estimate_attempts, 21);
    assert.equal(JSON.parse(ops[0].metrics).delay_1d, 2);
    const summary = db.prepare(dailySQL).all('2026-12-30', today);
    assert.equal(summary.length, 2);
    assert.equal(summary[0].feature, 'task');
    insert.run(today, 'task', 'version', '0.2', '{"attempts":63}');
    insert.run(today, 'task', 'version', 'other', '{"attempts":3}');
    insert.run(today, '_coverage', 'all', 'all', '{"protocol_2":1}');
    const results = db.prepare(dailySQL).all('2026-12-30', today);
    const html = render(results.map(r => r.feature === '_coverage'
        ? { ...r, reports: 8, metrics: '{"protocol_2":8}' } : r), today);
    assert.ok(html.includes('0.2.x</td><td>63'));
    assert.ok(!html.includes('其他</td><td>3'));
    assert.ok(html.includes('命令样本</span><strong>14</strong>'));
    for (const sql of [operationsSQL, dailySQL]) assert.match(sql, /LIMIT [0-9]+/);
    db.close();
});
test('post-authorization cache cannot grant other domains access or reveal truncated totals', async () => {
    let reads = 0;
    const env = {
        EMAIL_DOMAIN: 'hotelbyte.com',
        DB: {
            prepare: () => ({
                bind: () => ({
                    all: async () => {
                        reads++;
                        return { results: [] };
                    },
                }),
            }),
        },
    };
    const run = (email, path = '') =>
        worker.fetch(new Request('https://example.org/' + path), env, {
            access: { getIdentity: async () => ({ email }) },
        });
    assert.equal((await run('staff@hotelbyte.com')).status, 200);
    assert.equal((await run('staff@hotelbyte.com', '?mode=weighted')).status, 200);
    assert.equal((await run('staff@example.org')).status, 403);
    assert.equal(reads, 1);
    env.DB = {
        prepare: () => ({ bind: () => ({ all: async () => ({ results: new Array(3201) }) }) }),
    };
    assert.equal((await run('staff@hotelbyte.com')).status, 503);
});
test('diagnostics, legacy day labels and cost buckets', () => {
    const r = row('mission', {
        usage_unknown: 7,
        usage_le_10k: 8,
        approval_denied: 9,
        delay_1d: 1,
    });
    const html = render(
        [
            { ...r, reports: 5 },
            row('quality', { queue_drop: 23, lock_drop: 14, usage_error: 13, delay_0d: 1 }),
        ],
        today,
    );
    for (const label of [
        '66.7%',
        '队列丢弃次数为 23',
        '命令解析错误为 13',
        '<td>8</td>',
        '<td>7</td>',
    ])
        assert.ok(html.includes(label), label);
});

test('UI events stay in operations and outcome bands use observed denominators', () => {
    const rows = [
        row('ui_desktop_section', { attempts: 27, success: 20 }),
        row('ui_plugin_open', { attempts: 2 }),
        row('mission', { autonomy_scored: 10, qualified_without_nudge: 7, closure_scored: 100,
            outcome_rework_7d: 3, outcome_stable_7d: 5, outcome_trial: 73, outcome_sale: 4 }),
    ];
    const overview = render(rows, today, windowWith(''));
    assert.match(overview, /70.0%/);
    assert.match(overview, /37.5%/);
    assert.match(overview, />73<\/td><td>—/);
    assert.doesNotMatch(overview, /desktop_section/);
    const ops = render(rows, today, windowWith('view=ops'));
    assert.match(ops, /界面 · desktop_section/);
    assert.ok(ops.includes('Desktop</td><td>27</td><td>74.1%'));
    assert.ok(ops.includes('插件</td><td>—</td><td>—'));
    assert.doesNotMatch(ops, /plugin_open/);
});

test('private coverage uses received batches under sampling, excluding operations, old and invalid rows', () => {
    const rows = [
        { ...row('_coverage', { protocol_2: 9, basic: 8, business: 1, operations: 8, sampled: 6 }), reports: 9 },
        { ...row('_coverage', { protocol_1: 6, basic: 7 }, '2026-12-31'), reports: 6 }, // invalid
        { ...row('_coverage', { protocol_1: 6, basic: 6 }, '2026-12-30'), reports: 6 },
        { ...row('_coverage', { protocol_1: 100 }, '2026-01-01'), reports: 100 },
        row('task', { attempts: 12, estimate_attempts: 24 }),
    ];
    for (const query of ['', 'mode=weighted']) {
        const html = render(rows, today, windowWith(query));
        assert.match(html, /去重批次<\/span><strong>15<\/strong>/);
        assert.doesNotMatch(html, /协议|v[12] 占比/);
        assert.ok(html.includes('最近数据日</span><strong>' + today.slice(5)));
        assert.ok(html.includes('有上报的天数</span><strong>2 / 30'));
        assert.ok(html.includes('客户端版本分布不可用'));
        assert.match(html, /启用采样的批次<\/span><strong>40.0%/);
        assert.match(html, /命令动作与请求结果<\/td><td>8<\/td><td>53.3%<\/td><td>46.7%/);
        // Neither a small numerator nor its complementary total may be recovered.
        for (const label of ['业务里程碑', '基础功能与性能'])
            assert.ok(html.includes('<td>' + label + '</td><td>—</td><td>—</td><td>—</td>'));
        assert.match(html, /功能报告数<\/span><strong>1<\/strong>/);
        assert.doesNotMatch(html, /_coverage/);
    }
    assert.doesNotMatch(render(rows, today, windowWith('view=ops')), /接入与上报覆盖/);
});
test('reporting before rollout is unknown; no protocol labels, small sampling splits suppressed', () => {
    for (const rows of [[], [row('version', { attempts: 50 })], [row('_coverage', { protocol_1: 1 })]]) {
        const html = render(rows, today);
        assert.match(html, /去重批次不足 5/);
        assert.doesNotMatch(html, /协议 v1 占比/);
    }
    const html = render([{ ...row('_coverage', { protocol_1: 1, protocol_2: 9, sampled: 9 }), reports: 10 }], today);
    assert.doesNotMatch(html, /协议 v[12]/);
    assert.ok(html.includes('启用采样的批次</span><strong>—</strong>'));
});

test('daily delivery evidence is separate from commands, signoff and human effort', () => {
    const sample = row('delivery', {
        closures: 24, with_checks: 18, checks: 48, failed_checks: 6, recovered_commands: 5, reviews: 31,
    });
    const html = render([sample], today);
    assert.match(html, /自动整理复核材料/);
    assert.ok(html.includes('带检查记录的关单占比</span><strong>75.0%'));
    assert.ok(html.includes('检查非零退出占比</span><strong>12.5%'));
    assert.ok(html.includes('重试后通过的命令</span><strong>5<'));
    assert.ok(html.includes('日常复核展示次数</span><strong>31<'));
    assert.ok(html.includes('命令样本</span><strong>0<'));
    assert.ok(render([row('delivery', { closures: 9 })], today).includes('带检查记录的关单占比</span><strong>0.0%'));
    assert.ok(render([row('delivery', { reviews: 4 })], today).includes('日常复核展示次数</span><strong>—<'));
    assert.doesNotMatch(render([row('delivery', { attempts: 21 })], today), /自动整理复核材料/);
});
test('typed check verdicts exclude historic failures, suppress small partitions', () => {
    const report = (m) => render([{feature:'op_dod_check',reports:10,
        metrics:JSON.stringify({attempts:120,failure:109,...m})}], '2027-01-01',
        {start:'2027-01-01',end:'2027-01-01',period:'rolling',ops:true});
    assert.match(report({}),/暂无达到展示门槛的分类样本/);
    assert.match(report({request_ok:20,dod_ok:11,denied:6,request_error:5}),
        /dod check<\/td><td>31<\/td><td>11<\/td><td>9<\/td><td>6<\/td><td>5/);
    assert.match(report({request_ok:20,dod_ok:19}),/dod check<\/td><td>20<\/td><td>—/);
});
test('automatic hooks cannot mask the non-hook command rate', () => {
    const rows = [['hook',100,100],['done',10,6]].map(([feature,attempts,success]) =>
        ({feature,period:'2027-01-01',reports:1,metrics:JSON.stringify({attempts,success})}));
    assert.match(render(rows,'2027-01-01'), /非 Hook 命令.*60.0%/s);
});
