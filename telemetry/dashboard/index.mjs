import {createRemoteJWKSet, jwtVerify} from 'jose';
import {percentile} from '../worker.mjs';

const headers = {'Cache-Control':'private, no-store','X-Content-Type-Options':'nosniff',
 'Content-Security-Policy':"default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
 'Referrer-Policy':'no-referrer'};
export function companyEmail(email,domain){
 return typeof email==='string' && /^[^@\s]+@[^@\s]+$/.test(email) &&
   email.split('@')[1].toLowerCase()===domain;
}
let keys,issuer;
export async function authorized(request,env,ctx){
 // Direct Worker invocations carry a verified identity from Cloudflare Access.
 if(ctx?.access){
  try {
   const identity=await ctx.access.getIdentity();
   return companyEmail(identity.email,env.EMAIL_DOMAIN);
  } catch { return false; }
 }
 const token=request.headers.get('Cf-Access-Jwt-Assertion');
 if(!token || !env.AUD || !env.EMAIL_DOMAIN || !/^[a-z0-9-]+$/.test(env.TEAM||'')) return false;
 const origin='https://'+env.TEAM+'.cloudflareaccess.com';
 if(origin!==issuer){
   keys=createRemoteJWKSet(new URL('/cdn-cgi/access/certs',origin));
   issuer=origin;
 }
 try {
   const {payload}=await jwtVerify(token,keys,{issuer:origin,audience:env.AUD,algorithms:['RS256'],requiredClaims:['exp','email','iat']});
   return companyEmail(payload.email,env.EMAIL_DOMAIN);
 } catch { return false; }
}
export default {async fetch(request,env,ctx){
 if(request.method!=='GET'||new URL(request.url).pathname!=='/')return new Response(null,{status:404,headers});
 if(!await authorized(request,env,ctx))return new Response('Access required',{status:403,headers});
 const today=new Date().toISOString().slice(0,10);
 const {results}=await env.DB.prepare("SELECT period,feature,reports,metrics FROM totals WHERE period BETWEEN date(?,'-29 days') AND ? AND length(period)=10 AND dimension='all' AND category='all' ORDER BY period DESC,feature").bind(today,today).all();
 return new Response(render(results,today),{headers:{...headers,'Content-Type':'text/html; charset=utf-8'}});
}};
const rate=(n,d)=>d?((n||0)*100/d).toFixed(1)+'%':'—';
const buckets=(values)=>values.map(x=>[x.replace('>','gt_').replace('≤','le_'),x]);
const cmd=buckets(['≤100','≤500','≤1000','≤2000','≤3000','≤5000','≤10000','>10000']);
const lookup=buckets(['≤10ms','≤100ms','≤1s','≤2s','≤3s','≤5s','>5s']);
export function render(rows,today){
 const totals={},days=new Map(),features=new Map();
 for(const row of rows){
  if(!/^[a-z0-9_-]+$/.test(row.feature))continue;
  if(!features.has(row.feature))features.set(row.feature,{});
  days.set(row.period,(days.get(row.period)||0)+row.reports);
  for(const [key,value] of Object.entries(JSON.parse(row.metrics))){
   if(!Number.isSafeInteger(value)||value<0||!/^[a-z][a-z0-9_]*$/.test(key))continue;
   for(const obj of [totals,features.get(row.feature)])obj[key]=(obj[key]||0)+value;
  }
 }
 const max=Math.max(1,...days.values());
 const bars=Array.from({length:30},(_,i)=>{
  const date=new Date(Date.parse(today)-(29-i)*86400000).toISOString().slice(0,10);
  const n=days.get(date);
  return '<div title="'+date+' · '+(n??'未上报')+'"><i style="height:'+(n?100*n/max:0)+'%"></i></div>';
 }).join('');
 const table=Array.from(features,([name,m])=>{
  const sum=k=>[1,2,3].reduce((n,i)=>n+(m['l'+i+'_'+k]||0),0);
  const hits=sum('hit');
  return '<tr>'+[name,m.attempts??'—',rate(m.success,m.attempts),percentile(m,'latency_',cmd),percentile(m,'lookup_',lookup),rate(hits,hits+sum('miss')),rate(m.returned_7d,m.eligible_7d),rate(m.returned_30d,m.eligible_30d)].map(v=>'<td>'+v+'</td>').join('')+'</tr>';
 }).join('');
 return `<!doctype html><html lang="zh"><meta charset=utf-8><meta name=viewport content="width=device-width,initial-scale=1"><meta http-equiv=refresh content=900><title>HotelByte · Harness</title>
<style>body{margin:5vh auto;padding:0 4vw;max-width:1100px;background:#f2f5f7;color:#122e41;font:15px/1.6 system-ui}header,footer,section,.bars{display:flex;justify-content:space-between;gap:5px}header{color:#006f62;font-weight:650}article,section div{border:1px solid #dbe3e7;background:white;border-radius:14px;padding:20px;margin-bottom:18px;overflow:auto}section{flex-wrap:wrap}section div{flex:1;min-width:112px}b{display:block;font-size:30px}h2{font-size:17px;margin-top:0}.bars{height:145px;background:repeating-linear-gradient(#e8eef1 0 1px,transparent 1px 36px)}.bars div{flex:1;display:flex;align-items:end;border-bottom:2px solid #bccbd3}i{width:100%;background:#008776;border-radius:5px 5px 0 0}footer,p,th{font-size:13px;color:#506677}table{width:100%;border-collapse:collapse;white-space:nowrap}td,th{text-align:right;border-bottom:1px solid #e4ecef;padding:12px 8px}td:first-child,th:first-child{text-align:left}</style>
<header>HotelByte / Harness <span>${today} UTC</span></header><h1>近 30 天使用情况</h1>
<section><div>有上报的天数<b>${days.size} / 30</b></div><div>观测调用<b>${totals.attempts??'—'}</b></div><div>调用成功率<b>${rate(totals.success,totals.attempts)}</b></div><div>有数据的功能<b>${features.size}</b></div></section>
<article><h2>每日功能报告数</h2><div class=bars>${bars}</div><footer><span>29 天前</span><span>今天 · ${days.get(today)??'未上报'}</span></footer></article>
<article><h2>功能表现</h2><table><tr><th>功能<th>调用<th>成功率<th>命令 P95 (ms)<th>查询 P95<th>缓存命中<th>7 天复用<th>30 天复用</tr>${table}</table>${features.has('followup')?'':'<p>尚无金字塔追问样本。</p>'}</article>
<p>每 15 分钟刷新 · 报告数不代表人数。空白和 — 表示缺少样本。P95 按耗时区间展示，统计基于实际收到的样本。</p></html>`;
}
