/* ============================================================
   RSPanel view: canvas chart renderer and hover tooltip.
   ============================================================ */

/* ---------- charts ---------- */
const chartInstances = new WeakMap();
function getChartTip() {
  let tip = $('#chart-tip');
  if (!tip) {
    tip = document.createElement('div');
    tip.id = 'chart-tip';
    document.body.appendChild(tip);
  }
  return tip;
}
function drawChart(canvas, cfg) {
  if (!canvas) return;
  const prev = chartInstances.get(canvas);
  const geo = prev ? prev.geo : {};
  const cfgMerged = { yMin: 0, ...(prev ? prev.cfg : {}), ...cfg };
  canvas._chartCfg = cfgMerged;
  const dpr = window.devicePixelRatio || 1;
  const w = Math.max(120, canvas.clientWidth || 300);
  const h = Math.max(80, canvas.clientHeight || 156);
  canvas.width = Math.round(w * dpr);
  canvas.height = Math.round(h * dpr);
  const ctx = canvas.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);

  const css = getComputedStyle(document.documentElement);
  const gridColor = css.getPropertyValue('--border').trim() || '#e3e8f0';
  const textColor = css.getPropertyValue('--muted').trim() || '#6b7a90';
  const font = '11px Inter, system-ui, -apple-system, sans-serif';

  const pad = { l: 40, r: 10, t: 8, b: 20 };
  const cw = w - pad.l - pad.r;
  const ch = h - pad.t - pad.b;
  const series = cfgMerged.series || [];
  const n = Math.max(1, ...series.map((s) => s.data.length));
  const allVals = series.flatMap((s) => s.data).filter((v) => Number.isFinite(v));
  let max = cfgMerged.yMax != null ? cfgMerged.yMax : Math.max(1, ...allVals);
  if (!Number.isFinite(max) || max <= 0) max = 1;
  const min = cfgMerged.yMin ?? 0;
  const ySpan = max - min || 1;
  const xAt = (i) => pad.l + (n <= 1 ? 0 : (i / (n - 1)) * cw);
  const yAt = (v) => pad.t + ch - ((Math.min(max, Math.max(min, v)) - min) / ySpan) * ch;

  // grid + y labels
  ctx.font = font;
  ctx.textAlign = 'right';
  ctx.textBaseline = 'middle';
  const gridLines = 4;
  ctx.strokeStyle = gridColor;
  ctx.lineWidth = 1;
  ctx.fillStyle = textColor;
  for (let g = 0; g <= gridLines; g++) {
    const y = pad.t + (ch / gridLines) * g;
    ctx.beginPath();
    ctx.moveTo(pad.l, Math.round(y) + 0.5);
    ctx.lineTo(w - pad.r, Math.round(y) + 0.5);
    ctx.stroke();
    const val = max - (ySpan / gridLines) * g;
    ctx.fillText((cfgMerged.fmt ? cfgMerged.fmt(val) : String(Math.round(val))), pad.l - 7, y);
  }

  // x labels (first / middle / last)
  if (cfgMerged.times && cfgMerged.times.length) {
    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    const labels = [
      { i: 0, align: 'left' },
      { i: Math.floor((n - 1) / 2), align: 'center' },
      { i: n - 1, align: 'right' },
    ];
    labels.forEach(({ i, align }) => {
      const t = cfgMerged.times[i];
      if (!t) return;
      ctx.textAlign = align;
      const x = align === 'left' ? pad.l : align === 'right' ? w - pad.r : pad.l + cw / 2;
      ctx.fillText(fmtShortTime(t), x, pad.t + ch + 6);
    });
  }

  // series
  series.forEach((s) => {
    const data = s.data || [];
    if (!data.length) return;
    ctx.strokeStyle = s.color;
    ctx.lineWidth = 1.8;
    ctx.lineJoin = 'round';
    ctx.lineCap = 'round';
    ctx.beginPath();
    let started = false;
    data.forEach((v, i) => {
      if (v == null || !Number.isFinite(v)) { started = false; return; }
      const x = xAt(i), y = yAt(v);
      if (!started) { ctx.moveTo(x, y); started = true; } else ctx.lineTo(x, y);
    });
    ctx.stroke();
    if (s.fill !== false) {
      const grad = ctx.createLinearGradient(0, pad.t, 0, pad.t + ch);
      grad.addColorStop(0, hexAlpha(s.color, 0.22));
      grad.addColorStop(1, hexAlpha(s.color, 0));
      ctx.save();
      ctx.beginPath();
      let firstX = null, lastX = null;
      data.forEach((v, i) => {
        if (v == null || !Number.isFinite(v)) return;
        const x = xAt(i), y = yAt(v);
        if (firstX == null) { ctx.moveTo(x, y); firstX = x; } else ctx.lineTo(x, y);
        lastX = x;
      });
      if (firstX != null) {
        ctx.lineTo(lastX, pad.t + ch);
        ctx.lineTo(firstX, pad.t + ch);
        ctx.closePath();
        ctx.fillStyle = grad;
        ctx.fill();
      }
      ctx.restore();
    }
    // last point dot
    for (let i = data.length - 1; i >= 0; i--) {
      if (data[i] != null && Number.isFinite(data[i])) {
        ctx.beginPath();
        ctx.arc(xAt(i), yAt(data[i]), 2.6, 0, Math.PI * 2);
        ctx.fillStyle = s.color;
        ctx.fill();
        break;
      }
    }
  });

  geo.pad = pad; geo.w = w; geo.h = h; geo.n = n; geo.cw = cw;

  if (!prev) {
    chartInstances.set(canvas, { cfg: cfgMerged, geo });
    canvas.addEventListener('mousemove', (ev) => {
      const c = canvas._chartCfg;
      if (!c) return;
      const rect = canvas.getBoundingClientRect();
      const x = ev.clientX - rect.left;
      const g = chartInstances.get(canvas).geo;
      const s = c.series || [];
      const nn = Math.max(1, ...s.map((q) => q.data.length));
      if (x < g.pad.l || x > g.pad.l + g.cw || !nn) { hideChartTip(); return; }
      const idx = Math.round(((x - g.pad.l) / (g.cw || 1)) * (nn - 1));
      const tip = getChartTip();
      const rows = s.map((q) => {
        const v = q.data[idx];
        if (v == null) return '';
        return `<div class="tip-row"><span class="legend-dot" style="background:${q.color}"></span><span>${esc(q.name)}</span><b style="margin-left:auto;padding-left:10px">${esc(c.fmt ? c.fmt(v) : v.toFixed(1))}</b></div>`;
      }).filter(Boolean).join('');
      if (!rows) { hideChartTip(); return; }
      const time = c.times && c.times[idx] ? fmtShortTime(c.times[idx]) : '';
      tip.innerHTML = `${time ? `<div class="tip-time">${esc(time)}</div>` : ''}${rows}`;
      tip.style.display = 'block';
      const tw = tip.offsetWidth, th = tip.offsetHeight;
      let left = ev.clientX + 14, top = ev.clientY - th - 10;
      if (left + tw > window.innerWidth - 8) left = ev.clientX - tw - 14;
      if (top < 8) top = ev.clientY + 14;
      tip.style.left = `${left}px`;
      tip.style.top = `${top}px`;
    });
    canvas.addEventListener('mouseleave', hideChartTip);
    if (window.ResizeObserver) {
      const ro = new ResizeObserver(() => {
        const c = canvas._chartCfg;
        if (c && canvas.isConnected) drawChart(canvas, c);
      });
      ro.observe(canvas);
    }
  } else {
    prev.cfg = cfgMerged;
  }
}
function hideChartTip() {
  const tip = $('#chart-tip');
  if (tip) tip.style.display = 'none';
}
function hexAlpha(color, alpha) {
  // accepts #rrggbb / #rgb / rgb()/rgba(); returns rgba()
  const c = String(color || '#2563eb').trim();
  if (c.startsWith('#')) {
    let h = c.slice(1);
    if (h.length === 3) h = h.split('').map((x) => x + x).join('');
    const r = parseInt(h.slice(0, 2), 16), g = parseInt(h.slice(2, 4), 16), b = parseInt(h.slice(4, 6), 16);
    return `rgba(${r},${g},${b},${alpha})`;
  }
  const m = c.match(/rgba?\(([^)]+)\)/);
  if (m) {
    const parts = m[1].split(',').map((x) => x.trim());
    return `rgba(${parts[0]},${parts[1]},${parts[2]},${alpha})`;
  }
  return `rgba(37,99,235,${alpha})`;
}
