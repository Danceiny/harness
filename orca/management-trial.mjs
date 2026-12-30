// Server for the timed exercise. Serve only the real panel assets and synthetic data.
import {createServer} from 'node:http'
import {readFileSync} from 'node:fs'
const asset = file => readFileSync(new URL('../apps/workbench/'+file,import.meta.url),'utf8')
const page = asset('orca-panel.html').replace('src="app.js"','src="trial.mjs"')
  .replace('</body>',`<dialog id="trial"><p>五分钟练习 · 仅模拟</p>
  <p>找出所有需要你决定的问题。点「提交清单」，每行填写一个完整问题。</p>
  <button id="start">开始计时</button></dialog>
  <button id="finish" hidden style="position:fixed;bottom:8px;right:12px;z-index:9999">提交清单</button></body>`)
const server=createServer((req,res)=>{
  const file=req.url.slice(1)
  function send(type,body){res.writeHead(200,{'Content-Type':type+'; charset=utf-8','Cache-Control':'no-store'});res.end(body)}
  if(!file)return send('text/html',page)
  if(['trial.mjs','management-sample.mjs'].includes(file))
    return send('text/javascript',readFileSync(new URL(file,import.meta.url)))
  if(/^[a-z0-9-]+\.(js|css|svg)$/.test(file)){
    try{return send(({js:'text/javascript',css:'text/css',svg:'image/svg+xml'})[file.split('.')[1]],asset(file))}catch{}
  }
  res.writeHead(404);res.end()
})
server.listen(0,'127.0.0.1',()=>console.log('http://127.0.0.1:'+server.address().port))
