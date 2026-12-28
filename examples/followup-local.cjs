#!/usr/bin/env node
// Local-only demo host. Copy to the private project followup directory as
// "adapter". The input is a reference to a local observation, never a command.
const fs = require('node:fs');
const path = require('node:path');
const base = __dirname;
const file = name => path.join(base, name);
const data = name => JSON.parse(fs.readFileSync(file(name), 'utf8'));
const write = (name, obj) => {
  const temp = file('.new-' + process.pid);
  fs.writeFileSync(temp, JSON.stringify(obj), {flag: 'wx', mode: 0o600});
  try { fs.linkSync(temp, file(name)); }
  catch (err) { if (err.code !== 'EEXIST') throw err; }
  finally { fs.unlinkSync(temp); }
};
function authorized(e) {
  const observation = data('observations.json').find(v => v.host === 'local'
    && v.session === e.session && v.question === e.question
    && v.source === e.source && v.revision === e.revision);
  return observation?.allow === true ? observation : null;
}
function handle(e) {
  if (!/^[0-9a-f]{48}$/.test(e.id) || e.host !== 'local') return {status:'denied'};
  const observation = authorized(e);
  if (!observation) return {status:'denied'};
  if (e.action === 'verify') return {status:'verified', major:observation.major};
  if (e.action === 'deliver') write('message-' + e.id, e);
  if (fs.existsSync(file('shown-' + e.id))) return {status:'shown'};
  return {status:fs.existsSync(file('message-' + e.id)) ? 'accepted' : 'absent'};
}
if (process.argv[2] === '--read') {
  for (const name of fs.readdirSync(base).filter(n => /^message-[0-9a-f]{48}$/.test(n))) {
    const e = data(name);
    if (e.session !== process.argv[3] || name !== 'message-' + e.id) continue;
    const obs = authorized(e);
    if (!obs || fs.existsSync(file('shown-' + e.id))) continue;
    fs.writeSync(1, JSON.stringify({question:e.question, revision:e.revision,
      changes:e.changes, major:e.major, text:obs.text}) + '\n');
    write('shown-' + e.id, {shown:true});
  }
} else {
  console.log(JSON.stringify(handle(JSON.parse(process.env.HARNESS_FOLLOWUP))));
}
