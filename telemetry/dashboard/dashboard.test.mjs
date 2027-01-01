import test from 'node:test';
import assert from 'node:assert/strict';
import worker,{render} from './index.mjs';
test('unconfigured and signed out do not query D1',async()=>{
 const r=await worker.fetch(new Request('https://example.org/'),{});
 assert.equal(r.status,403);
 assert.match(r.headers.get('cache-control'),/no-store/);
});
test('gaps, lookup and command bands, reuse',()=>{
 const html=render([{period:'2027-01-01',feature:'followup',reports:1,metrics:JSON.stringify({attempts:2,success:1,latency_le_1000:2,lookup_le_10ms:1,l1_hit:1,l2_miss:2,returned_7d:1,eligible_7d:4})}],'2027-01-01');
 for(const s of ['1 / 30','≤1000','≤10ms','50.0%','33.3%','25.0%'])assert.ok(html.includes(s));
 assert.ok(render([],'2027-01-01').includes('未上报'));
});
