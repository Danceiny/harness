export const css = `
:root{font:15px/1.65 system-ui,sans-serif;color:#142f43;background:#f3f6f8;font-variant-numeric:tabular-nums}
*{box-sizing:border-box}
body{max-width:1160px;padding:0 4vw;margin:0 auto}
header,footer,nav,.bars{display:flex;align-items:center;justify-content:space-between;gap:8px}
header{padding:25px 0;border-bottom:1px solid #ccd8df;color:#006855;letter-spacing:.02em}
h1{font-size:clamp(26px,3vw,38px);margin:30px 0 0;line-height:1.15;letter-spacing:-.04em}
h2{font-size:19px;margin:0 0 14px}
footer,p,small,th,header span{color:#496276;font-size:13px}
nav{flex-wrap:wrap;margin:22px 0}
nav div{display:inline-flex;padding:4px;border:1px solid #dfe8ed;border-radius:10px;background:white}
a{padding:6px 11px;text-decoration:none;font-size:13px;color:#2a4655;border-radius:7px}
a:hover{background:#e6f4f1}
a[aria-current]{background:#164958;color:white}
article{background:white;border:1px solid #dfe8ed;padding:clamp(16px,2vw,28px);border-radius:16px;margin:18px 0}
.grid{display:grid;gap:10px;grid-template-columns:repeat(4,minmax(0,1fr))}
section{padding:16px;background:#f0f7f6;border-radius:10px;overflow-wrap:anywhere}
.summary section{background:#123846;color:white}
.summary small{color:#b6d8de}
section span{font-size:13px}
strong{font-size:clamp(21px,2vw,30px);display:block;line-height:1.35;margin:5px 0}
.scroll{overflow:auto;max-height:460px;margin-top:14px}
table{width:100%;border-collapse:collapse;white-space:nowrap}
th,td{padding:11px;text-align:right;border-bottom:1px solid #e4ecef}
th{position:sticky;top:0;background:#f4f7fa}
th:first-child,td:first-child{text-align:left}
tr:hover{background:#f2f9f7}
summary{cursor:pointer;color:#006855;font-weight:600}
.bars{height:145px;gap:4px;background:repeating-linear-gradient(#e8eef1 0 1px,transparent 1px 36px)}
.bars div{height:100%;flex:1;display:flex;align-items:end;border-bottom:2px solid #bccbd3}
i{width:100%;background:#00846c;border-radius:5px 5px 0 0}
article>:last-child{margin-bottom:0}
main{padding-bottom:36px}
@media(min-width:1000px){.five{grid-template-columns:repeat(5,minmax(0,1fr))}}
@media(max-width:800px){.grid{grid-template-columns:repeat(2,minmax(0,1fr))}section{padding:12px}a{padding:6px 9px}nav{justify-content:flex-start}}
@media(max-width:350px){.grid{grid-template-columns:1fr}a{padding:5px}}
`;
