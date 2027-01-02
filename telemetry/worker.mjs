// Only coarse registered counters cross this boundary. Never log request data.
import registry from './registry.json' with { type: 'json' };

const categories = new Map([
    ['all', ['all']],
    ['os', ['macos', 'linux', 'windows', 'other']],
    ['host', ['codex', 'claude', 'opencode', 'orca', 'cli', 'desktop', 'other']],
    ['version', ['0.2', 'other']],
]);
const integer = (n, min, max) => Number.isSafeInteger(n) && min <= n && n <= max;
const exact = (o, keys) =>
    o &&
    typeof o === 'object' &&
    !Array.isArray(o) &&
    Object.keys(o).length === keys.length &&
    keys.every((k) => Object.hasOwn(o, k));
export const limit = 65536;
const jsonHeaders = { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' };
const json = (body, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: jsonHeaders });
const error = (status) => json({ error: status }, status);
const sha = async (s) =>
    Array.from(
        new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(s))),
        (x) => x.toString(16).padStart(2, '0'),
    ).join('');
const stamp = (date) => date.toISOString().slice(0, 10);
const before = (day, n) => stamp(new Date(Date.parse(day) - 86400000 * n));
function priorMonth(day, n = 1) {
    const date = new Date(day);
    date.setUTCMonth(date.getUTCMonth() - n, 1);
    return stamp(date).slice(0, 7);
}

// Keep fine-grained actions and outcome summaries out of breakdowns
// and public releases, even where the public sample threshold is met.
// The reserved server group is not in the client registry. Each metric is
// a marginal presence bit per received batch, never a category combination.
export const coverageKey = '_coverage';
const business = new Set([
    'outcome_idea', 'outcome_delivered', 'outcome_trial', 'outcome_sale', 'outcome_feedback_applied',
]);
function signal({ feature, metric }) {
    if (feature.startsWith('ui_')) return 'surfaces';
    if (business.has(metric)) return 'business';
    if (metric.startsWith('outcome_human_')) return 'effort';
    if (feature === 'delivery' || feature === 'mission' || metric.startsWith('outcome_')) return 'mission';
    if (feature.startsWith('op_') || feature === 'quality' ||
        metric === 'request_ok' || metric === 'request_error') return 'operations';
    return 'basic';
}
function batchCoverage(data) {
    const metrics = { ['protocol_' + data.schema]: 1 };
    if (data.rate < 10000) metrics.sampled = 1;
    for (const row of data.rows) metrics[signal(row)] = 1;
    return { feature: coverageKey, dimension: 'all', value: 'all', metrics };
}
const privateFeature = (f) => f === coverageKey || f.startsWith('op_') || f.startsWith('ui_') || f === 'mission' || f === 'quality' || f === 'delivery';
const deliverySignals = new Set(['closures', 'with_checks', 'checks', 'failed_checks', 'recovered_commands', 'reviews']);
const fields = ['schema', 'batch', 'rate', 'detail_rate', 'rows'];
export function groups(data) {
    if (
        !(data?.schema === 1 && exact(data, fields) ||
          data?.schema === 2 && exact(data, [...fields, 'day']) && integer(data.day, 0, 2932896)) ||
        typeof data.batch !== 'string' ||
        !/^[a-f0-9]{32}$/.test(data.batch) ||
        !integer(data.rate, 1, 10000) ||
        !integer(data.detail_rate, 0, 10000) ||
        !Array.isArray(data.rows) ||
        !integer(data.rows.length, 1, 256)
    )
        return null;
    const map = new Map();
    let detail;
    for (const row of data.rows) {
        if (!exact(row, ['feature', 'metric', 'dimension', 'value', 'count'])) return null;
        const { feature, metric, dimension, value, count } = row;
        if (
            feature === coverageKey || !registry.features.includes(feature) ||
            !registry.metrics.includes(metric) ||
            (deliverySignals.has(metric) && (feature !== 'delivery' || data.schema !== 2)) ||
            !categories.get(dimension)?.includes(value) ||
            !integer(count, 1, 1000000)
        )
            return null;
        const base = dimension === 'all';
        if (!base) {
            if (privateFeature(feature)) return null;
            if (!data.detail_rate || (detail && detail !== dimension)) return null;
            detail = dimension;
        }
        const key = [feature, dimension, value].join('/');
        if (!map.has(key)) map.set(key, { feature, dimension, value, metrics: {} });
        const m = map.get(key).metrics;
        if (Object.hasOwn(m, metric)) return null;
        // Counts remain observations. Only base metrics are extrapolated.
        m[metric] = count;
        if (base) m['estimate_' + metric] = (count * 10000) / data.rate;
    }
    return [...map.values()];
}

// One row per feature/group. The insert and receipt are in the same D1
// transaction. A retry has a new server claim and cannot increment counts.
const upsert = `
INSERT INTO totals(period,feature,dimension,category,reports,metrics)
SELECT ?, g.value->>'feature', g.value->>'dimension', g.value->>'value', 1, g.value->'metrics'
FROM json_each(?) g WHERE EXISTS (SELECT 1 FROM receipts WHERE digest=? AND claim=?)
ON CONFLICT(period,feature,dimension,category) DO UPDATE SET
reports=reports+1, metrics=(SELECT json_group_object(k,n) FROM (
  SELECT key k,sum(value) n FROM (
    SELECT key,value FROM json_each(totals.metrics)
    UNION ALL SELECT key,value FROM json_each(excluded.metrics)
  ) GROUP BY key
))`;

export async function ingest(db, data, day, now, aggregateOnly = false, firstDay = 0, organization = false, budget = 80000) {
    const rows = groups(data);
    if (!rows || (aggregateOnly && rows.some((r) => r.dimension !== 'all'))) return error(400);
    // Attribute v2 counters to the observation day. Charge quota and
    // expire receipts by arrival date, including on cross-month retries.
    let period = day;
    if (data.schema === 2) {
        const delay = Date.parse(day) / 86400000 - data.day;
        if (!integer(delay, 0, 7) || data.day < firstDay) return error(400);
        period = before(day, delay);
        const key = delay > 1 ? 'delay_2_7d' : 'delay_' + delay + 'd';
        for (const row of rows) row.metrics[key] = 1;
    }
    // The same atomic claim gates both normal rows and coverage. Include
    // the extra group in the budget (and any late month repair) below.
    if (organization) rows.push(batchCoverage(data));
    const digest = await sha(data.batch);
    const claim = crypto.randomUUID();
    // Reserve for receipt, receipt index, expiration and budget update.
    // A v1 receiver may have already finalized this month on the first.
    // Backfill its aggregate in the same transaction and invalidate a
    // pending review. Never change an already published snapshot.
    const month = period.slice(0, 7);
    const legacyRollup = month !== day.slice(0, 7) &&
        await db.prepare('SELECT 1 FROM snapshots WHERE month=?').bind(month).first();
    const cost = rows.length + 5 + (legacyRollup ? rows.length + 1 : 0);
    const statements = [
        db
            .prepare(
                `INSERT OR IGNORE INTO receipts(digest,claim,day)
      SELECT ?,?,? WHERE COALESCE((SELECT writes FROM budget WHERE day=?),0)+? <= ?`,
            )
            .bind(digest, claim, day, day, cost, budget),
        db.prepare(upsert).bind(period, JSON.stringify(rows), digest, claim),
        db
            .prepare(
                `INSERT INTO budget(day,writes,requests)
      SELECT ?,?,1 WHERE EXISTS (SELECT 1 FROM receipts WHERE digest=? AND claim=?)
      ON CONFLICT(day) DO UPDATE SET writes=writes+excluded.writes,requests=requests+1`,
            )
            .bind(day, cost, digest, claim),
        db
            .prepare(
                `SELECT writes, requests, EXISTS(SELECT 1 FROM receipts WHERE digest=?) AS seen
      FROM (SELECT 1) LEFT JOIN budget ON day=?`,
            )
            .bind(digest, day),
    ];
    if (legacyRollup) {
        statements.push(
            db.prepare(upsert).bind(month, JSON.stringify(rows), digest, claim),
            db.prepare(`DELETE FROM snapshots WHERE month=? AND approved=0
                AND EXISTS (SELECT 1 FROM receipts WHERE digest=? AND claim=?)`)
                .bind(month, digest, claim),
        );
    }
    const result = (await db.batch(statements))[3].results[0];
    if (!result?.seen) return error(429);
    const elapsed = Math.max(1 / 24, (now - Date.parse(day)) / 86400000);
    const pressure = Math.max(result.writes ?? 0, result.requests ?? 0) / (elapsed * budget);
    // Guidance only. Request quota includes rejected requests and other routes.
    const factor = pressure > 1 && (aggregateOnly || !data.detail_rate) ? 1 / pressure : pressure < 0.7 ? 1.2 : 1;
    const rate = Math.min(
        10000,
        Math.max(1, factor > 1 ? Math.ceil(data.rate * factor) : Math.floor(data.rate * factor)),
    );
    const detail_rate = aggregateOnly || pressure >= 0.85 ? 0 : pressure > 0.5 ? 2000 : 10000;
    return json({ rate, detail_rate });
}

async function read(req) {
    if (
        !/^application\/json(?:;|$)/i.test(req.headers.get('content-type') || '') ||
        !req.body ||
        Number(req.headers.get('content-length')) > limit
    )
        return null;
    const reader = req.body.getReader();
    const decoder = new TextDecoder('utf-8', { fatal: true });
    let size = 0,
        text = '';
    try {
        for (;;) {
            const { done, value } = await reader.read();
            if (done) break;
            size += value.length;
            if (size > limit) {
                await reader.cancel();
                return null;
            }
            text += decoder.decode(value, { stream: true });
        }
        return JSON.parse(text + decoder.decode());
    } catch {
        return null;
    }
}

// Months and days have different ISO lengths. Never sum a month twice.
const rollup = `INSERT INTO totals(period,feature,dimension,category,reports,metrics)
  WITH days AS (
    SELECT * FROM totals WHERE period BETWEEN ? AND ?
  ), observations AS (
    SELECT feature,dimension,category,sum(reports) AS reports
    FROM days GROUP BY feature,dimension,category
  ), sums AS (
    SELECT feature,dimension,category,j.key AS k,sum(j.value) AS n
    FROM days,json_each(days.metrics) j GROUP BY feature,dimension,category,j.key
  )
  SELECT ?,feature,dimension,category,reports,json_group_object(k,n)
  FROM sums JOIN observations USING(feature,dimension,category)
  GROUP BY feature,dimension,category,reports
  ON CONFLICT(period,feature,dimension,category) DO UPDATE
  SET reports=excluded.reports, metrics=excluded.metrics`;

export async function maintain(db, day) {
    const oldest = priorMonth(day, 24);
    await db.batch([
        db.prepare('DELETE FROM receipts WHERE day < ?').bind(before(day, 7)),
        db.prepare('DELETE FROM budget WHERE day < ?').bind(before(day, 89)),
        db
            .prepare(
                'DELETE FROM totals WHERE (length(period)=10 AND period<?) OR (length(period)=7 AND period<?)',
            )
            .bind(before(day, 89), oldest),
        db.prepare('DELETE FROM snapshots WHERE month < ?').bind(oldest),
    ]);
    // The prior month becomes immutable on the eighth UTC day, once
    // even the final day is outside the accepted seven-day backfill.
    const month = priorMonth(before(day, 7));
    if (await db.prepare('SELECT 1 FROM snapshots WHERE month=?').bind(month).first()) return;
    const start = month + '-01',
        end = month + '-31';
    await db.prepare(rollup).bind(start, end, month).run();
    const { results } = await db
        .prepare(
            `SELECT feature,reports,metrics FROM totals
    WHERE period=? AND dimension='all' AND reports>=100 ORDER BY feature`,
        )
        .bind(month)
        .all();
    // No release of low counts, breakdowns, exact counts or complementary totals.
    // Reports are not people. Human review is mandatory even above threshold.
    const items = [];
    for (const r of results) {
        if (privateFeature(r.feature)) continue;
        const { attempts, success, failure } = JSON.parse(r.metrics);
        if (attempts === success + failure && success >= 20 && failure >= 20 && attempts >= 100) {
            items.push({
                feature: r.feature,
                sampled_success_pct: Math.round((success / attempts) * 100),
            });
        }
    }
    const body = JSON.stringify({ month, items });
    await db
        .prepare('INSERT OR IGNORE INTO snapshots(month,digest,body) VALUES(?,?,?)')
        .bind(month, await sha(body), body)
        .run();
}

export function percentile(metrics, prefix, buckets) {
    const counts = buckets.map(([name]) => metrics[prefix + name] || 0);
    const total = counts.reduce((sum, value) => sum + value, 0);
    if (!total) return '—';
    let cumulative = 0;
    return buckets[counts.findIndex(value => (cumulative += value) >= total * .95)][1];
}
const durations = [['le_100','≤100 ms'],['le_500','≤500 ms'],['le_1000','≤1 s'],['le_2000','≤2 s'],['le_3000','≤3 s'],['le_5000','≤5 s'],['le_10000','≤10 s'],['gt_10000','>10 s']];
const lookups = [['le_1ms','≤1 ms'],['le_5ms','≤5 ms'],['le_10ms','≤10 ms'],['le_100ms','≤100 ms'],['le_1s','≤1 s'],['le_2s','≤2 s'],['le_3s','≤3 s'],['le_5s','≤5 s'],['gt_5s','>5 s']];

const html = (title, rows) => {
    const escape = (s) =>
        String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
    const fields = Object.keys(rows[0] || {}).filter(k => k !== 'counters');
    const card = row => {
        const pct = row.sampled_success_pct;
        const stat = (label, value) => '<div><dt>' + escape(label.replaceAll('_',' ')) +
            '</dt><dd>' + escape(value) + '</dd></div>';
        const heading = '<h2>' + escape(row.feature) + '</h2><time>' + escape(row.month || row.period) + '</time>';
        const content = pct !== undefined
            ? '<strong>' + escape(pct) + '%</strong> observed command success' +
              '<div class="bar"><i style="width:' + Number(pct) + '%"></i></div>'
            : '<dl>' + fields.filter(k => k !== 'feature' && k !== 'period').map(k => stat(k,row[k])).join('') +
              '</dl><details><summary>Observed counters &amp; weighted estimates</summary><pre>' +
              escape(JSON.stringify(JSON.parse(row.counters),null,2)) + '</pre></details>';
        return '<article><header>' + heading + '</header>' + content + '</article>';
    };
    return new Response(
        `<!doctype html><html lang="en"><meta charset=utf-8>
  <meta name="viewport" content="width=device-width,initial-scale=1"><title>Harness · ${title}</title>
  <style>
  body{font:16px/1.5 system-ui;background:#f4f6f5;color:#183430;margin:5vh auto;max-width:1140px;padding:0 5vw}
  h1{font-size:clamp(28px,4vw,46px);letter-spacing:-.04em;line-height:1.15;margin:.4em 0}
  small,dt{letter-spacing:.08em;font-size:12px;text-transform:uppercase;color:#40655d}
  main{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(420px,100%),1fr));gap:18px;margin-top:32px}
  article{background:white;border:1px solid #dae4e1;border-radius:16px;padding:24px;min-width:0}
  header{display:flex;justify-content:space-between;align-items:center;border-bottom:1px solid #e8edec;padding-bottom:12px;margin-bottom:18px}
  h2{margin:0}time,summary{font-size:14px;color:#456760}summary{cursor:pointer}
  dl{display:grid;grid-template-columns:repeat(auto-fit,minmax(115px,1fr));gap:15px}
  dd{margin:0;font-size:20px;font-weight:600;overflow-wrap:anywhere}pre{overflow:auto}
  p{max-width:76ch;color:#49645f}strong{font-size:38px;margin-right:.3em}
  .bar{height:10px;background:#edf3f1;border-radius:6px;overflow:hidden;margin-top:10px}
  i{display:block;background:#168567;height:100%}</style>
  <small>Harness / Telemetry · UTC</small><h1>${title}</h1>
  <p>Reports count contributions, not unique people. Missing data is not zero.
  Rates and P95 bounds describe observed samples. Sampling and gaps can bias results.</p>
  ${title === 'Monthly overview' ? '<p>Harness community · Danceiny · <a href="mailto:danceiny@gmail.com">danceiny@gmail.com</a>. Reviewed monthly aggregates only. Global Cloudflare processing. Daily totals retained for 90 days, monthly for 24 months. Network providers may see IP addresses. Stop future sharing with <code>harness telemetry disable</code>. Merged contributions cannot be removed individually.</p>' : ''}
  <main>${rows.length ? rows.map(card).join('') : '<p>No reportable data yet.</p>'}</main></html>`,
        {
            headers: {
                'content-type': 'text/html; charset=utf-8',
                'cache-control': 'no-store',
                'content-security-policy':
                    "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
                'referrer-policy': 'no-referrer',
                'x-content-type-options': 'nosniff',
            },
        },
    );
};

// Sum registered observations only. Neither monthly rows nor diagnostic rows
// are independent samples. The covering period range bounds reads to 30 days.
async function summaryWindow(db, start, end, today) {
    const days = [];
    for (let day = start; day <= end && day <= today; day = before(day, -1)) days.push(day);
    const dates = { start, end, elapsed_days: days.length, closed: end < today, settled: end < before(today, 7) };
    if (start < before(today, 89)) return { ...dates, status: 'expired' };
    if (!days.length) return { ...dates, status: 'scheduled' };
    const { results } = await db.prepare(`
        WITH base AS (
            SELECT period,feature,reports,metrics FROM totals
            WHERE period BETWEEN ? AND ? AND length(period)=10
              AND dimension='all' AND category='all'
        ), coverage AS (
            SELECT feature, sum(reports) reports, json_group_array(period) dates
            FROM base GROUP BY feature
        ), counts AS (
            SELECT feature,j.key AS metric,sum(j.value) AS observations
            FROM base,json_each(base.metrics) j
            WHERE j.key IN (SELECT value FROM json_each(?))
            GROUP BY feature,j.key
        )
        SELECT feature,reports,dates,json_group_object(metric,observations) AS counts
        FROM counts JOIN coverage USING(feature) GROUP BY feature ORDER BY feature
    `).bind(start, days.at(-1), JSON.stringify(registry.metrics)).all();
    const covered = new Set();
    const features = [];
    for (const row of results) {
        if (!registry.features.includes(row.feature)) continue;
        const dates = JSON.parse(row.dates);
        for (const day of dates) covered.add(day);
        features.push({
            feature: row.feature,
            reports: row.reports,
            days_with_data: dates.length,
            counts: JSON.parse(row.counts),
        });
    }
    return {
        ...dates,
        status: covered.size ? 'observed' : 'empty',
        days_with_data: covered.size,
        missing_days: days.filter((date) => !covered.has(date)),
        features,
    };
}

const secret = (value) => typeof value === 'string' && /^[0-9a-f]{64}$/i.test(value);
function organizationStart(env) {
    if (!/^[1-9][0-9]{0,10}$/.test(env.ORG_START)) return null;
    return Number(env.ORG_START) * 1000;
}

async function route(req, env, day, now) {
    const u = new URL(req.url),
        path = u.pathname,
        db = env.DB;
    if (u.search) return error(400);
    const organization = env.ORGANIZATION === 'on';
    const trial = !organization && env.TRIAL === 'on';
    const start = organizationStart(env);
    if (organization && (!secret(env.INGEST_KEY) || !secret(env.ADMIN_TOKEN) ||
        env.INGEST_KEY.toLowerCase() === env.ADMIN_TOKEN.toLowerCase())) return error(403);
    if (req.method === 'POST' && path === '/v1/aggregates') {
        if (organization && (!start || now < start ||
            req.headers.get('authorization') !== 'Bearer ' + env.INGEST_KEY)) return error(403);
        if (trial) {
            const start = Number(env.TRIAL_START) * 1000;
            if (!Number.isSafeInteger(start) || start <= 0 || now < start || now >= start + 30 * 86400000)
                return error(403);
            if (!/^[0-9a-f]{64}$/.test(env.INGEST_KEY || '') ||
                env.INGEST_KEY === env.ADMIN_TOKEN ||
                req.headers.get('authorization') !== 'Bearer ' + env.INGEST_KEY)
                return error(403);
        }
        if (env.COLLECT !== 'on') return error(503);
        const first = organization ? start : trial ? Number(env.TRIAL_START) * 1000 : 0;
        return ingest(db, await read(req), day, now, env.AGGREGATE_ONLY === 'on', Math.floor(first / 86400000), organization, env.SHARED_BUDGET === "on" ? (organization ? 60000 : 15000) : 80000);
    }
    const oldest = priorMonth(day, 24);
    if (req.method === 'GET' && path === '/' && !organization && !trial && env.PUBLIC_MONTHS === 'on') {
        const { results } = await db
            .prepare('SELECT body FROM snapshots WHERE approved=1 AND month>=? ORDER BY month DESC')
            .bind(oldest)
            .all();
        return html(
            'Monthly overview',
            results.flatMap((r) => {
                const { month, items } = JSON.parse(r.body);
                return items.map((i) => ({ month, ...i }));
            }),
        );
    }
    if ((trial || organization) && path !== '/admin/report' &&
        !(organization && path === '/admin/summary')) return error(404);
    if (!path.startsWith('/admin/')) return error(404);
    if (
        !env.ADMIN_TOKEN ||
        env.ADMIN_TOKEN.length < 32 ||
        req.headers.get('authorization') !== 'Bearer ' + env.ADMIN_TOKEN
    )
        return error(403);
    if (organization && req.method === 'GET' && path === '/admin/summary') {
        if (!start) return error(503);
        const first = stamp(new Date(start));
        const rolling = before(day, 29);
        const firstWindow = await summaryWindow(db, first, before(first, -29), day);
        return json({
            as_of_utc: day,
            first_30_days: firstWindow,
            rolling_30_days: rolling <= first
                ? { ...firstWindow, end: day < first ? first : day }
                : await summaryWindow(db, rolling, day, day),
        });
    }
    if (req.method === 'GET' && path === '/admin/report') {
        const { results } = await db
            .prepare(
                `SELECT period,feature,dimension,category,reports,metrics FROM totals
      WHERE feature!='${coverageKey}' AND ((length(period)=10 AND period>=?) OR (length(period)=7 AND period>=?))
      ORDER BY period DESC,feature LIMIT 500`,
            )
            .bind(before(day, 89), oldest)
            .all();
        return html(
            'Private overview · latest 500 groups',
            results.map((row) => {
                const m = JSON.parse(row.metrics);
                const ratio = (n, d) =>
                    d > 0 && Number.isFinite(n) && n <= d ? ((100 * n) / d).toFixed(1) + '%' : '—';
                const hits = (m.l1_hit || 0) + (m.l2_hit || 0) + (m.l3_hit || 0);
                const misses = (m.l1_miss || 0) + (m.l2_miss || 0) + (m.l3_miss || 0);
                const retention = (days) =>
                    ratio(m['returned_' + days + 'd'] || 0, m['eligible_' + days + 'd']);
                const { metrics, ...columns } = row;
                return {
                    ...columns,
                    success: ratio(m.success || 0, m.attempts),
                    command_p95: percentile(m, 'latency_', durations),
                    lookup_p95: percentile(m, 'lookup_', lookups),
                    cache_hit: ratio(hits, hits + misses),
                    reuse_7d: retention(7),
                    reuse_30d: retention(30),
                    received: m.accepted ?? '—',
                    displayed: m.shown ?? '—',
                    counters: metrics,
                };
            }),
        );
    }
    if (req.method === 'GET' && path === '/admin/drafts') {
        const { results } = await db
            .prepare(
                'SELECT month,digest,body,approved FROM snapshots WHERE month>=? ORDER BY month DESC',
            )
            .bind(oldest)
            .all();
        return json(results);
    }
    if (req.method === 'POST' && path === '/admin/approve' && env.PUBLIC_MONTHS === 'on') {
        const data = await read(req);
        if (
            !exact(data, ['month', 'digest']) ||
            typeof data.month !== 'string' ||
            typeof data.digest !== 'string' ||
            !/^\d{4}-\d{2}$/.test(data.month) ||
            !/^[a-f0-9]{64}$/.test(data.digest)
        )
            return error(400);
        const result = await db
            .prepare('UPDATE snapshots SET approved=1 WHERE month=? AND digest=? AND month>=?')
            .bind(data.month, data.digest, oldest)
            .run();
        return result.meta.changes === 1 ? json({ approved: true }) : error(409);
    }
    return error(404);
}

export default {
    async fetch(req, env) {
        const now = new Date();
        try {
            return await route(req, env, stamp(now), now.getTime());
        } catch {
            return error(503);
        }
    },
    async scheduled(_controller, env) {
        await maintain(env.DB, stamp(new Date()));
    },
};
