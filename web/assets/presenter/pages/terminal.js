/* ============================================================
   RSPanel presenter: terminal controller.
   ============================================================ */

/* ---------- terminal ---------- */
registerView('/terminal', {
  title: 'Terminal',
  subtitle: 'Interactive shell on this server',
  async render(root) {
    root.innerHTML = terminalPageHtml();

    let term = null;
    let fit = null;
    let ws = null;
    let disposed = false;

    const cleanup = () => {
      disposed = true;
      window.removeEventListener('resize', onResize);
      try { ws && ws.close(); } catch {}
      try { term && term.dispose(); } catch {}
      term = null;
      ws = null;
    };
    state.cleanups.push(cleanup);

    const setStatus = (text, ok) => {
      const s = $('#term-status');
      if (s) s.textContent = text;
      const d = $('#term-dot');
      if (d) d.classList.toggle('off', !ok);
    };

    const onResize = () => {
      if (!fit || !term) return;
      try {
        fit.fit();
        if (ws && ws.readyState === 1) ws.send(JSON.stringify({ type: 'resize', cols: term.cols, rows: term.rows }));
      } catch {}
    };
    window.addEventListener('resize', onResize);

    const connect = () => {
      if (!window.Terminal || !window.FitAddon) {
        setStatus('terminal assets failed to load', false);
        return;
      }
      setStatus('connecting…', false);
      term = new window.Terminal({
        cursorBlink: true,
        fontSize: 13,
        fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
        theme: { background: '#0b1120', foreground: '#dbe4f3', cursor: '#60a5fa', selectionBackground: 'rgba(96,165,250,.28)' },
        scrollback: 5000,
      });
      fit = new window.FitAddon.FitAddon();
      term.loadAddon(fit);
      term.open($('#term'));
      try { fit.fit(); } catch {}
      term.focus();

      ws = new WebSocket(wsUrl('/ws/terminal'));
      state.live = ws;
      ws.binaryType = 'arraybuffer';
      ws.onopen = () => {
        setStatus('connected', true);
        term.focus();
        try { fit.fit(); ws.send(JSON.stringify({ type: 'resize', cols: term.cols, rows: term.rows })); } catch {}
      };
      ws.onmessage = (ev) => {
        if (disposed || !term) return;
        if (ev.data instanceof ArrayBuffer) term.write(new Uint8Array(ev.data));
        else term.write(ev.data);
      };
      ws.onclose = () => {
        if (disposed) return;
        setStatus('disconnected', false);
        if (term) term.write('\r\n\x1b[31m[connection closed]\x1b[0m\r\n');
      };
      ws.onerror = () => setStatus('connection error', false);
      term.onData((d) => { if (ws && ws.readyState === 1) ws.send(d); });
      term.onResize(() => {
        if (ws && ws.readyState === 1) ws.send(JSON.stringify({ type: 'resize', cols: term.cols, rows: term.rows }));
      });
    };

    const reconnect = () => {
      disposed = false;
      try { ws && ws.close(); } catch {}
      try { term && term.dispose(); } catch {}
      $('#term').innerHTML = '';
      term = null;
      ws = null;
      connect();
    };

    $('#term-close').onclick = () => { navigate('/'); };
    $('#term-reconnect').onclick = () => reconnect();

    connect();
  },
});
