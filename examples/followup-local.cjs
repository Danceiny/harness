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
  if (fs.existsSync(file('merged-' + e.id))) return {status:'merged'};
  return {status:fs.existsSync(file('message-' + e.id)) ? 'accepted' : 'absent'};
}
function read(session) {
  // Delivery into a host queue is not display. Coalesce again at the
  // terminal, including any later revision that was already displayed.
  const groups = new Map();
  for (const name of fs.readdirSync(base).filter(n => /^message-[0-9a-f]{48}$/.test(n))) {
    const e = data(name);
    if (e.host !== 'local' || e.session !== session || name !== 'message-' + e.id) continue;
    if (fs.existsSync(file('merged-' + e.id))) continue;
    const observation = authorized(e);
    if (!observation || observation.major !== e.major) continue;
    const key = JSON.stringify([e.question, e.major ? e.id : null]);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(e);
  }
  for (const entries of groups.values()) {
    entries.sort((a, b) => b.revision - a.revision);
    const [latest, ...older] = entries;
    const pending = older.filter(e => !fs.existsSync(file('shown-' + e.id)) && authorized(e));
    const obs = authorized(latest);
    if (!obs) continue;
    if (!fs.existsSync(file('shown-' + latest.id))) {
      const changes = pending.reduce((n, e) => n + e.changes, latest.changes);
      fs.writeSync(1, JSON.stringify({question:latest.question, revision:latest.revision,
        changes, major:latest.major, text:obs.text}) + '\n');
      write('shown-' + latest.id, {shown:true});
    }
    // An interrupted read can finish these receipts without reprinting.
    for (const e of pending) write('merged-' + e.id, {into:latest.id});
  }
}
if (process.argv[2] === '--read') {
  read(process.argv[3]);
} else {
  console.log(JSON.stringify(handle(JSON.parse(process.env.HARNESS_FOLLOWUP))));
}
