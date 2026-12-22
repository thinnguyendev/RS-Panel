/* ============================================================
   RSPanel view: dashboard page templates (pure HTML).
   ============================================================ */

/* ---------- dashboard ---------- */
function dashboardPageHtml() {
  return `
      <div class="stats-grid" id="stats"></div>
      <div class="charts-grid">
        <div class="card chart-card">
          <div class="card-head"><h3>CPU</h3><div class="legend" id="legend-cpu"></div></div>
          <div class="chart-wrap"><canvas class="chart" id="chart-cpu" aria-label="CPU usage history"></canvas></div>
        </div>
        <div class="card chart-card">
          <div class="card-head"><h3>Memory</h3><div class="legend" id="legend-mem"></div></div>
          <div class="chart-wrap"><canvas class="chart" id="chart-mem" aria-label="Memory usage history"></canvas></div>
        </div>
        <div class="card chart-card">
          <div class="card-head"><h3>Network</h3><div class="legend" id="legend-net"></div></div>
          <div class="chart-wrap"><canvas class="chart" id="chart-net" aria-label="Network throughput history"></canvas></div>
        </div>
      </div>
      <div class="dash-grid">
        <div class="card">
          <div class="card-head"><h3>System</h3></div>
          <div class="card-pad" id="sys-meta"></div>
        </div>
        <div class="card">
          <div class="card-head"><h3>Disks</h3><span class="sub" id="disk-count"></span></div>
          <div class="card-pad" id="disks"></div>
        </div>
        <div class="card">
          <div class="card-head"><h3>Top processes</h3><span class="sub">by CPU</span></div>
          <div class="card-pad" id="procs"></div>
        </div>
      </div>`;
}

function dashboardStyles() {
  const css = getComputedStyle(document.documentElement);
  return {
    accent: css.getPropertyValue('--accent').trim() || '#2563eb',
    green: css.getPropertyValue('--green').trim() || '#15803d',
    amber: css.getPropertyValue('--amber').trim() || '#b45309',
  };
}

function dashboardStatsHtml(info, panel = {}, metaVersion = '') {
  const s = dashboardStyles();
  const memPct = info.total_mem ? (info.used_mem / info.total_mem) * 100 : 0;
  const diskPct = info.disks.length ? Math.max(...info.disks.map((d) => d.percent)) : 0;
  const disk = info.disks.length
    ? info.disks.reduce((a, b) => (b.percent > a.percent ? b : a), info.disks[0])
    : null;
  const meter = (pct) => `<div class="meter ${pct > 90 ? 'danger' : pct > 75 ? 'warn' : ''}"><i style="width:${Math.max(0, Math.min(100, pct))}%"></i></div>`;
  const stats = `
        <div class="stat">
          <div class="stat-top"><span class="stat-label">CPU usage</span><span class="stat-icon" style="background:${hexAlpha(s.accent, .12)};color:${s.accent}">${icon('cpu', 17)}</span></div>
          <div class="stat-value">${fmtPct(info.host_cpu_percent)}</div>
          <div class="stat-sub">${info.cpus} cores · load ${info.load1.toFixed(2)}</div>
          ${meter(info.host_cpu_percent)}
        </div>
        <div class="stat">
          <div class="stat-top"><span class="stat-label">Memory</span><span class="stat-icon" style="background:${hexAlpha(s.green, .12)};color:${s.green}">${icon('memory', 17)}</span></div>
          <div class="stat-value">${fmtBytes(info.used_mem)}</div>
          <div class="stat-sub">of ${fmtBytes(info.total_mem)} (${fmtPct(memPct)})</div>
          ${meter(memPct)}
        </div>
        <div class="stat">
          <div class="stat-top"><span class="stat-label">Disk</span><span class="stat-icon" style="background:${hexAlpha(s.amber, .12)};color:${s.amber}">${icon('disk', 17)}</span></div>
          <div class="stat-value">${disk ? fmtPct(diskPct) : '—'}</div>
          <div class="stat-sub">${disk ? `${esc(disk.mount)} · ${fmtBytes(disk.used)} / ${fmtBytes(disk.total)}` : 'no filesystems'}</div>
          ${meter(diskPct)}
        </div>
        <div class="stat">
          <div class="stat-top"><span class="stat-label">Network</span><span class="stat-icon" style="background:${hexAlpha(s.accent, .12)};color:${s.accent}">${icon('network', 17)}</span></div>
          <div class="stat-value">${fmtBps(info.rx_bps)}</div>
          <div class="stat-sub">↑ ${fmtBps(info.tx_bps)} outbound</div>
        </div>`;

  const dockerOk = !!panel.docker;
  const caddy = panel.caddy;
  const nginx = panel.nginx;
  const caddyBadge = nginx
    ? (nginx.running ? badge('Nginx running', 'green') : badge('Nginx stopped', 'red'))
    : caddy?.running
      ? badge('Caddy running', 'green')
      : caddy?.installed ? badge('Caddy stopped', 'amber') : badge('Caddy not installed', 'red');
  const meta = `
        <div class="kv"><span>Host</span><b>${esc(info.hostname)}</b></div>
        <div class="kv"><span>Operating system</span><b>${esc(info.os || '—')}</b></div>
        <div class="kv"><span>Kernel</span><b class="mono">${esc(info.kernel || '—')}</b></div>
        <div class="kv"><span>Architecture</span><b class="mono">${esc(info.arch || '—')}</b></div>
        <div class="kv"><span>Uptime</span><b>${fmtDur(info.uptime)}</b></div>
        <div class="kv"><span>Load average</span><b>${info.load1.toFixed(2)} / ${info.load5.toFixed(2)} / ${info.load15.toFixed(2)}</b></div>
        <div class="kv"><span>Swap</span><b>${fmtBytes(info.used_swap)} / ${fmtBytes(info.total_swap)}</b></div>
        <div class="sys-badges">
          ${dockerOk ? badge('Docker up', 'green') : badge('Docker unavailable', 'red')}
          ${caddyBadge}
          ${badge(`Panel v${esc(panel.version || metaVersion || '')}`)}
        </div>`;

  const diskCount = `${info.disks.length} filesystem${info.disks.length === 1 ? '' : 's'}`;
  const disks = info.disks.length
    ? info.disks.map((d) => `
          <div class="disk">
            <div class="disk-head">
              <span class="mono">${esc(d.mount)}</span>
              <span class="sub num">${fmtBytes(d.used)} / ${fmtBytes(d.total)} · ${fmtPct(d.percent)}</span>
            </div>
            <div class="meter ${d.percent > 90 ? 'danger' : d.percent > 75 ? 'warn' : ''}"><i style="width:${Math.max(0, Math.min(100, d.percent))}%"></i></div>
            <div class="disk-sub">${esc(d.name)} · ${esc(d.fs)}</div>
          </div>`).join('')
    : emptyState('disk', 'No filesystems', 'Nothing to show for disks.', '', true);

  const legends = {
    cpu: `<span class="legend"><span class="legend-dot" style="background:${s.accent}"></span>usage %</span>`,
    mem: `<span class="legend"><span class="legend-dot" style="background:${s.green}"></span>used %</span>`,
    net: `
        <span class="legend"><span class="legend-dot" style="background:${s.accent}"></span>in</span>
        <span class="legend"><span class="legend-dot" style="background:${s.amber}"></span>out</span>`,
  };

  return { stats, meta, diskCount, disks, legends, styles: s };
}

function dashboardProcessesHtml(processes) {
  const rows = processes.slice(0, 8).map((x) => `
          <tr>
            <td><span class="cell-title" style="font-weight:500">${esc(x.name)}</span><div class="cell-sub mono">PID ${x.pid}</div></td>
            <td class="num">${x.cpu.toFixed(1)}%</td>
            <td class="num">${fmtBytes(x.mem)}</td>
          </tr>`).join('');
  return processes.length
    ? `<table class="mini"><thead><tr><th>Process</th><th class="num">CPU</th><th class="num">Memory</th></tr></thead><tbody>${rows}</tbody></table>`
    : emptyState('cpu', 'No processes', 'The process list is empty.', '', true);
}
