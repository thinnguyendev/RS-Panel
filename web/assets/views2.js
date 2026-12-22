/* ============================================================
   RSPanel views (part 2): docker, apps, files, terminal,
   audit, settings — plus routing and startup.
   ============================================================ */

/* ---------- docker ---------- */
registerView('/docker', {
  title: 'Docker',
  subtitle: 'Containers, logs and live resource usage',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Containers</h3><div class="sub" id="dk-summary">Loading…</div></div>
          <div class="toolbar">
            <div class="search">
              <span class="search-icon">${icon('search', 15)}</span>
              <input class="input" id="dk-search" placeholder="Search containers…" autocomplete="off">
            </div>
            <button class="btn sm" id="dk-refresh">${icon('refresh', 15)} Refresh</button>
          </div>
        </div>
        <div id="dk-list"></div>
      </div>`;

    let containers = [];
    let filter = '';
    let timer = null;
    let busy = false;

    const allRunning = () => containers.filter((c) => String(c.state).toLowerCase() === 'running');

    const actionButtons = (c) => {
      const st = String(c.state).toLowerCase();
      const running = st === 'running';
      return `
        ${running
          ? `<button class="btn sm" data-action="stop" data-id="${esc(c.id)}" title="Stop">${icon('stop', 14)}</button>
             <button class="btn sm" data-action="restart" data-id="${esc(c.id)}" title="Restart">${icon('restart', 14)}</button>`
          : `<button class="btn sm" data-action="start" data-id="${esc(c.id)}" title="Start">${icon('play', 14)}</button>`}
        <button class="btn sm" data-logs="${esc(c.id)}" title="View logs">${icon('file', 14)}</button>
        <button class="btn sm danger" data-action="remove" data-id="${esc(c.id)}" title="Remove container">${icon('trash', 14)}</button>`;
    };

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q
        ? containers.filter((c) => c.name.toLowerCase().includes(q) || c.image.toLowerCase().includes(q) || c.project.toLowerCase().includes(q))
        : containers;
      $('#dk-summary').textContent = containers.length
        ? `${containers.length} container${containers.length === 1 ? '' : 's'} · ${allRunning().length} running`
        : 'Docker is reachable, but no containers exist yet';
      if (!containers.length) {
        $('#dk-list').innerHTML = emptyState('box', 'No containers', 'Run a container or create a Compose app under Apps to get started.');
        return;
      }
      if (!list.length) {
        $('#dk-list').innerHTML = emptyState('search', 'No matches', `Nothing matches “${q}”.`);
        return;
      }
      $('#dk-list').innerHTML = `
        <div class="table-wrap">
        <table class="data">
          <thead><tr><th>Container</th><th>Image</th><th>State</th><th>Ports</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>
          ${list.map((c) => {
            const st = String(c.state).toLowerCase();
            const tone = st === 'running' ? 'green' : ['exited', 'dead', 'created'].includes(st) ? (st === 'created' ? 'amber' : 'red') : 'amber';
            return `
            <tr>
              <td>
                <div class="cell-title">${esc(c.name)}</div>
                <div class="cell-sub mono">${esc(c.id)}${c.project ? ` · ${esc(c.project)}` : ''}</div>
              </td>
              <td class="mono" style="max-width:260px;overflow-wrap:anywhere">${esc(c.image)}</td>
              <td>
                ${badge(esc(c.state), tone)}
                <div class="cell-sub">${esc(c.status)}</div>
              </td>
              <td class="mono" style="font-size:11.5px;max-width:220px;overflow-wrap:anywhere">${(c.ports || []).map(esc).join('<br>') || '<span class="muted">—</span>'}</td>
              <td><div class="row-actions">${actionButtons(c)}</div></td>
            </tr>`;
          }).join('')}
          </tbody>
        </table>
        </div>`;

      $$('#dk-list [data-action]').forEach((b) => {
        b.onclick = async () => {
          const action = b.dataset.action;
          const id = b.dataset.id;
          const c = containers.find((x) => x.id === id);
          if (action === 'remove') {
            const ok = await confirmDialog({
              title: 'Remove container',
              message: `Remove ${c?.name || 'this container'}? The container and its writable layer are deleted.`,
              confirmLabel: 'Remove', danger: true,
            });
            if (!ok) return;
          }
          b.disabled = true;
          try {
            await POST(`/api/docker/containers/${encodeURIComponent(id)}/action/${action}`);
            toast(`${c?.name || 'Container'} ${action === 'remove' ? 'removed' : action + 'ed'}`);
            await load();
          } catch (e) { toast(e.message, 'error'); b.disabled = false; }
        };
      });
      $$('#dk-list [data-logs]').forEach((b) => {
        b.onclick = async () => {
          const c = containers.find((x) => x.id === b.dataset.logs);
          const modal = openModal({
            title: `Logs · ${c?.name || ''}`,
            icon: 'terminal',
            wide: true,
            body: loadingBlock('Loading logs…'),
            foot: `<button class="btn" data-modal-close>Close</button>`,
          });
          try {
            const r = await GET(`/api/docker/containers/${encodeURIComponent(b.dataset.logs)}/logs?tail=300`);
            const pre = document.createElement('pre');
            pre.className = 'logs';
            pre.textContent = r.logs || 'No log output.';
            modal.body.innerHTML = '';
            modal.body.appendChild(pre);
            pre.scrollTop = pre.scrollHeight;
          } catch (e) {
            modal.body.innerHTML = errorBlock(e.message);
          }
        };
      });
    };

    const load = async () => {
      if (busy) return;
      busy = true;
      try {
        const data = await GET('/api/docker/containers');
        containers = data.containers || [];
        render();
      } catch (e) {
        $('#dk-summary').textContent = 'Docker is unavailable';
        $('#dk-list').innerHTML = errorBlock(e.message);
      } finally { busy = false; }
    };

    $('#dk-search').oninput = debounce((e) => { filter = e.target.value; render(); }, 120);
    $('#dk-refresh').onclick = () => { load(); };
    await load();
    timer = setInterval(() => { if (document.visibilityState === 'visible') load(); }, 8000);
    state.cleanups.push(() => clearInterval(timer));
  },
});

/* ---------- apps ---------- */
registerView('/apps', {
  title: 'Apps',
  subtitle: 'Docker Compose projects under the apps directory',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Compose projects</h3><div class="sub" id="apps-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn primary sm" id="app-new">${icon('plus', 15)} New app</button>
          </div>
        </div>
        <div id="apps-list"></div>
      </div>`;

    let apps = [];

    const skeleton = `services:
  web:
    image: nginx:alpine
    ports:
      - "127.0.0.1:8081:80"
    restart: unless-stopped`;

    const openEditor = async (name = null) => {
      let content = skeleton;
      if (name) {
        try {
          const r = await GET(`/api/apps/${encodeURIComponent(name)}/compose`);
          content = r.content;
        } catch (e) { toast(e.message, 'error'); return; }
      }
      const formId = name ? 'app-edit-form' : 'app-create-form';
      const modal = openModal({
        title: name ? `Edit ${name}` : 'New Compose app',
        icon: name ? 'edit' : 'plus',
        wide: true,
        body: `
          <div class="form-error" id="app-form-error" hidden></div>
          <div class="form-stack">
            ${name ? '' : `<div class="field"><label for="app-name">Name</label><input class="input" id="app-name" placeholder="myapp" autocomplete="off" spellcheck="false"><span class="hint">Lowercase letters, digits, dash, underscore or dot. This becomes the folder name.</span></div>`}
            <div class="field"><label for="app-compose">docker-compose.yml</label><textarea class="input compose" id="app-compose" spellcheck="false">${esc(content)}</textarea></div>
          </div>`,
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="app-save">${name ? 'Save' : 'Create app'}</button>`,
      });
      const err = $('#app-form-error', modal.el);
      const showErr = (m) => { err.hidden = !m; err.innerHTML = m ? `${icon('alert', 16)}<span>${esc(m)}</span>` : ''; };
      $('#app-save', modal.el).onclick = async () => {
        const compose = $('#app-compose', modal.el).value;
        try {
          if (name) {
            await PUT(`/api/apps/${encodeURIComponent(name)}`, { compose });
            toast('Compose file saved');
          } else {
            const n = $('#app-name', modal.el).value.trim();
            if (!n) throw new Error('Enter a name for the app.');
            await POST('/api/apps', { name: n, compose });
            toast('App created');
          }
          modal.close();
          await load();
        } catch (e) { showErr(e.message); }
      };
    };

    const render = () => {
      $('#apps-summary').textContent = apps.length
        ? `${apps.length} project${apps.length === 1 ? '' : 's'} under the apps directory`
        : 'No Compose projects yet';
      if (!apps.length) {
        $('#apps-list').innerHTML = emptyState('layers', 'No apps yet', 'Create a Compose project and RSPanel will manage its folder and lifecycle.', `<button class="btn primary sm" style="margin-top:8px" id="empty-new">${icon('plus', 15)} New app</button>`);
        const b = $('#empty-new');
        if (b) b.onclick = () => openEditor();
        return;
      }
      $('#apps-list').innerHTML = `<div class="apps-grid card-pad">
        ${apps.map((a) => `
          <div class="card app-card">
            <div class="card-head">
              <div style="min-width:0">
                <h3>${esc(a.name)}</h3>
                <div class="sub mono" style="overflow-wrap:anywhere">${esc(a.dir)}</div>
              </div>
              ${a.has_compose ? badge('Compose', 'green') : badge('No compose file', 'amber')}
            </div>
            <div class="app-actions">
              <button class="btn sm" data-up="${esc(a.name)}" style="color:var(--green)">${icon('play', 14)} Up</button>
              <button class="btn sm" data-down="${esc(a.name)}">${icon('stop', 14)} Down</button>
              <button class="btn sm" data-logs="${esc(a.name)}">${icon('terminal', 14)} Logs</button>
              <button class="btn sm" data-edit="${esc(a.name)}">${icon('edit', 14)} Compose</button>
              <button class="btn sm danger" data-del="${esc(a.name)}">${icon('trash', 14)}</button>
            </div>
          </div>`).join('')}
      </div>`;

      $$('#apps-list [data-up], #apps-list [data-down]').forEach((b) => {
        b.onclick = async () => {
          const action = b.dataset.up ? 'up' : 'down';
          const name = b.dataset.up || b.dataset.down;
          b.disabled = true;
          const old = b.innerHTML;
          b.innerHTML = `<span class="spinner"></span> ${action === 'up' ? 'Starting…' : 'Stopping…'}`;
          try {
            const r = await POST(`/api/apps/${encodeURIComponent(name)}/action`, { action });
            toast(`docker compose ${action} finished${r.output ? ' · ' + r.output.trim().split('\n').slice(-1)[0] : ''}`);
          } catch (e) { toast(e.message, 'error', 8000); }
          if (b.isConnected) { b.disabled = false; b.innerHTML = old; }
        };
      });
      $$('#apps-list [data-logs]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.logs;
          const modal = openModal({
            title: `Compose logs · ${name}`, icon: 'terminal', wide: true,
            body: loadingBlock('Loading logs…'),
            foot: `<button class="btn" data-modal-close>Close</button>`,
          });
          try {
            const r = await POST(`/api/apps/${encodeURIComponent(name)}/action`, { action: 'logs' });
            const pre = document.createElement('pre');
            pre.className = 'logs';
            pre.textContent = r.output || 'No output.';
            modal.body.innerHTML = '';
            modal.body.appendChild(pre);
            pre.scrollTop = pre.scrollHeight;
          } catch (e) { modal.body.innerHTML = errorBlock(e.message); }
        };
      });
      $$('#apps-list [data-edit]').forEach((b) => { b.onclick = () => openEditor(b.dataset.edit); });
      $$('#apps-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          const ok = await confirmDialog({
            title: 'Delete app',
            message: `Stop and delete the project ${b.dataset.del} including its folder? Container volumes declared as named volumes are kept by Docker.`,
            confirmLabel: 'Delete app', danger: true,
          });
          if (!ok) return;
          try { await DEL(`/api/apps/${encodeURIComponent(b.dataset.del)}`); toast('App deleted'); await load(); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const load = async () => {
      const data = await GET('/api/apps');
      apps = data.apps || [];
      render();
    };

    $('#app-new').onclick = () => openEditor();
    await load();
  },
});

/* ---------- files ---------- */
registerView('/files', {
  title: 'Files',
  subtitle: 'Browse and edit files inside the managed root',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head" style="flex-wrap:wrap">
          <div class="toolbar">
            <button class="btn sm" id="file-up" title="Parent folder">${icon('arrow_up_right', 14)} Up</button>
          </div>
          <div class="toolbar">
            <button class="btn sm" id="file-mkdir">${icon('folder', 14)} New folder</button>
            <button class="btn sm" id="file-upload-btn">${icon('upload', 14)} Upload</button>
            <input type="file" id="file-upload" multiple hidden>
            <button class="btn sm" id="file-refresh" title="Refresh">${icon('refresh', 15)}</button>
          </div>
        </div>
        <div class="card-pad-top" style="padding-bottom:8px">
          <nav class="crumbs" id="crumbs" aria-label="Current folder"></nav>
        </div>
        <div id="files-list"></div>
      </div>`;
    root.querySelector('.card').classList.add('files-card');

    let cwd = '';
    let entries = [];
    let busy = false;

    const setCwd = (p) => {
      cwd = p.replace(/^\/+/, '').replace(/\/+$/, '');
      load();
    };

    const renderCrumbs = () => {
      const parts = cwd ? cwd.split('/') : [];
      const crumb = [`<button data-crumb="" class="${parts.length ? '' : 'current'}">${icon('folder', 14)} root</button>`];
      parts.forEach((p, i) => {
        const path = parts.slice(0, i + 1).join('/');
        const isLast = i === parts.length - 1;
        crumb.push(`<span class="sep">${icon('chevron_right', 14)}</span>`);
        crumb.push(isLast
          ? `<span class="current">${esc(p)}</span>`
          : `<button data-crumb="${esc(path)}">${esc(p)}</button>`);
      });
      $('#crumbs').innerHTML = crumb.join('');
      $$('#crumbs [data-crumb]').forEach((b) => { b.onclick = () => setCwd(b.dataset.crumb); });
    };

    const render = () => {
      const rows = entries.map((f) => `
        <tr>
          <td>
            ${f.is_dir
              ? `<a href="#" data-dir="${esc(f.path)}" class="cell-title" style="display:inline-flex;align-items:center;gap:8px">${icon('folder', 17, 'file-ico dir')}${esc(f.name)}${f.symlink ? ' <span class="badge">link</span>' : ''}</a>`
              : `<span class="cell-title" style="display:inline-flex;align-items:center;gap:8px">${icon('file', 17, 'file-ico')}${esc(f.name)}${f.symlink ? ' <span class="badge">link</span>' : ''}</span>`}
          </td>
          <td class="num sub">${f.is_dir ? '—' : fmtBytes(f.size)}</td>
          <td class="sub">${f.modified ? esc(fmtTime(f.modified * 1000)) : '—'}</td>
          <td class="mono sub">${(f.mode || 0).toString(8)}</td>
          <td>
            <div class="row-actions">
              ${f.is_dir ? '' : `<button class="btn sm" data-edit="${esc(f.path)}" title="Edit">${icon('edit', 14)}</button>`}
              ${f.is_dir ? '' : `<button class="btn sm" data-dl="${esc(f.path)}" title="Download">${icon('download', 14)}</button>`}
              <button class="btn sm danger" data-del="${esc(f.path)}" title="Delete">${icon('trash', 14)}</button>
            </div>
          </td>
        </tr>`).join('');
      $('#files-list').innerHTML = entries.length
        ? `<div class="table-wrap"><table class="data">
            <thead><tr><th>Name</th><th class="num">Size</th><th>Modified</th><th>Mode</th><th style="width:1%">Actions</th></tr></thead>
            <tbody>${rows}</tbody></table></div>`
        : emptyState('folder', 'This folder is empty', 'Upload files or create a folder to get started.');

      $$('#files-list [data-dir]').forEach((a) => {
        a.onclick = (e) => { e.preventDefault(); setCwd(a.dataset.dir); };
      });
      $$('#files-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          const ok = await confirmDialog({
            title: 'Delete item',
            message: `Delete ${b.dataset.del}? ${entries.find((f) => f.path === b.dataset.del)?.is_dir ? 'This folder and everything inside it will be removed.' : 'This cannot be undone.'}`,
            confirmLabel: 'Delete', danger: true,
          });
          if (!ok) return;
          try { await POST(`/api/files/delete?path=${encodeURIComponent(b.dataset.del)}`); toast('Deleted'); await load(); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
      $$('#files-list [data-dl]').forEach((b) => {
        b.onclick = () => { location.href = apiUrl('/api/files/download?path=' + encodeURIComponent(b.dataset.dl)); };
      });
      $$('#files-list [data-edit]').forEach((b) => {
        b.onclick = async () => {
          try {
            const r = await GET('/api/files/read?path=' + encodeURIComponent(b.dataset.edit));
            if (r.binary) { toast('Binary file — use Download instead.', 'error'); return; }
            const modal = openModal({
              title: `Edit · ${b.dataset.edit}`, icon: 'edit', wide: true,
              body: `<textarea class="input editor" id="file-editor" spellcheck="false">${esc(r.content)}</textarea>`,
              foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="file-save">Save</button>`,
            });
            const btn = $('#file-save', modal.el);
            btn.onclick = async () => {
              btn.disabled = true;
              btn.innerHTML = `<span class="spinner"></span> Saving…`;
              try {
                await POST('/api/files/write', { path: b.dataset.edit, content: $('#file-editor', modal.el).value });
                toast('File saved');
                modal.close();
                await load();
              } catch (e) {
                toast(e.message, 'error');
                btn.disabled = false;
                btn.textContent = 'Save';
              }
            };
            // Ctrl/Cmd+S saves
            const editor = $('#file-editor', modal.el);
            editor.addEventListener('keydown', (e) => {
              if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); btn.click(); }
            });
            editor.focus();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const load = async () => {
      if (busy) return;
      busy = true;
      try {
        renderCrumbs();
        $('#files-list').innerHTML = loadingBlock();
        const data = await GET('/api/files/list?path=' + encodeURIComponent(cwd));
        entries = data.entries || [];
        render();
      } catch (e) {
        $('#files-list').innerHTML = errorBlock(e.message);
        entries = [];
      } finally { busy = false; }
    };

    $('#file-up').onclick = () => setCwd(cwd.split('/').slice(0, -1).join('/'));
    $('#file-refresh').onclick = () => load();
    $('#file-mkdir').onclick = async () => {
      const name = prompt('New folder name');
      if (!name) return;
      if (/[\\/]/.test(name) || name === '..' || name === '.') { toast('Invalid folder name', 'error'); return; }
      try {
        await POST('/api/files/mkdir', { path: cwd ? `${cwd}/${name}` : name });
        toast('Folder created');
        await load();
      } catch (e) { toast(e.message, 'error'); }
    };
    const input = $('#file-upload');
    $('#file-upload-btn').onclick = () => input.click();
    input.onchange = async () => {
      if (!input.files.length) return;
      const btn = $('#file-upload-btn');
      btn.disabled = true;
      const old = btn.innerHTML;
      btn.innerHTML = `<span class="spinner"></span> Uploading…`;
      try {
        const fd = new FormData();
        fd.append('path', cwd);
        for (const f of input.files) fd.append('files', f, f.name);
        const r = await fetch(apiUrl('/api/files/upload'), { method: 'POST', body: fd, credentials: 'same-origin' });
        if (!r.ok) {
          let msg = `Upload failed (${r.status})`;
          try { msg = (await r.json()).error || msg; } catch {}
          throw new Error(msg);
        }
        input.value = '';
        toast(`Uploaded ${input.files.length || 'file'}`);
        await load();
      } catch (e) { toast(e.message, 'error'); }
      btn.disabled = false;
      btn.innerHTML = old;
    };

    await load();
  },
});

/* ---------- terminal ---------- */
registerView('/terminal', {
  title: 'Terminal',
  subtitle: 'Interactive shell on this server',
  async render(root) {
    root.innerHTML = `
      <div class="card term-card">
        <div class="term-bar">
          <span class="term-dot" id="term-dot"></span>
          <b>Shell</b>
          <span class="sub" id="term-status">connecting…</span>
          <span class="spacer"></span>
          <button class="btn sm" id="term-reconnect">${icon('restart', 14)} Reconnect</button>
          <button class="btn sm" id="term-close">${icon('x', 14)} Close</button>
        </div>
        <div class="term-wrap"><div id="term"></div></div>
      </div>`;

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

/* ---------- audit ---------- */
registerView('/audit', {
  title: 'Activity',
  subtitle: 'Audit trail of logins and changes',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Recent activity</h3><div class="sub" id="audit-summary">Loading…</div></div>
          <div class="toolbar">
            <div class="search">
              <span class="search-icon">${icon('search', 15)}</span>
              <input class="input" id="audit-search" placeholder="Filter activity…" autocomplete="off">
            </div>
            <button class="btn sm" id="audit-refresh">${icon('refresh', 15)} Refresh</button>
          </div>
        </div>
        <div id="audit-list"></div>
      </div>`;

    let entries = [];
    let filter = '';

    const actionLabels = {
      bootstrap: 'Panel initialized',
      login: 'Signed in',
      logout: 'Signed out',
      login_failed: 'Failed sign-in',
      login_totp_failed: 'Failed 2FA sign-in',
      password_changed: 'Changed password',
      totp_enabled: 'Enabled 2FA',
      totp_disabled: 'Disabled 2FA',
      domain_add: 'Added domain',
      domain_update: 'Updated domain',
      domain_delete: 'Deleted domain',
      domain_check: 'Checked domain',
      caddy_sync: 'Synced Caddy',
      docker_action: 'Docker action',
      app_create: 'Created app',
      app_update: 'Updated app',
      app_delete: 'Deleted app',
      app_action: 'App action',
      file_write: 'Edited file',
      file_mkdir: 'Created folder',
      file_delete: 'Deleted file',
      file_rename: 'Renamed file',
      file_copy: 'Copied file',
      file_chmod: 'Changed permissions',
      file_upload: 'Uploaded file',
      terminal_open: 'Opened terminal',
    };
    const toneFor = (action) => {
      if (action.includes('failed')) return 'red';
      if (action.includes('delete') || action === 'app_delete') return 'red';
      if (action.includes('create') || action.includes('add') || action.includes('enable')) return 'green';
      return '';
    };

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q
        ? entries.filter((e) => [e.action, e.user, e.detail, actionLabels[e.action] || ''].some((v) => String(v || '').toLowerCase().includes(q)))
        : entries;
      $('#audit-summary').textContent = entries.length ? `Last ${entries.length} event${entries.length === 1 ? '' : 's'}` : 'No activity recorded yet';
      if (!entries.length) {
        $('#audit-list').innerHTML = emptyState('activity', 'No activity yet', 'Sign-ins, domain changes and file edits will appear here.');
        return;
      }
      if (!list.length) {
        $('#audit-list').innerHTML = emptyState('search', 'No matches', `Nothing matches “${q}”.`);
        return;
      }
      $('#audit-list').innerHTML = `
        <div class="table-wrap"><table class="data">
          <thead><tr><th>Time</th><th>User</th><th>Event</th><th>Detail</th></tr></thead>
          <tbody>
          ${list.map((e) => `
            <tr>
              <td class="sub" style="white-space:nowrap">${esc(e.ts)}</td>
              <td>${esc(e.user)}</td>
              <td>${badge(esc(actionLabels[e.action] || e.action), toneFor(e.action))}<div class="cell-sub mono">${esc(e.action)}</div></td>
              <td class="mono sub" style="overflow-wrap:anywhere">${esc(e.detail || '—')}</td>
            </tr>`).join('')}
          </tbody>
        </table></div>`;
    };

    const load = async () => {
      const data = await GET('/api/audit');
      entries = data.entries || [];
      render();
    };
    $('#audit-search').oninput = debounce((e) => { filter = e.target.value; render(); }, 120);
    $('#audit-refresh').onclick = () => load();
    await load();
  },
});

/* ---------- settings ---------- */
registerView('/settings', {
  title: 'Settings',
  subtitle: 'Account security and appearance',
  async render(root) {
    const me = await GET('/api/auth/me');
    const pref = getThemePref();
    root.innerHTML = `
      <div class="settings-grid">
        <div class="card">
          <div class="card-head"><h3>Appearance</h3><div class="sub">Applies to this browser only</div></div>
          <div class="card-pad">
            <div class="setting-row">
              <div>
                <div style="font-weight:550;font-size:13px">Theme</div>
                <div class="sub">Choose a light or dark interface, or follow your system setting.</div>
              </div>
              <div class="segmented" role="group" aria-label="Theme">
                <button data-theme-seg="light" title="Light mode">${icon('sun', 15)} Light</button>
                <button data-theme-seg="auto" title="Follow system">${icon('monitor', 15)} Auto</button>
                <button data-theme-seg="dark" title="Dark mode">${icon('moon', 15)} Dark</button>
              </div>
            </div>
          </div>
        </div>

        <div class="card">
          <div class="card-head"><h3>Account</h3><div class="sub">Signed in as <b>${esc(me.username)}</b></div></div>
          <div class="card-pad">
            <div class="form-error" id="pw-error" hidden></div>
            <form id="pw-form" class="form-stack" novalidate>
              <div class="field"><label for="pw-current">Current password</label><input class="input" id="pw-current" type="password" autocomplete="current-password" required></div>
              <div class="field"><label for="pw-new">New password</label><input class="input" id="pw-new" type="password" autocomplete="new-password" minlength="10" required><span class="hint">At least 10 characters.</span></div>
              <div class="field"><label for="pw-confirm">Confirm new password</label><input class="input" id="pw-confirm" type="password" autocomplete="new-password" minlength="10" required></div>
              <button class="btn primary" type="submit">${icon('key', 16)} Change password</button>
            </form>
          </div>
        </div>

        <div class="card">
          <div class="card-head">
            <h3>Two-factor authentication</h3>
            ${me.totp_enabled ? badge('Enabled', 'green') : badge('Not enabled')}
          </div>
          <div class="card-pad" id="totp-box"></div>
        </div>

        <div class="card">
          <div class="card-head"><h3>Server</h3></div>
          <div class="card-pad" id="server-box"></div>
        </div>
      </div>`;

    // Theme segmented control
    $$('[data-theme-seg]').forEach((b) => {
      b.onclick = () => setTheme(b.dataset.themeSeg);
    });
    updateThemeControls(pref);

    // Password
    const pwErr = (m) => {
      const el = $('#pw-error');
      el.hidden = !m;
      el.innerHTML = m ? `${icon('alert', 16)}<span>${esc(m)}</span>` : '';
    };
    $('#pw-form').onsubmit = async (e) => {
      e.preventDefault();
      pwErr('');
      const current = $('#pw-current').value;
      const next = $('#pw-new').value;
      const confirm = $('#pw-confirm').value;
      if (next.length < 10) { pwErr('New password must be at least 10 characters.'); return; }
      if (next !== confirm) { pwErr('The new passwords do not match.'); return; }
      const btn = $('button[type=submit]', e.target);
      btn.disabled = true;
      btn.innerHTML = `<span class="spinner"></span> Saving…`;
      try {
        await POST('/api/auth/password', { current, new: next });
        toast('Password changed');
        e.target.reset();
      } catch (ex) { pwErr(ex.message); }
      btn.disabled = false;
      btn.innerHTML = `${icon('key', 16)} Change password`;
    };

    // TOTP
    const renderTotp = (enabled) => {
      const box = $('#totp-box');
      if (enabled) {
        box.innerHTML = `
          <p class="sub" style="margin:0 0 14px">Two-factor authentication is protecting this account. You will be asked for a code at sign-in.</p>
          <div class="form-error" id="totp-error" hidden></div>
          <form id="totp-off-form" class="form-stack" novalidate>
            <div class="field"><label for="totp-off-password">Password</label><input class="input" id="totp-off-password" type="password" autocomplete="current-password" required></div>
            <div class="field"><label for="totp-off-code">Authenticator code</label><input class="input" id="totp-off-code" inputmode="numeric" maxlength="6" placeholder="6-digit code" autocomplete="one-time-code" style="letter-spacing:.35em;font-family:var(--mono)"></div>
            <button class="btn danger" type="submit">${icon('shield', 16)} Disable two-factor authentication</button>
          </form>`;
        $('#totp-off-form').onsubmit = async (e) => {
          e.preventDefault();
          const err = $('#totp-error');
          err.hidden = true;
          try {
            await POST('/api/auth/totp/disable', { password: $('#totp-off-password').value, code: $('#totp-off-code').value });
            toast('Two-factor authentication disabled');
            me.totp_enabled = false;
            const card = box.closest('.card');
            const head = $('.card-head', card);
            const b = head.querySelector('.badge');
            if (b) { b.className = 'badge'; b.textContent = 'Not enabled'; }
            renderTotp(false);
          } catch (ex) {
            err.hidden = false;
            err.innerHTML = `${icon('alert', 16)}<span>${esc(ex.message)}</span>`;
          }
        };
      } else {
        box.innerHTML = `
          <p class="sub" style="margin:0 0 14px">Add a second factor: a code from your authenticator app in addition to your password.</p>
          <button class="btn primary" id="totp-start">${icon('shield', 16)} Set up two-factor authentication</button>`;
        $('#totp-start').onclick = async () => {
          try {
            const r = await POST('/api/auth/totp/setup');
            const modal = openModal({
              title: 'Set up two-factor authentication',
              icon: 'shield',
              body: `
                <div style="display:flex;gap:20px;flex-wrap:wrap;align-items:flex-start">
                  <div style="text-align:center">
                    <div class="qr">${r.qr_svg}</div>
                    <div class="sub" style="margin-top:8px">Scan with your authenticator app</div>
                  </div>
                  <div style="flex:1;min-width:220px">
                    <p class="sub" style="margin:0 0 8px">Or enter this setup key manually:</p>
                    <div class="mono" style="word-break:break-all;background:var(--surface-2);border:1px solid var(--border);border-radius:10px;padding:10px 12px">${esc(r.secret)}</div>
                    <div class="field" style="margin-top:16px">
                      <label for="totp-code">6-digit code</label>
                      <input class="input" id="totp-code" inputmode="numeric" maxlength="6" placeholder="000000" autocomplete="one-time-code" style="letter-spacing:.35em;font-family:var(--mono);font-size:16px">
                    </div>
                    <div class="form-error" id="totp-enable-error" hidden style="margin-top:12px"></div>
                  </div>
                </div>`,
              foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="totp-enable">Enable</button>`,
            });
            const btn = $('#totp-enable', modal.el);
            btn.onclick = async () => {
              const err = $('#totp-enable-error', modal.el);
              err.hidden = true;
              btn.disabled = true;
              btn.innerHTML = `<span class="spinner"></span> Verifying…`;
              try {
                await POST('/api/auth/totp/enable', { code: $('#totp-code', modal.el).value });
                toast('Two-factor authentication enabled');
                modal.close();
                me.totp_enabled = true;
                const head = box.closest('.card').querySelector('.card-head');
                const b = head.querySelector('.badge');
                if (b) { b.className = 'badge green'; b.textContent = 'Enabled'; }
                renderTotp(true);
              } catch (ex) {
                err.hidden = false;
                err.innerHTML = `${icon('alert', 16)}<span>${esc(ex.message)}</span>`;
                btn.disabled = false;
                btn.textContent = 'Enable';
              }
            };
          } catch (e) { toast(e.message, 'error'); }
        };
      }
    };
    renderTotp(me.totp_enabled);

    // Server info
    try {
      const h = state.health || await GET('/api/health');
      $('#server-box').innerHTML = `
        <div class="kv"><span>Hostname</span><b>${esc(h.hostname || '—')}</b></div>
        <div class="kv"><span>Panel version</span><b>RSPanel v${esc(h.version || '—')}</b></div>
        <div class="kv"><span>Docker</span><b>${h.docker ? badge('Available', 'green') : badge('Unavailable', 'red')}</b></div>
        ${h.hosting
          ? `<div class="kv"><span>Web server</span><b>${h.nginx?.running ? badge('Nginx running', 'green') : badge('Nginx stopped', 'red')}</b></div>
             <div class="kv"><span>Entrance</span><b>${h.entrance ? badge('Secret path only', 'green') : badge('Open root')}</b></div>`
          : `<div class="kv"><span>Caddy</span><b>${h.caddy?.running ? badge('Running', 'green') : h.caddy?.installed ? badge('Stopped', 'amber') : badge('Not installed', 'red')}</b></div>
             <div class="kv"><span>Caddy version</span><b class="mono">${esc(h.caddy?.version || '—')}</b></div>`}`;
    } catch { /* ignore */ }
  },
});

/* ---------- routing & startup ---------- */
function navigate(path) {
  if (location.hash !== '#' + path) location.hash = path;
  else renderRoute();
}
window.addEventListener('hashchange', renderRoute);

setUnauthorizedHandler(() => {
  if (state.user) logout();
});

boot().catch(() => renderAuth());
