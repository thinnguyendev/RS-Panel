/* ============================================================
   RSPanel presenter: dashboard controller.
   ============================================================ */

/* ---------- dashboard ---------- */
registerView('/', {
  title: 'Dashboard',
  subtitle: 'Live resource usage and system status',
  async render(root) {
    root.innerHTML = dashboardPageHtml();

    const st = { info: null, history: [], timer: null, ws: null, services: [], sites: [], certs: [], security: null, alertCount: 0 };

    const renderStats = () => {
      const info = st.info;
      if (!info) return;
      const panel = st.panel || {};
      const view = dashboardStatsHtml(info, panel, state.meta.version || '');
      $('#stats').innerHTML = view.stats;
      $('#sys-meta').innerHTML = view.meta;
      $('#disk-count').textContent = view.diskCount;
      $('#disks').innerHTML = view.disks;
      $('#legend-cpu').innerHTML = view.legends.cpu;
      $('#legend-mem').innerHTML = view.legends.mem;
      $('#legend-net').innerHTML = view.legends.net;

      drawCharts();
    };

    const renderAttention = () => {
      const el = $('#attention');
      if (!el || !st.info) return;
      el.innerHTML = dashboardAttentionHtml({
        info: st.info,
        services: st.services,
        sites: st.sites,
        certs: st.certs,
        security: st.security,
        alertCount: st.alertCount || 0,
      });
    };

    /* Attention data changes slowly; it does not need the 5 s metrics cadence. */
    const loadAttention = async () => {
      try {
        const [svc, sites, sec] = await Promise.all([
          GET('/api/services').catch(() => ({ services: [] })),
          GET('/api/sites').catch(() => ({ sites: [] })),
          GET('/api/security/overview').catch(() => null),
        ]);
        st.services = svc.services || [];
        st.sites = sites.sites || [];
        st.certs = st.sites.map((s) => s.status?.cert).filter(Boolean);
        st.security = sec || null;
        const al = await GET('/api/alerts').catch(() => null);
        st.alertCount = al?.active?.length || 0;
        renderAttention();
      } catch { /* leave the strip as-is */ }
    };

    const drawCharts = () => {
      const h = st.history;
      const s = dashboardStyles();
      const times = h.map((m) => m.ts);
      drawChart($('#chart-cpu'), {
        series: [{ name: 'CPU', data: h.map((m) => m.cpu), color: s.accent }],
        yMin: 0, yMax: 100, times, fmt: (v) => `${v.toFixed(0)}%`,
      });
      drawChart($('#chart-mem'), {
        series: [{ name: 'Memory', data: h.map((m) => m.mem), color: s.green }],
        yMin: 0, yMax: 100, times, fmt: (v) => `${v.toFixed(0)}%`,
      });
      drawChart($('#chart-net'), {
        series: [
          { name: 'In', data: h.map((m) => m.rx / 1024 / 1024), color: s.accent },
          { name: 'Out', data: h.map((m) => m.tx / 1024 / 1024), color: s.amber },
        ],
        yMin: 0, times, fmt: (v) => `${v.toFixed(1)}M`,
      });
    };

    const loadProcesses = async () => {
      try {
        const p = await GET('/api/processes');
        $('#procs').innerHTML = dashboardProcessesHtml(p.processes);
      } catch { /* keep old table */ }
    };

    const refresh = async () => {
      const [sys, hist] = await Promise.all([GET('/api/system'), GET('/api/metrics?minutes=60')]);
      st.info = sys.info;
      st.panel = sys.panel;
      st.history = hist.metrics || [];
      renderStats();
      renderAttention();
      loadProcesses();
    };

    await Promise.all([refresh(), loadAttention()]);
    st.attnTimer = setInterval(() => { loadAttention().catch(() => {}); }, 60000);
    state.cleanups.push(() => clearInterval(st.attnTimer));
    st.timer = setInterval(() => { refresh().catch(() => {}); }, 5000);
    state.cleanups.push(() => clearInterval(st.timer));

    // live WebSocket updates
    try {
      const ws = new WebSocket(wsUrl('/ws/metrics'));
      liveHandle(ws);
      ws.onmessage = (ev) => {
        try {
          const msg = JSON.parse(ev.data);
          if (msg.event !== 'metrics') return;
          const d = msg.data;
          const last = st.history[st.history.length - 1];
          if (!last || last.ts < d.ts) {
            st.history.push({ ts: d.ts, cpu: d.cpu, mem: d.mem, load1: d.load1, rx: d.rx_bps, tx: d.tx_bps });
            if (st.history.length > 720) st.history.shift();
          }
          if (st.info) {
            st.info.host_cpu_percent = d.cpu;
            st.info.load1 = d.load1;
            st.info.rx_bps = d.rx_bps;
            st.info.tx_bps = d.tx_bps;
            renderStats();
          } else {
            drawCharts();
          }
        } catch {}
      };
      ws.onerror = () => {};
    } catch {}

    // re-draw on theme change (canvas colors don't follow CSS variables automatically)
    registerCleanup(() => clearInterval(st.timer));
    const onTheme = () => { if ($('#chart-cpu')) { renderStats(); } };
    window.addEventListener('rspanel:theme', onTheme);
    state.cleanups.push(() => window.removeEventListener('rspanel:theme', onTheme));
  },
});
