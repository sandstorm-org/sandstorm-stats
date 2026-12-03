'use strict';
const $ = (id) => document.getElementById(id);
const themeToggle = $('theme-toggle');
function setTheme(theme) {
  document.documentElement.dataset.theme = theme;
  const label = theme === 'day' ? 'Switch to night mode' : 'Switch to day mode';
  themeToggle.setAttribute('aria-label', label);
  themeToggle.title = label;
}
const darkPreference = window.matchMedia('(prefers-color-scheme: dark)');
function applyBrowserTheme() {
  setTheme(darkPreference.matches ? 'night' : 'day');
}
applyBrowserTheme();
darkPreference.addEventListener('change', applyBrowserTheme);
themeToggle.onclick = () => {
  darkPreference.removeEventListener('change', applyBrowserTheme);
  const theme = document.documentElement.dataset.theme === 'day' ? 'night' : 'day';
  setTheme(theme);
};
const format = new Intl.NumberFormat().format;
const compactNumber = new Intl.NumberFormat(undefined, {
  notation: 'compact',
  maximumFractionDigits: 1,
});
let series = [],
  downloadUrl,
  loadNumber = 0,
  appsNumber = 0;
const metricNames = {
  activeUsers: 'Active users',
  activeGrains: 'Active grains',
  reports: 'Reports received',
  demoUsers: 'Demo users',
  appDemoUsers: 'App demo users',
};

async function api(path) {
  const response = await fetch(path);
  if (!response.ok) {
    let message = `Request failed (${response.status})`;
    try {
      message = (await response.json()).error || message;
    } catch (_) {}
    throw new Error(message);
  }
  return response.json();
}
function cell(row, text, cls) {
  const td = document.createElement('td');
  td.textContent = text;
  if (cls) {
    td.className = cls;
    td.title = text;
  }
  row.append(td);
}
function emptyRow(target, text, columns) {
  const row = document.createElement('tr');
  cell(row, text);
  row.firstChild.colSpan = columns;
  target.replaceChildren(row);
}
function svgNode(name, attributes, text) {
  const node = document.createElementNS('http://www.w3.org/2000/svg', name);
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
  if (text !== undefined) node.textContent = text;
  return node;
}
// Rows arrive in report-date order, including a null snapshot for missing days.
function chartPointIndices(rows, windowName) {
  if (windowName === 'daily') return rows.map((_, index) => index);
  if (windowName === 'forever') {
    const latest = rows.findLastIndex((row) => row.stats);
    return latest < 0 ? [] : [latest];
  }
  const periods = new Map();
  rows.forEach((row, index) => {
    let period = row.date.slice(0, 7); // UTC calendar month.
    if (windowName === 'weekly') {
      const day = Date.parse(row.date) / 86400000;
      period = Math.floor((day + 3) / 7); // Weeks start Monday.
    }
    if (row.stats || !periods.has(period)) periods.set(period, index);
  });
  return [...periods.values()];
}
function drawChart() {
  const target = $('chart'),
    metric = $('metric').value;
  target.replaceChildren();
  if (!series.some((p) => p.stats)) {
    const p = document.createElement('p');
    p.className = 'empty';
    p.textContent = 'No reports in this date range.';
    target.append(p);
    return;
  }
  const width = Math.max(300, target.clientWidth),
    height = 270,
    left = 65,
    right = 20,
    top = 18,
    bottom = 40;
  const svg = svgNode('svg', {
    viewBox: `0 0 ${width} ${height}`,
    role: 'img',
    'aria-label': `${metricNames[metric]} by report date. Exact values are in the Daily values table.`,
  });
  const indices = chartPointIndices(series, $('window').value);
  const max = Math.max(1, ...indices.map((i) => series[i].stats?.[metric] ?? 0));
  const x = (i) => left + (i * (width - left - right)) / Math.max(1, series.length - 1);
  const y = (n) => height - bottom - (n * (height - top - bottom)) / max;
  for (let i = 0; i <= 4; i++) {
    const value = (max * i) / 4;
    svg.append(
      svgNode('line', {
        x1: left,
        y1: y(value),
        x2: width - right,
        y2: y(value),
        class: 'grid-line',
      }),
    );
    svg.append(
      svgNode(
        'text',
        { x: left - 10, y: y(value) + 4, 'text-anchor': 'end' },
        compactNumber.format(value),
      ),
    );
  }
  const curves = svgNode('g', {}),
    dots = svgNode('g', {});
  let segment = [];
  function finishSegment() {
    if (!segment.length) return;
    const path = segment.map(([px, py], i) => `${i ? 'L' : 'M'}${px} ${py}`).join(' ');
    curves.append(
      svgNode('path', {
        d: `${path} L${segment.at(-1)[0]} ${y(0)} L${segment[0][0]} ${y(0)} Z`,
        class: 'series-area',
      }),
    );
    curves.append(svgNode('path', { d: path, class: 'series-line' }));
    segment = [];
  }
  indices.forEach((i) => {
    const p = series[i];
    if (!p.stats) {
      finishSegment();
      return;
    }
    segment.push([x(i), y(p.stats[metric])]);
    const dot = svgNode('circle', {
      cx: x(i),
      cy: y(p.stats[metric]),
      r: indices.length > (width - left - right) / 8 ? 1.7 : 3,
      class: 'series-dot',
    });
    dot.append(svgNode('title', {}, `${p.date}: ${format(p.stats[metric])}`));
    dots.append(dot);
  });
  finishSegment();
  svg.append(curves, dots);
  [0, Math.floor((series.length - 1) / 2), series.length - 1].forEach((i, n) =>
    svg.append(
      svgNode(
        'text',
        { x: x(i), y: height - 10, 'text-anchor': n === 0 ? 'start' : n === 2 ? 'end' : 'middle' },
        series[i].date,
      ),
    ),
  );
  target.append(svg);
}
async function loadVersions() {
  const date = $('version-date').value;
  const rows = $('version-rows');
  rows.replaceChildren();
  if (!date) return;
  try {
    const { versions } = await api(`api/v1/versions?${new URLSearchParams({ date })}`);
    if ($('version-date').value !== date) return;
    rows.replaceChildren();
    const total = versions.reduce((sum, group) => sum + group.reports, 0);
    const percent = new Intl.NumberFormat(undefined, { style: 'percent', maximumFractionDigits: 1 });
    for (const group of versions) {
      const row = document.createElement('tr');
      const build = group.sandstormBuild;
      let version = 'Not reported';
      if (build === 0) version = 'Custom';
      else if (build != null) version = `${Math.floor(build / 1000)}.${build % 1000}`;
      cell(row, version);
      cell(row, group.updateChannel ?? 'Not reported');
      cell(row, format(group.reports));
      cell(row, percent.format(group.reports / total));
      rows.append(row);
    }
    if (!versions.length) emptyRow(rows, 'No reports for this date.', 4);
  } catch (error) {
    if ($('version-date').value === date) emptyRow(rows, error.message, 4);
  }
}

async function loadApps() {
  const ticket = ++appsNumber;
  $('apps-status').textContent = 'Loading…';
  $('app-rows').replaceChildren();
  try {
    const data = await api(
      `api/v1/apps?${new URLSearchParams({ window: $('window').value, date: $('app-date').value })}`,
    );
    if (ticket !== appsNumber) return;
    for (const a of data.apps) {
      const name = a.name || (data.namesResolved ? 'Private Package' : null);
      const row = document.createElement('tr');
      cell(row, name || a.appId, name ? 'app-name' : 'app-id');
      if (name) {
        const id = document.createElement('small');
        id.textContent = a.appId;
        id.title = a.appId;
        row.firstChild.append(id);
      }
      for (const key of [
        'grains',
        'owners',
        'sharedUsers',
        'appDemoUsers',
        'deleted',
        'demoed',
        'reports',
      ])
        cell(row, format(a[key]));
      $('app-rows').append(row);
    }
    if (!data.apps.length) emptyRow($('app-rows'), 'No app activity reported for this date.', 8);
    $('apps-status').textContent = data.truncated ? 'Showing the top 1,000 apps by grains.' : '';
  } catch (error) {
    if (ticket === appsNumber) $('apps-status').textContent = error.message;
  }
}
function renderSummary(latest) {
  $('snapshot-date').textContent = latest ? `${latest.date} UTC` : '';
  $('cards').replaceChildren();
  for (const key of ['reports', 'activeUsers', 'activeGrains']) {
    const card = document.createElement('div');
    card.className = 'card';
    const label = document.createElement('div');
    label.className = 'label';
    label.textContent = metricNames[key];
    const value = document.createElement('div');
    value.className = 'value';
    value.textContent = latest ? format(latest.stats[key]) : '—';
    card.append(label, value);
    $('cards').append(card);
  }
}

function renderDailyRows(series) {
  $('daily-rows').replaceChildren();
  for (const p of [...series].reverse()) {
    const row = document.createElement('tr');
    cell(row, p.date);
    for (const key of [
      'reports',
      'activeUsers',
      'activeGrains',
      'demoUsers',
      'appDemoUsers',
    ])
      cell(row, p.stats ? format(p.stats[key]) : '—');
    $('daily-rows').append(row);
  }
}

async function loadDashboard() {
  const ticket = ++loadNumber;
  $('refresh').disabled = true;
  $('status').className = '';
  $('status').textContent = 'Loading…';
  const now = new Date(),
    to = now.toISOString().slice(0, 10);
  now.setUTCDate(now.getUTCDate() - Number($('days').value) + 1);
  try {
    const data = await api(
      `api/v1/aggregate?${new URLSearchParams({ window: $('window').value, from: now.toISOString().slice(0, 10), to })}`,
    );
    if (ticket !== loadNumber) return;
    series = data.series;
    const latest = series.findLast((p) => p.stats);
    renderSummary(latest);
    renderDailyRows(series);
    drawChart();
    $('app-date').max = to;
    $('app-date').value = latest ? latest.date : to;
    $('version-date').max = to;
    $('version-date').value = $('app-date').value;
    await Promise.all([loadApps(), loadVersions()]);
    if (ticket !== loadNumber) return;
    if (downloadUrl) URL.revokeObjectURL(downloadUrl);
    downloadUrl = URL.createObjectURL(
      new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' }),
    );
    $('download').href = downloadUrl;
    $('status').textContent = latest
      ? `Updated ${new Date().toLocaleTimeString()}`
      : 'No reports yet. Use Connect to create a reporter token.';
  } catch (error) {
    if (ticket === loadNumber) {
      $('status').textContent = error.message;
      $('status').className = 'error';
    }
  } finally {
    if (ticket === loadNumber) $('refresh').disabled = false;
  }
}
let pendingRpc,
  rpcSequence = 0;
function token(roleId) {
  if (window.parent === window) {
    $('connection-status').textContent = 'Open this app in Sandstorm to create tokens.';
    return;
  }
  // Correlation only, not a credential; works on HTTP development servers too.
  pendingRpc = `stats-token-${Date.now()}-${++rpcSequence}`;
  const path = roleId === 1 ? 'data' : 'api/v1/aggregate';
  $('connection-status').textContent = 'Creating connection…';
  window.parent.postMessage(
    {
      renderTemplate: {
        rpcId: pendingRpc,
        roleAssignment: { roleId },
        petname: roleId === 1 ? 'Stats reporter' : 'Stats aggregates',
        template: `${location.protocol}//$API_HOST/${path}#$API_TOKEN`,
        clipboardButton: 'right',
      },
    },
    '*',
  );
}
window.addEventListener('message', (event) => {
  if (event.source !== window.parent || !pendingRpc || event.data?.rpcId !== pendingRpc) return;
  pendingRpc = undefined;
  if (event.data.error) {
    $('connection-status').textContent = String(event.data.error);
    return;
  }
  try {
    const url = new URL(event.data.uri);
    if (!['https:', 'http:'].includes(url.protocol)) throw new Error('Invalid connection URL');
    // Offer URLs differ only by fragment. Replace the iframe so Sandstorm's
    // template script runs again when switching between reporter and reader.
    const frame = $('token-frame').cloneNode(false);
    frame.src = url.href;
    frame.hidden = false;
    $('token-frame').replaceWith(frame);
    $('connection-status').textContent =
      'Use the token within five minutes to activate it. Manage or revoke it from Sandstorm sharing.';
  } catch (error) {
    $('connection-status').textContent = error.message;
  }
});
const connections = $('connections');
$('connections-toggle').onclick = () => connections.showModal();
$('connections-close').onclick = () => connections.close();
connections.onclick = (event) => {
  if (event.target === connections) connections.close();
};
$('reporter-token').onclick = () => token(1);
$('reader-token').onclick = () => token(0);
$('refresh').onclick = loadDashboard;
$('window').onchange = loadDashboard;
$('days').onchange = loadDashboard;
window.addEventListener('resize', drawChart);
$('metric').onchange = drawChart;
$('app-date').onchange = loadApps;
$('version-date').onchange = loadVersions;
// Generated from integration/powerbox.capnp marketplaceQuery.
const marketplaceQuery =
  'EA1QAQEAABEBF1EEAQH/x80lxnnjecgAQAMxCQIBAAH/aHR0cHM6Ly8DYXBwcy5zYW5kc3Rvcm0ub3JnL2FwcHMA';
let marketplaceConnected = false,
  marketplaceRpc;
async function marketplaceStatus() {
  const state = await api('api/marketplace');
  marketplaceConnected = state.connected;
  $('marketplace-toggle').hidden = !state.canManage;
  $('marketplace-toggle').textContent = state.connected
    ? 'disconnect marketplace'
    : 'resolve app ids from marketplace';
}
async function changeMarketplace(method, body) {
  const response = await fetch('api/marketplace', {
    method,
    headers: { 'Content-Type': 'application/json' },
    body: body ? JSON.stringify(body) : undefined,
  });
  if (!response.ok) {
    let message = 'Marketplace connection failed';
    try {
      message = (await response.json()).error || message;
    } catch (_) {}
    throw new Error(message);
  }
}
$('marketplace-toggle').onclick = async () => {
  $('marketplace-status').textContent = '';
  $('marketplace-toggle').disabled = true;
  if (marketplaceConnected) {
    try {
      await changeMarketplace('DELETE');
      await marketplaceStatus();
      await loadApps();
    } catch (error) {
      $('marketplace-status').textContent = error.message;
    } finally {
      $('marketplace-toggle').disabled = false;
    }
  } else {
    marketplaceRpc = `marketplace-${Date.now()}-${++rpcSequence}`;
    window.parent.postMessage(
      {
        powerboxRequest: {
          rpcId: marketplaceRpc,
          query: [marketplaceQuery],
          saveLabel: { defaultText: 'Marketplace app names' },
        },
      },
      '*',
    );
  }
};
window.addEventListener('message', async (event) => {
  if (event.source !== window.parent || !marketplaceRpc || event.data?.rpcId !== marketplaceRpc)
    return;
  marketplaceRpc = undefined;
  try {
    if (event.data.error) throw new Error(String(event.data.error));
    if (event.data.token) {
      $('marketplace-status').textContent = 'Resolving app names…';
      await changeMarketplace('POST', { requestToken: event.data.token });
      $('marketplace-status').textContent = '';
    }
  } catch (error) {
    $('marketplace-status').textContent = error.message;
  } finally {
    try {
      await marketplaceStatus();
      await loadApps();
    } catch (error) {
      $('marketplace-status').textContent = error.message;
    }
    $('marketplace-toggle').disabled = false;
  }
});

api('api/access')
  .then((access) => {
    $('reporter-connection').hidden = !access.submit;
    $('reader-connection').hidden = !access.read;
    if (access.read) {
      $('dashboard').hidden = false;
      loadDashboard();
      marketplaceStatus().catch((error) => {
        $('marketplace-status').textContent = error.message;
      });
    } else {
      $('status').textContent = access.submit
        ? 'Reporter access. You can submit reports; reading statistics requires reader access.'
        : 'No stats permissions.';
    }
  })
  .catch((error) => {
    $('status').textContent = error.message;
    $('status').className = 'error';
  });
