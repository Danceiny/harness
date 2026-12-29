// A single stroke grid for the desktop controls. All paths are static.
const paths = {
  team: 'M15 21v-2a6 6 0 0 0-12 0v2 M13 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0 M16 3a4 4 0 0 1 0 8 M17 14q5 1 5 7',
  chart: 'M3 3v18h18 M8 16v-5m5 5V5m5 11V8',
  inbox: 'M3 14 6 5h12l3 9v5H3z M3 14h5l2 3h4l2-3h5',
  layers: 'M2 7l10-5 10 5-10 5z M2 12l10 5 10-5 M2 17l10 5 10-5',
  circle: 'M21 12a9 9 0 1 1-9-9 M16 4l1 .5 M20 8l-.5-1 M12 7v5l3 2',
  done: 'M21 12a9 9 0 1 1-9-9 9 9 0 0 1 9 9 M8 12l3 3 5-6',
  ask: 'M5 4h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-5 3v-3H3V6a2 2 0 0 1 2-2 M8 9h8 M8 13h5',
  phone: 'M8 2.5h8a2 2 0 0 1 2 2v15a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2v-15a2 2 0 0 1 2-2 M11 18.5h2',
  demo: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M10 8l6 4-6 4z',
  search: 'M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 1 1 13 0 M15 15l6 6',
  filter: 'M3 7h4m4 0h10M3 17h10m4 0h4 M11 7a2 2 0 1 1-4 0 2 2 0 1 1 4 0 M17 17a2 2 0 1 1-4 0 2 2 0 1 1 4 0',
  sync: 'M20 10a8 8 0 0 0-14-3L3 10m0-6v6h6 M4 14a8 8 0 0 0 14 3l3-3m0 6v-6h-6',
  branch: 'M6 4v11m3 3c8 0 9-5 9-9 M9 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0 M21 6a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  folder: 'M3 6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
  calendar: 'M5 5h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2 M7 3v4m10-4v4 M3 10h18',
  copy: 'M10 8h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2 M15 5V3H3v12h2',
  expand: 'M4 10V4h6 M14 4h6v6 M20 14v6h-6 M10 20H4v-6',
  collapse: 'M4 9h5V4 M15 4v5h5 M20 15h-5v5 M9 20v-5H4',
  up: 'M6 15l6-6 6 6', down: 'M6 9l6 6 6-6', back: 'M15 5l-7 7 7 7',
  right: 'M9 5l7 7-7 7', close: 'M6 6l12 12M6 18 18 6',
  language: 'M3 5h12M9 3v2m4 0c-2 7-6 10-10 12m2-9c1 3 3 5 6 7m1 6 5-12 5 12m-8-4h6',
  blocked: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M10 9v6 M14 9v6',
  shield: 'M12 2 4 5v6c0 5 4 9 8 11 4-2 8-6 8-11V5z M12 7v5m0 4v.1',
  list: 'M9 6h12M9 12h12M9 18h12M3 5l1 1 2-2M3 11l1 1 2-2M3 17l1 1 2-2',
  history: 'M3 11a9 9 0 1 1 2 7M3 5v6h6m3-4v5l3 2',
  flag: 'M5 21V4c5-4 9 4 15 0v10c-6 4-10-4-15 0',
  tick: 'M5 12l4 4L19 6', minus: 'M5 12h14', menu: 'M4 6h16M4 12h16M4 18h16',
  stop: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M6 18 18 6',
}
export function icon(name, size = 17) {
  const ns = 'http://www.w3.org/2000/svg'
  const svg = document.createElementNS(ns, 'svg')
  for (const [key, value] of Object.entries({ width: size, height: size, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': 1.7, 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': true }))
    svg.setAttribute(key, value)
  const path = document.createElementNS(ns, 'path')
  path.setAttribute('d', paths[name])
  svg.append(path)
  return svg
}
