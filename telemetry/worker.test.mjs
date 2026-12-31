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
        if (i < 99) rows.push(...rows.map((r) => ({ ...r, feature: 'verify' })));
        const d = i === 0 ? yesterday.slice(0, 7) + '-01' : yesterday;
        await ingest(
            DB,
            { ...sample, rows, batch: i.toString(16).padStart(32, '0') },
            d,
            Date.parse(d) + 35000000,
        );
    }
    await maintain(DB, today);
    await maintain(DB, today);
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
    assert.doesNotMatch(page, /verify|estimate_attempts|digest/);
    await maintain(DB, new Date(Date.parse(today) + 95 * 86400000).toISOString().slice(0, 10));
    assert.equal(DB.prepare('SELECT count(*) n FROM receipts').first().n, 0);
    assert.equal(DB.prepare('SELECT count(*) n FROM totals WHERE length(period)=10').first().n, 0);
    assert.equal(DB.prepare('SELECT count(*) n FROM totals WHERE length(period)=7').first().n, 2);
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
