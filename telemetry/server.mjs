import { createServer } from 'node:http';
import worker, { limit } from './worker.mjs';
import { open } from './sqlite.mjs';

process.umask(0o077);
const env = {
    DB: open(process.env.DATABASE || 'enterprise.sqlite'),
    ADMIN_TOKEN: process.env.ADMIN_TOKEN,
    COLLECT: process.env.COLLECT,
    PUBLIC_MONTHS: 'off',
};
async function cleanup() {
    try {
        await worker.scheduled(null, env);
    } catch {
        console.error('Retention job failed');
        process.exit(1);
    }
}
await cleanup();
setInterval(cleanup, 3600000).unref();
createServer(async (incoming, outgoing) => {
    try {
        if (!['GET', 'POST'].includes(incoming.method)) {
            outgoing.writeHead(405).end();
            return;
        }
        const pieces = [];
        let size = 0;
        for await (const buf of incoming) {
            if ((size += buf.length) > limit) {
                outgoing.writeHead(413).end();
                return;
            }
            pieces.push(buf);
        }
        const req = new Request('http://localhost' + incoming.url, {
            method: incoming.method,
            headers: incoming.headers,
            body: incoming.method === 'POST' ? Buffer.concat(pieces) : undefined,
        });
        const res = await worker.fetch(req, env);
        outgoing.writeHead(res.status, Object.fromEntries(res.headers)).end(await res.text());
    } catch {
        outgoing.writeHead(400).end();
    }
}).listen(Number(process.env.PORT || 8787), '127.0.0.1');
