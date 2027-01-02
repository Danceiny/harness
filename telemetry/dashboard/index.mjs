import { createRemoteJWKSet, jwtVerify } from 'jose';

const headers = {
    'Cache-Control': 'private, no-store',
    'X-Content-Type-Options': 'nosniff',
    'Content-Security-Policy':
        "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
    'Referrer-Policy': 'no-referrer',
};
export function companyEmail(email, domain) {
    return (
        typeof email === 'string' &&
        /^[^@\s]+@[^@\s]+$/.test(email) &&
        email.split('@')[1].toLowerCase() === domain
    );
}
let keys, issuer;
export async function authorized(request, env, ctx) {
    // Direct Worker invocations carry a verified identity from Cloudflare Access.
    if (ctx?.access) {
        try {
            const identity = await ctx.access.getIdentity();
            return companyEmail(identity.email, env.EMAIL_DOMAIN);
        } catch {
            return false;
        }
    }
    const token = request.headers.get('Cf-Access-Jwt-Assertion');
    if (!token || !env.AUD || !env.EMAIL_DOMAIN || !/^[a-z0-9-]+$/.test(env.TEAM || ''))
        return false;
    const origin = 'https://' + env.TEAM + '.cloudflareaccess.com';
    if (origin !== issuer) {
        keys = createRemoteJWKSet(new URL('/cdn-cgi/access/certs', origin));
        issuer = origin;
    }
    try {
        const { payload } = await jwtVerify(token, keys, {
            issuer: origin,
            audience: env.AUD,
            algorithms: ['RS256'],
            requiredClaims: ['exp', 'email', 'iat'],
        });
        return companyEmail(payload.email, env.EMAIL_DOMAIN);
    } catch {
        return false;
    }
}

import { render, windowFor } from './report.mjs';
export { render };
const maxGroups = 3200;
export const dailySQL = `WITH scoped AS (
 SELECT period,feature,reports,metrics,dimension,category FROM totals
 WHERE period BETWEEN ? AND ? AND length(period)=10
 AND feature NOT GLOB 'op_*' AND feature NOT GLOB 'ui_*'
 )
 SELECT period,feature,reports,metrics FROM scoped WHERE dimension='all' AND category='all'
 UNION ALL
 SELECT MAX(period), '_release_' || category, SUM(reports),
 json_object('attempts', SUM(coalesce(json_extract(metrics,'$.attempts'),0)))
 FROM scoped WHERE dimension='version' AND category IN ('0.2','other')
 GROUP BY category
 ORDER BY period DESC,feature LIMIT ${maxGroups + 1}`;

// Fetch only when the user opens the operation view. The database folds
// at most 31 daily aggregates for each registered operation before transfer.
export const operationsSQL = `SELECT feature, SUM(reports) reports, json_object(
 ${[
     'attempts',
     'success',
     'failure',
     'request_ok', 'dod_ok', 'denied', 'request_error',
     'estimate_attempts',
     'estimate_success',
     'estimate_failure',
     'delay_0d',
     'delay_1d',
     'delay_2_7d',
 ]
     .map((k) => "'" + k + "', SUM(coalesce(json_extract(metrics,'$." + k + "'),0))")
     .join(',')}
 ) metrics FROM totals
 WHERE period BETWEEN ? AND ? AND length(period)=10 AND dimension='all'
 AND category='all' AND (feature GLOB 'op_*' OR feature GLOB 'ui_*')
 GROUP BY feature LIMIT ${maxGroups + 1}`;

// Each isolate serves just one D1 binding. Only aggregate rows are reused,
// for the four fixed date windows and two views. Authorization always runs.
const databases = new WeakMap();
async function load(db, { start, end, ops }) {
    let cache = databases.get(db);
    if (!cache) {
        cache = new Map();
        databases.set(db, cache);
    }
    const key = start + '/' + end + '/' + ops;
    const now = Date.now();
    for (const [name, item] of cache) if (item.until <= now) cache.delete(name);
    if (cache.has(key)) return cache.get(key).query;
    const query = db
        .prepare(ops ? operationsSQL : dailySQL)
        .bind(start, end)
        .all();
    cache.set(key, { query, until: now + 600000 });
    try {
        return await query;
    } catch (e) {
        cache.delete(key);
        throw e;
    }
}
export default {
    async fetch(request, env, ctx) {
        const url = new URL(request.url);
        if (request.method !== 'GET' || url.pathname !== '/')
            return new Response(null, { status: 404, headers });
        if (!(await authorized(request, env, ctx)))
            return new Response('Access required', { status: 403, headers });
        const today = new Date().toISOString().slice(0, 10);
        const options = windowFor(today, url.searchParams);
        try {
            const { results } = await load(env.DB, options);
            if (results.length > maxGroups)
                return new Response('汇总行数超过上限，请缩短时间范围。', { status: 503, headers });
            return new Response(render(results, today, options), {
                headers: { ...headers, 'Content-Type': 'text/html; charset=utf-8' },
            });
        } catch {
            return new Response('汇总数据暂不可用，请稍后刷新。', { status: 503, headers });
        }
    },
};
