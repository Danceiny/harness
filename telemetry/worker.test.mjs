import test from 'node:test';
import assert from 'node:assert/strict';
import worker, { groups, ingest, maintain, limit } from './worker.mjs';
import { open } from './sqlite.mjs';
import { readFileSync } from 'node:fs';
import registry from './registry.json' with { type: 'json' };

const row = { feature: 'followup', metric: 'attempts', count: 1, dimension: 'all', value: 'all' };
const sample = { schema: 1, batch: 'b'.repeat(32), rate: 5000, detail_rate: 2000, rows: [row] };
const token = 'test-'.repeat(8);
function setup(t, options = {}) {
    const DB = open(':memory:');
    t.after(() => DB.close());
    const env = { DB, ADMIN_TOKEN: token, COLLECT: 'on', PUBLIC_MONTHS: 'on', ...options };
    return {
        DB,
        call: (path, body, auth = false) =>
            worker.fetch(
                new Request('https://example.invalid' + path, {
                    method: body === undefined ? 'GET' : 'POST',
                    body: body === undefined ? undefined : JSON.stringify(body),
                    headers: {
                        'Content-Type': 'application/json',
                        Authorization: auth ? 'Bearer ' + token : '',
                    },
                }),
                env,
            ),
    };
}
const path = '/v1/aggregates';

test('CLI command families must have a registered feature', () => {
    const cli = readFileSync(new URL('../rust/command-line.txt', import.meta.url), 'utf8').trim();
    for (const line of cli.split('\n')) {
        const family = line.split(/\s/)[0];
        if (family === 'telemetry') continue; // Consent controls never count themselves.
        assert.ok(registry.features.includes(family), line);
    }
});

test('exact schema rejects private fields, cross joins, unbounded payloads and duplicate metrics', async (t) => {
    const { call, DB } = setup(t);
    for (const bad of [
        null,
        {},
        { ...sample, session: 'secret' },
        { ...sample, rate: 0 },
        { ...sample, detail_rate: 10001 },
        { ...sample, batch: '../' },
        { ...sample, rows: [row, row] },
        { ...sample, rows: Array(257).fill(row) },
        {
            ...sample,
            rows: [
                { ...row, dimension: 'os', value: 'macos' },
                { ...row, dimension: 'host', value: 'cli' },
            ],
        },
        ...[
            { id: 'sensitive' },
            { feature: 'x/api' },
            { count: -1 },
            { value: 'project' },
            { metric: 'hello' },
            { dimension: 'constructor' },
            { dimension: 'host', value: 'email' },
            { count: 1.1 },
            { count: 1000001 },
            { value: 'x'.repeat(limit) },
        ].map((mod) => ({ ...sample, rows: [{ ...row, ...mod }] })),
    ]) {
        assert.equal((await call(path, bad)).status, 400);
    }
    assert.equal(DB.prepare('SELECT count(*) n FROM receipts').first().n, 0);
    assert.equal((await setup(t, { COLLECT: 'off' }).call(path, sample)).status, 503);
    assert.equal(
        groups({ ...sample, detail_rate: 0, rows: [{ ...row, dimension: 'os', value: 'linux' }] }),
        null,
    );
});

test('idempotent and additive aggregate SQL separates observed, estimated and diagnostic counters', async (t) => {
    const { call, DB } = setup(t);
    for (const batch of [sample.batch, sample.batch, '1'.repeat(32)]) {
        const response = await call(path, {
            ...sample,
            batch,
            rows: [row, { ...row, dimension: 'version', value: '0.2' }],
        });
        assert.equal(response.status, 200);
        assert.ok((await response.json()).rate > 0);
    }
    const { results } = DB.prepare('SELECT * FROM totals ORDER BY dimension').all();
    assert.equal(results.length, 2);
    assert.equal(results[0].reports, 2);
    assert.deepEqual(JSON.parse(results[0].metrics), { attempts: 2, estimate_attempts: 4 });
    assert.deepEqual(JSON.parse(results[1].metrics), { attempts: 2 });
    assert.equal(DB.prepare('SELECT requests FROM budget').first().requests, 2);
    assert.ok(!JSON.stringify(DB.prepare('SELECT * FROM receipts').all()).includes(sample.batch));
    assert.equal((await call('/admin/report')).status, 403);
    assert.match(await (await call('/admin/report', undefined, true)).text(), /estimate_attempts/);
    assert.equal((await call('/admin/drafts')).status, 403);
});

test('v2 dates distinct observation and arrival days; retries never count twice', async (t) => {
    const { DB } = setup(t);
    const epoch = day => Date.parse(day) / 86400000;
    const send = (data, received) => ingest(DB, data, received, Date.parse(received));
    const data = { ...sample, schema: 2, day: epoch('2026-12-31') };
    for (const day of [null, '2026-12-31', data.day + 1.1, data.day + 2, data.day - 7, -1]) {
        assert.equal((await send({ ...data, day }, '2027-01-01')).status, 400);
    }
    for (const bad of [{ ...sample, day: data.day }, { ...sample, schema: 2 }, { ...data, ts: 1 }])
        assert.equal((await send(bad, '2027-01-01')).status, 400);
    assert.equal(DB.prepare('SELECT count(*) n FROM receipts').first().n, 0);
    assert.equal((await send(data, '2027-01-01')).status, 200);
    // First request of the new day, before that date has a budget row.
    assert.equal((await send(data, '2027-01-02')).status, 200);
    assert.equal(DB.prepare('SELECT day FROM receipts').first().day, '2027-01-01');
    assert.equal(DB.prepare('SELECT day FROM budget').first().day, '2027-01-01');
    const observed = DB.prepare('SELECT * FROM totals').first();
    assert.equal(observed.period, '2026-12-31');
    assert.equal(observed.reports, 1);
    assert.deepEqual(JSON.parse(observed.metrics), { attempts: 1, estimate_attempts: 2, delay_1d: 1 });
    await maintain(DB, '2027-01-07');
    assert.equal(DB.prepare("SELECT COUNT(*) n FROM snapshots WHERE month='2026-12'").first().n, 0);
    const later = { ...data, rate: 10000, batch: 'c'.repeat(32) };
    assert.equal((await send(later, '2027-01-07')).status, 200);
    await maintain(DB, '2027-01-08');
    const month = DB.prepare("SELECT * FROM totals WHERE period='2026-12'").first();
    assert.equal(month.reports, 2);
    assert.deepEqual(JSON.parse(month.metrics), {
        attempts: 2, estimate_attempts: 3, delay_1d: 1, delay_2_7d: 1,
    });
    assert.equal((await send(later, '2027-01-08')).status, 400);
    const today = { ...data, day: epoch('2027-01-08'), batch: 'd'.repeat(32) };
    assert.equal((await send(today, '2027-01-08')).status, 200);
    assert.equal(JSON.parse(DB.prepare("SELECT metrics FROM totals WHERE period='2027-01-08'").first().metrics).delay_0d, 1);
});

test('upgrade invalidates early drafts while keeping approved snapshots immutable', async (t) => {
    for (const approved of [0, 1]) {
        const { DB } = setup(t);
        DB.prepare('INSERT INTO snapshots VALUES(?,?,?,?)').bind('2026-12', 'digest', 'body', approved).run();
        const batch = { ...sample, schema: 2, day: Date.parse('2026-12-31') / 86400000 };
        for (let i = 0; i < 2; i++) {
            assert.equal((await ingest(DB, batch, '2027-01-02', Date.parse('2027-01-02'))).status, 200);
        }
        const draft = DB.prepare("SELECT body FROM snapshots WHERE month='2026-12'").first();
        assert.equal(draft?.body, approved ? 'body' : undefined);
        await maintain(DB, '2027-01-08');
        assert.equal(DB.prepare("SELECT reports FROM totals WHERE period='2026-12'").first().reports, 1);
    }
});

test('operation and outcome families never accept diagnostic dimensions', () => {
    for (const feature of ['mission', 'quality', 'op_archive_check', 'ui_desktop_section']) {
        const rows = [{ ...row, feature }];
        assert.ok(groups({ ...sample, rows }));
        assert.equal(groups({ ...sample, rows: [{ ...rows[0], dimension:'os', value:'linux' }] }), null);
    }
});

test('quota stop does not consume a receipt or reapply an old batch', async (t) => {
    const { call, DB } = setup(t);
    await call(path, sample);
    DB.prepare('UPDATE budget SET writes=80000').run();
    assert.equal((await call(path, sample)).status, 200);
    assert.equal((await call(path, { ...sample, batch: '3'.repeat(32) })).status, 429);
    assert.equal(DB.prepare('SELECT count(*) n FROM receipts').first().n, 1);
    assert.equal(DB.prepare('SELECT reports FROM totals').first().reports, 1);
});

test('failed batch rolls back dedup and counter mutations', async (t) => {
    const { call, DB } = setup(t);
    DB.prepare('DROP TABLE totals').run();
    assert.equal((await call(path, sample)).status, 503);
    assert.equal(DB.prepare('SELECT count(*) n FROM receipts').first().n, 0);
});

test('monthly rollup, complementary suppression, digest-bound publication and expiry', async (t) => {
    const { call, DB } = setup(t);
    const today = new Date().toISOString().slice(0, 10);
    const yesterday = new Date(Date.parse(today.slice(0, 7) + '-01') - 86400000)
        .toISOString()
        .slice(0, 10);
    for (let i = 0; i < 100; i++) {
        const rows = [
            { ...row, count: 10 },
            { ...row, metric: 'success', count: 8 },
            { ...row, metric: 'failure', count: 2 },
        ];
        rows.push(...rows.map((r) => ({ ...r, feature: 'op_archive_check' })));
        if (i < 99) rows.push(...rows.slice(0, 3).map((r) => ({ ...r, feature: 'verify' })));
        const d = i === 0 ? yesterday.slice(0, 7) + '-01' : yesterday;
        await ingest(
            DB,
            { ...sample, rows, batch: i.toString(16).padStart(32, '0') },
            d,
            Date.parse(d) + 35000000,
        );
    }
    const settled = today.slice(0, 7) + '-08';
    await maintain(DB, settled);
    await maintain(DB, settled);
    const totals = DB.prepare(
        "SELECT * FROM totals WHERE length(period)=7 AND feature='followup'",
    ).first();
    assert.equal(totals.reports, 100);
    assert.equal(JSON.parse(totals.metrics).success, 800);
    const [draft] = await (await call('/admin/drafts', undefined, true)).json();
    assert.equal(JSON.parse(draft.body).items.length, 1);
    assert.doesNotMatch(await (await call('/')).text(), /followup/);
    const approval = { month: draft.month, digest: draft.digest };
    assert.equal((await call('/admin/approve', approval)).status, 403);
    assert.equal(
        (await call('/admin/approve', { ...approval, digest: 'f'.repeat(64) }, true)).status,
        409,
    );
    assert.equal((await call('/admin/approve', approval, true)).status, 200);
    const page = await (await call('/')).text();
    assert.match(page, /followup/);
    assert.doesNotMatch(page, /op_archive_check|verify|estimate_attempts|digest/);
    await maintain(DB, new Date(Date.parse(today) + 95 * 86400000).toISOString().slice(0, 10));
    assert.equal(DB.prepare('SELECT count(*) n FROM receipts').first().n, 0);
    assert.equal(DB.prepare('SELECT count(*) n FROM totals WHERE length(period)=10').first().n, 0);
    assert.equal(DB.prepare('SELECT count(*) n FROM totals WHERE length(period)=7').first().n, 3);
    await maintain(DB, new Date(Date.parse(today) + 800 * 86400000).toISOString().slice(0, 10));
    assert.equal(DB.prepare('SELECT count(*) n FROM totals').first().n, 0);
    assert.equal(DB.prepare('SELECT count(*) n FROM snapshots WHERE approved=1').first().n, 0);
});

test('enterprise service has no public endpoint or approval path', async (t) => {
    const { call } = setup(t, { PUBLIC_MONTHS: 'off' });
    assert.equal((await call('/')).status, 404);
    assert.equal((await call('/admin/approve', {}, true)).status, 404);
});

test('reduce diagnostic rate before core rate, keep observation and estimate distinct', async (t) => {
    const { DB } = setup(t);
    const day = '2026-01-01',
        now = Date.parse(day) + 43200000;
    DB.prepare('INSERT INTO budget VALUES(?,60000,1000)').bind(day).run();
    const first = await (await ingest(DB, sample, day, now)).json();
    assert.deepEqual(first, { rate: 5000, detail_rate: 0 });
    const second = await (
        await ingest(DB, { ...sample, detail_rate: 0, batch: 'f'.repeat(32) }, day, now)
    ).json();
    assert.ok(second.rate > 0 && second.rate < 5000);
    assert.equal(second.detail_rate, 0);
});

test('dashboard keeps command and local lookup P95 separate', async t => {
    const { call } = setup(t);
    const rows = [['lookup_le_10ms',19], ['lookup_gt_5s',1], ['latency_gt_10000',20]]
        .map(([metric,count]) => ({...row,metric,count}));
    assert.equal((await call(path, {...sample,rows})).status,200);
    const html = await (await call('/admin/report',undefined,true)).text();
    assert.match(html,/≤10 ms/);
    assert.match(html,/&gt;10 s/);
    assert.doesNotMatch(html,/\/v1\/aggregates|Bearer/);
});

test('private trial requires an active 30-day window and a separate write key', async t => {
    const DB = open(':memory:');
    t.after(() => DB.close());
    const key = '1'.repeat(64);
    const current = Math.floor(Date.now() / 1000);
    const env = { DB, ADMIN_TOKEN: token, INGEST_KEY: key, COLLECT: 'on',
        PUBLIC_MONTHS: 'on', TRIAL: 'on', TRIAL_START: current };
    const post = auth => worker.fetch(new Request('https://example.invalid' + path, {
        method:'POST', body:JSON.stringify(sample),
        headers:{'Content-Type':'application/json', Authorization:'Bearer ' + auth}
    }),env);
    assert.equal((await post(token)).status,403);
    assert.equal((await post(key)).status,200);
    for (const v of [0,current+3600,current-30*86400,'bad']) {
        env.TRIAL_START=v;
        assert.equal((await post(key)).status,403);
    }
    for (const route of ['/','/admin/drafts','/admin/approve'])
        assert.equal((await worker.fetch(new Request('https://example.invalid'+route),env)).status,404);
});

function organization(t) {
    const { DB } = setup(t);
    const env = {
        DB, ORGANIZATION: 'on', COLLECT: 'on', AGGREGATE_ONLY: 'on',
        ADMIN_TOKEN: 'a'.repeat(64), INGEST_KEY: 'b'.repeat(64),
        ORG_START: String(Math.floor(Date.now()/1000) - 40 * 86400),
        // A migrated org stays private and runs beyond the former trial.
        TRIAL: 'on', TRIAL_START: '1', PUBLIC_MONTHS: 'on',
    };
    const call = (route, key, body) => worker.fetch(
        new Request('https://example.invalid' + route, {
            method: body ? 'POST' : 'GET',
            body: body ? JSON.stringify(body) : undefined,
            headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + key },
        }),
        env,
    );
    return { env, call };
}

test('organization mode stays private beyond day 30 and separates credentials', async t => {
    const { env, call } = organization(t);
    const { ADMIN_TOKEN: admin, INGEST_KEY: key } = env;
    assert.equal((await call(path, admin, sample)).status, 403);
    assert.equal((await call(path, '', sample)).status, 403);
    for (const route of ['/admin/report','/admin/summary']) {
        assert.equal((await call(route, key)).status, 403);
        assert.equal((await call(route, admin)).status, 200);
    }
    for (const route of ['/','/admin/approve','/admin/drafts'])
        assert.equal((await call(route, admin, route === '/admin/approve' ? {} : null)).status, 404);
    const mixed = { ...sample, rows: [row, { ...row, dimension: 'os', value: 'macos' }] };
    assert.equal((await call(path, key, mixed)).status, 400);
    assert.equal(env.DB.prepare('SELECT count(*) n FROM receipts').first().n, 0);
    const ack = await call(path, key, sample);
    assert.equal(ack.status, 200);
    assert.equal((await ack.json()).detail_rate, 0);
    env.COLLECT = 'off';
    assert.equal((await call(path, key, sample)).status, 503);
    env.COLLECT = 'on';
    for (const invalid of ['', 'short', 'z'.repeat(64), key, key.toUpperCase()]) {
        env.ADMIN_TOKEN = invalid;
        assert.equal((await call(path, key, sample)).status, 403);
        assert.equal((await call('/admin/report', invalid)).status, 403);
    }
    env.ADMIN_TOKEN = admin;
    env.INGEST_KEY = 'z'.repeat(64);
    assert.equal((await call(path, env.INGEST_KEY, sample)).status, 403);
});

test('organization summary distinguishes missing, expired and observed UTC days', async t => {
    const { env, call } = organization(t);
    const summary = async () => (await call('/admin/summary', env.ADMIN_TOKEN)).json();
    const first = (await summary()).first_30_days;
    assert.equal(first.status, 'empty');
    assert.equal(first.missing_days.length, 30);
    assert.equal(first.closed, true);
    const insert = (period, dimension, count) => env.DB.prepare(
        'INSERT INTO totals VALUES(?,?,?,?,?,?)',
    ).bind(period, 'followup', dimension, dimension === 'all' ? 'all' : 'cli', 2,
        JSON.stringify({ attempts: count, estimate_attempts: 2 * count })).run();
    insert(first.start, 'all', 6);
    insert(first.end, 'all', 4);
    insert(first.end, 'host', 33);
    insert(first.end.slice(0,7), 'all', 999);
    assert.equal((await call(path, env.INGEST_KEY, sample)).status, 200);
    const data = await summary();
    assert.equal(data.first_30_days.days_with_data, 2);
    assert.equal(data.first_30_days.missing_days.length, 28);
    assert.deepEqual(data.first_30_days.features, [
        { feature: 'followup', reports: 4, days_with_data: 2, counts: { attempts: 10 } },
    ]);
    assert.equal(data.rolling_30_days.features[0].counts.attempts, 5);
    assert.equal(data.rolling_30_days.closed, false);
    assert.doesNotMatch(JSON.stringify(data), /estimate_|digest|batch|claim|Bearer/);
    env.ORG_START = '1';
    assert.equal((await summary()).first_30_days.status, 'expired');
    env.ORG_START = String(Math.floor(Date.now()/1000) - 86400);
    const recent = await summary();
    assert.equal(recent.first_30_days.elapsed_days, 2);
    assert.equal(recent.first_30_days.missing_days.length, 1);
    assert.equal(recent.rolling_30_days.end, recent.as_of_utc);
    env.ORG_START = String(Math.floor(Date.now()/1000) + 2 * 86400);
    assert.equal((await summary()).first_30_days.status, 'scheduled');
    for (const invalid of [env.ORG_START, 0, undefined, 'bad', '9'.repeat(20)]) {
        env.ORG_START = invalid;
        assert.equal((await call(path, env.INGEST_KEY, sample)).status, 403);
    }
    assert.equal((await call('/admin/summary', env.ADMIN_TOKEN)).status, 503);
});

test('organization coverage counts only distinct accepted batches, not rows, people or estimates', async t => {
    const { env, call } = organization(t);
    const send = body => call(path, env.INGEST_KEY, body);
    const query = env.DB.prepare("SELECT * FROM totals WHERE feature='_coverage' ORDER BY period");
    const batch = {
        ...sample,
        rows: [
            { ...row, count: 500 }, { ...row, metric: 'success', count: 500 },
            { ...row, feature: 'ui_orca_notes' }, { ...row, feature: 'ui_desktop_select' },
            { ...row, feature: 'mission', metric: 'outcome_sale' },
            { ...row, feature: 'mission', metric: 'outcome_human_1_15m' },
            { ...row, feature: 'mission', metric: 'task_closed' },
            { ...row, metric: 'request_error' },
        ],
    };
    assert.equal((await send({ ...sample, rows: [{ ...row, feature: '_coverage' }] })).status, 400);
    assert.equal((await send({ ...sample, rows: [{ ...row, metric: 'protocol_2' }] })).status, 400);
    for (let i = 0; i < 2; i++) assert.equal((await send(batch)).status, 200);
    const first = query.first();
    assert.equal(first.reports, 1);
    assert.deepEqual(JSON.parse(first.metrics), {
        protocol_1: 1, sampled: 1, basic: 1, operations: 1, mission: 1, business: 1, effort: 1, surfaces: 1,
    });
    const day = Math.floor(Date.now() / 86400000) - 1;
    const delayed = { ...sample, batch: 'f'.repeat(32), schema: 2, rate: 10000, day,
        rows: [{ ...row, feature: 'op_task_new' }, { ...row, feature: 'quality', metric: 'queue_drop' }] };
    assert.equal((await send(delayed)).status, 200);
    const all = query.all().results;
    assert.equal(all.length, 2);
    assert.equal(all[0].period, new Date(day * 86400000).toISOString().slice(0, 10));
    assert.deepEqual(JSON.parse(all[0].metrics), { protocol_2: 1, operations: 1 });
    assert.doesNotMatch(await (await call('/admin/report', env.ADMIN_TOKEN)).text(), /_coverage|protocol_1/);
    assert.doesNotMatch(await (await call('/admin/summary', env.ADMIN_TOKEN)).text(), /_coverage|protocol_1/);
});

test('organization coverage consumes the same quota and claim, with no extra ordinary collector rows', async t => {
    const { DB, call } = setup(t);
    assert.equal((await call(path, sample)).status, 200);
    assert.equal(DB.prepare('SELECT COUNT(*) AS n FROM totals').first().n, 1);
    assert.equal(DB.prepare('SELECT writes FROM budget').first().writes, 6);
    const org = organization(t);
    const send = body => org.call(path, org.env.INGEST_KEY, body);
    assert.equal((await send(sample)).status, 200);
    assert.equal(org.env.DB.prepare('SELECT writes FROM budget').first().writes, 7);
    org.env.DB.prepare('UPDATE budget SET writes=79994').run();
    assert.equal((await send({ ...sample, batch: 'a'.repeat(32) })).status, 429);
    assert.equal(org.env.DB.prepare("SELECT reports FROM totals WHERE feature='_coverage'").first().reports, 1);
    assert.equal(org.env.DB.prepare('SELECT COUNT(*) AS n FROM receipts').first().n, 1);
});

test('automatic delivery aggregates remain private, dated and idempotent', async t => {
    const { env, call } = organization(t);
    const counts = {
        closures: 5, with_checks: 4, checks: 7, failed_checks: 3, recovered_commands: 2, reviews: 1,
    };
    const rows = Object.entries(counts).map(([metric, count]) => ({ ...row, feature: 'delivery', metric, count }));
    const body = { ...sample, schema: 2, day: Math.floor(Date.now()/86400000), rows };
    assert.equal(groups({ ...sample, rows }), null);
    for (const patch of [{ feature: 'task' }, { dimension: 'host', value: 'cli' }, { task: 'private' }]) {
        assert.equal(groups({ ...body, rows: [{ ...rows[0], ...patch }] }), null);
    }
    for (let i = 0; i < 2; i++) assert.equal((await call(path, env.INGEST_KEY, body)).status, 200);
    const stats = (await (await call('/admin/summary', env.ADMIN_TOKEN)).json()).rolling_30_days;
    const coverage = env.DB.prepare("SELECT metrics FROM totals WHERE feature='_coverage'").first();
    assert.deepEqual(JSON.parse(coverage.metrics), { mission: 1, sampled: 1, protocol_2: 1 });
    assert.deepEqual(stats.features, [{ feature: 'delivery', reports: 1, days_with_data: 1, counts }]);
});
