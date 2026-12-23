/* ============================================================
   RSPanel presenter: files controller.
   ============================================================ */

/* ---------- files ---------- */
registerView('/files', {
  title: 'Files',
  subtitle: 'Browse and edit files inside the managed root',
  async render(root) {
    root.innerHTML = filesPageHtml();

    let cwd = '';
    let lastGoodCwd = '';
    let rootPath = '';
    let entries = [];
    let busy = false;
    let filter = '';

    const absPath = () => (rootPath ? rootPath + (cwd ? '/' + cwd : '') : '/' + cwd);

    const setCwd = (p) => {
      cwd = String(p || '').replace(/^\/+/, '').replace(/\/+$/, '');
      const input = $('#file-path');
      if (input) input.value = absPath();
      load();
    };

    const renderCrumbs = () => {
      $('#crumbs').innerHTML = filesCrumbsHtml(cwd, rootPath);
      $$('#crumbs [data-crumb]').forEach((b) => { b.onclick = () => setCwd(b.dataset.crumb); });
      const input = $('#file-path');
      if (input && document.activeElement !== input) input.value = absPath();
    };

    const showPathError = (msg) => {
      const input = $('#file-path');
      if (!input) return;
      input.classList.toggle('invalid', !!msg);
      input.title = msg || '';
      if (msg) toast(msg, 'error');
    };

    /* A path typed in the bar is resolved against the managed root. Absolute
       paths (with the root prefix) and leading "/" are accepted. */
    const normalizeTypedPath = (raw) => {
      let p = String(raw || '').trim();
      if (!p) return '';
      if (rootPath && (p === rootPath || p.startsWith(rootPath + '/'))) {
        p = p.slice(rootPath.length);
      }
      return p.replace(/^\/+/, '').replace(/\/+$/, '');
    };

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q ? entries.filter((f) => f.name.toLowerCase().includes(q)) : entries;
      if (!entries.length && !q) {
        $('#files-list').innerHTML = filesEmptyHtml();
        return;
      }
      if (!list.length) {
        $('#files-list').innerHTML = filesNoMatchHtml(q);
        return;
      }
      $('#files-list').innerHTML = filesTableHtml(list);

      $$('#files-list [data-dir]').forEach((a) => {
        a.onclick = (e) => { e.preventDefault(); setCwd(a.dataset.dir); };
      });
      $$('#files-list [data-open]').forEach((a) => {
        a.onclick = (e) => { e.preventDefault(); openEditor(a.dataset.open); };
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
        b.onclick = () => openEditor(b.dataset.edit);
      });
      $$('#files-list [data-rename]').forEach((b) => {
        b.onclick = () => openRename(b.dataset.rename);
      });
      $$('#files-list [data-perm]').forEach((b) => {
        b.onclick = () => openPerm(b.dataset.perm, b.dataset.mode);
      });
      $$('#files-list [data-copy]').forEach((b) => {
        b.onclick = () => openCopy(b.dataset.copy);
      });
      $$('#files-list [data-extract]').forEach((b) => {
        b.onclick = () => extractArchive(b.dataset.extract);
      });
      wireSelection();
    };

    /* Selection drives the Archive button: it appears only when at least
       one entry is ticked and packs the current folder. */
    const wireSelection = () => {
      const boxes = $$('#files-list [data-sel]');
      const all = $('#files-sel-all');
      const archiveBtn = $('#file-archive');
      const count = () => boxes.filter((b) => b.checked).length;
      const refresh = () => {
        const n = count();
        if (archiveBtn) {
          archiveBtn.hidden = n === 0;
          archiveBtn.innerHTML = `${icon('inbox', 14)} Archive (${n})`;
        }
        if (all) all.checked = boxes.length > 0 && n === boxes.length;
      };
      boxes.forEach((b) => { b.onchange = refresh; });
      if (all) all.onchange = () => { boxes.forEach((b) => { b.checked = all.checked; }); refresh(); };
      refresh();
    };

    const openArchive = () => {
      const paths = $$('#files-list [data-sel]').filter((b) => b.checked).map((b) => b.dataset.sel);
      if (!paths.length) { toast('Select at least one file or folder', 'error'); return; }
      const stamp = new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14);
      const dest = cwd ? `${cwd}/archive-${stamp}.tar.gz` : `archive-${stamp}.tar.gz`;
      const modal = openModal({
        title: 'Create archive',
        icon: 'inbox',
        body: filesArchiveBodyHtml(dest),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="file-archive-save">${icon('check', 14)} Create archive</button>`,
      });
      const err = $('#file-archive-error', modal.el);
      $('#file-archive-save', modal.el).onclick = async () => {
        err.hidden = true;
        try {
          const r = await POST('/api/files/archive', { paths, dest: $('#file-archive-dest', modal.el).value.trim() });
          modal.close();
          toast(`Archive created: ${r.path}`);
          await load();
        } catch (e) { err.hidden = false; err.textContent = e.message; }
      };
    };

    const extractArchive = async (path) => {
      const base = path.split('/').pop().replace(/\.(tar\.gz|tgz|tar|zip)$/i, '');
      const dest = cwd ? `${cwd}/${base}` : base;
      const ok = await confirmDialog({
        title: 'Extract archive',
        message: `Extract ${path} into ${dest || '/'}?`,
        confirmLabel: 'Extract',
      });
      if (!ok) return;
      try {
        const r = await POST('/api/files/extract', { path, dest });
        toast(`Extracted to ${r.path}`);
        await load();
      } catch (e) { toast(e.message, 'error', 8000); }
    };

    const openPerm = (path, mode) => {
      const modal = openModal({
        title: `Permissions · ${path.split('/').pop()}`,
        icon: 'key',
        body: filesPermBodyHtml(path, mode),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="file-perm-save">Apply</button>`,
      });
      const err = $('#file-perm-error', modal.el);
      $('#file-perm-save', modal.el).onclick = async () => {
        const raw = $('#file-perm-mode', modal.el).value.trim();
        err.hidden = true;
        if (!/^[0-7]{3,4}$/.test(raw)) { err.hidden = false; err.textContent = 'Use 3 or 4 octal digits, e.g. 644 or 755.'; return; }
        try {
          await POST('/api/files/chmod', { path, mode: parseInt(raw, 8) });
          modal.close();
          toast('Permissions updated');
          await load();
        } catch (e) { err.hidden = false; err.textContent = e.message; }
      };
    };

    const openCopy = (path) => {
      const modal = openModal({
        title: `Copy · ${path.split('/').pop()}`,
        icon: 'copy',
        body: filesCopyBodyHtml(path),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="file-copy-save">Copy</button>`,
      });
      const err = $('#file-copy-error', modal.el);
      $('#file-copy-save', modal.el).onclick = async () => {
        const dest = $('#file-copy-dest', modal.el).value.trim();
        err.hidden = true;
        if (!dest) { err.hidden = false; err.textContent = 'Enter a destination path.'; return; }
        try {
          await POST('/api/files/copy', { from: path, to: dest });
          modal.close();
          toast('Copied');
          await load();
        } catch (e) { err.hidden = false; err.textContent = e.message; }
      };
    };

    const openRename = (path) => {
      const name = path.split('/').pop();
      const parent = path.split('/').slice(0, -1).join('/');
      const modal = openModal({
        title: `Rename · ${name}`,
        icon: 'pencil',
        body: filesRenameBodyHtml(path, name),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="file-rename-save">Rename</button>`,
      });
      const input = $('#file-rename-name', modal.el);
      const err = $('#file-rename-error', modal.el);
      const submit = async () => {
        const next = input.value.trim();
        err.hidden = true;
        if (!next) { err.hidden = false; err.textContent = 'Enter a new name.'; return; }
        if (next.split('/').some((seg) => seg === '..' || seg === '.')) {
          err.hidden = false; err.textContent = 'The name cannot contain . or .. path segments.';
          return;
        }
        const target = next.startsWith('/') ? next.replace(/^\/+/, '') : (parent ? `${parent}/${next}` : next);
        if (target === path) { modal.close(); return; }
        try {
          await POST('/api/files/rename', { from: path, to: target });
          toast('Renamed');
          modal.close();
          await load();
        } catch (e) { err.hidden = false; err.textContent = e.message; }
      };
      $('#file-rename-save', modal.el).onclick = submit;
      input.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); submit(); } });
      input.select();
      input.focus();
    };

    const openEditor = async (path) => {
      try {
        const r = await GET('/api/files/read?path=' + encodeURIComponent(path));
        if (r.binary) { toast('Binary file — use Download instead.', 'error'); return; }
        await openEditorModal(path, r.content);
      } catch (e) { toast(e.message, 'error'); }
    };

    const openEditorModal = async (path, content) => {
      const name = path.split('/').pop();
      const lang = filesLangFor(name);
      let allowClose = false;
      let dirty = false;
      const modal = openModal({
        title: `Edit · ${path}`,
        icon: 'code',
        wide: true,
        body: filesEditorBodyHtml(path, content, lang),
        foot: `<button class="btn" data-modal-close>Close</button><button class="btn primary" id="file-save">${icon('check', 14)} Save</button>`,
        onClose: () => {
          document.title = 'Files · RSPanel';
        },
      });
      modal.el.classList.add('editor-modal');
      /* Closing with unsaved edits asks first. The Close button and Escape
         route through the modal's own close; intercept both. */
      modal.el.querySelectorAll('[data-modal-close]').forEach((b) => {
        b.addEventListener('click', async (e) => {
          if (allowClose || !dirty) return;
          e.stopImmediatePropagation();
          const ok = await confirmDialog({
            title: 'Discard changes',
            message: `Discard unsaved changes to ${path}?`,
            confirmLabel: 'Discard', danger: true,
          });
          if (ok) { allowClose = true; b.click(); }
        }, true);
      });

      const ta = $('#file-editor', modal.el);
      const langSel = $('#editor-lang', modal.el);
      const stateEl = $('#editor-state', modal.el);
      const wrapBtn = $('#editor-wrapl', modal.el);
      const saveBtn = $('#file-save', modal.el);

      const langOptions = ['', lang, ...Object.values(FILE_LANG_BY_EXT)]
        .filter((v, i, a) => v && a.indexOf(v) === i);
      langSel.innerHTML = `<option value="">Plain text</option>` + langOptions.map((m) =>
        `<option value="${esc(m)}" ${m === lang ? 'selected' : ''}>${esc(filesLangLabel(m))}</option>`).join('');

      const setState = (text) => { if (stateEl) stateEl.textContent = text; };

      const applyWrap = (on) => {
        if (cm) cm.setOption('lineWrapping', on);
        else ta.setAttribute('wrap', on ? 'soft' : 'off');
        wrapBtn.classList.toggle('active', on);
        wrapBtn.setAttribute('aria-pressed', String(on));
      };

      const currentText = () => (cm ? cm.getValue() : ta.value);
      const markDirty = () => {
        if (dirty) return;
        dirty = true;
        setState('Unsaved');
        modal.el.classList.add('is-dirty');
        document.title = `* ${name} · RSPanel`;
      };

      // CodeMirror is vendored and loaded with the page; fall back to the
      // plain textarea if it is somehow missing.
      if (window.CodeMirror) {
        cm = window.CodeMirror.fromTextArea(ta, {
          mode: lang || null,
          lineNumbers: true,
          indentUnit: 2,
          tabSize: 2,
          indentWithTabs: false,
          lineWrapping: false,
          autoCloseBrackets: true,
          matchBrackets: true,
          styleActiveLine: true,
          foldGutter: true,
          gutters: ['CodeMirror-linenumbers', 'CodeMirror-foldgutter'],
          extraKeys: {
            'Ctrl-S': () => saveBtn.click(),
            'Cmd-S': () => saveBtn.click(),
            'Ctrl-F': 'findPersistent',
            'Cmd-F': 'findPersistent',
            'Ctrl-/': 'toggleComment',
            'Cmd-/': 'toggleComment',
            'Tab': (c) => c.replaceSelection('  ', 'end'),
          },
        });
        ta.classList.add('editor-fallback-hidden');
        cm.setSize('100%', '100%');
        cm.on('change', markDirty);
        cm.on('cursorActivity', () => {
          const pos = cm.getCursor();
          setState(dirty ? 'Unsaved' : '');
          stateEl.textContent = `${dirty ? 'Unsaved · ' : ''}Ln ${pos.line + 1}, Col ${pos.ch + 1}`;
        });
        wrapBtn.onclick = () => applyWrap(!cm.getOption('lineWrapping'));
        cm.focus();
      } else {
        setState('');
        wrapBtn.classList.toggle('active', true);
        ta.setAttribute('wrap', 'soft');
        wrapBtn.onclick = () => applyWrap(!wrapBtn.classList.contains('active'));
        ta.addEventListener('input', markDirty);
        ta.addEventListener('keyup', () => {
          const pos = ta.selectionStart;
          const before = ta.value.slice(0, pos).split('\n');
          stateEl.textContent = `${dirty ? 'Unsaved · ' : ''}Ln ${before.length}, Col ${before[before.length - 1].length + 1}`;
        });
        ta.addEventListener('keydown', (e) => {
          if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
            e.preventDefault(); e.stopPropagation(); saveBtn.click();
          }
        });
        ta.focus();
      }

      langSel.onchange = () => {
        const mode = langSel.value || null;
        if (cm) cm.setOption('mode', mode);
      };

      saveBtn.onclick = async () => {
        saveBtn.disabled = true;
        const old = saveBtn.innerHTML;
        saveBtn.innerHTML = `<span class="spinner"></span> Saving…`;
        try {
          await POST('/api/files/write', { path, content: currentText() });
          dirty = false;
          allowClose = true;
          modal.el.classList.remove('is-dirty');
          setState('Saved');
          document.title = 'Files · RSPanel';
          toast('File saved');
          modal.close();
          await load();
        } catch (e) {
          toast(e.message, 'error');
          saveBtn.disabled = false;
          saveBtn.innerHTML = old;
        }
      };
    };

    const openNew = (kind) => {
      const isFile = kind === 'file';
      const modal = openModal({
        title: isFile ? 'New file' : 'New folder',
        icon: isFile ? 'file' : 'folder',
        body: isFile ? filesNewFileBodyHtml() : filesNewFolderBodyHtml(),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="file-new-create">Create</button>`,
      });
      const input = $('#file-new-name', modal.el);
      const err = $('#file-new-error', modal.el);
      const create = async () => {
        const name = input.value.trim();
        err.hidden = true;
        if (!name) { err.hidden = false; err.textContent = 'Enter a name.'; return; }
        if (name.split('/').some((seg) => seg === '..' || seg === '.')) {
          err.hidden = false; err.textContent = 'The name cannot contain . or .. path segments.';
          return;
        }
        if (name.startsWith('/')) { err.hidden = false; err.textContent = 'Use a relative name, without a leading slash.'; return; }
        const target = cwd ? `${cwd}/${name}` : name;
        try {
          if (isFile) {
            await POST('/api/files/write', { path: target, content: '', create_only: true });
            toast('File created');
          } else {
            await POST('/api/files/mkdir', { path: target });
            toast('Folder created');
          }
          modal.close();
          await load();
          if (isFile) openEditor(target);
        } catch (e) { err.hidden = false; err.textContent = e.message; }
      };
      $('#file-new-create', modal.el).onclick = create;
      input.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); create(); } });
      input.focus();
    };

    const load = async () => {
      if (busy) return;
      busy = true;
      try {
        renderCrumbs();
        $('#files-list').innerHTML = loadingBlock();
        const data = await GET('/api/files/list?path=' + encodeURIComponent(cwd));
        entries = data.entries || [];
        if (data.root) rootPath = data.root;
        lastGoodCwd = cwd;
        renderCrumbs();
        render();
      } catch (e) {
        $('#files-list').innerHTML = errorBlock(e.message);
        entries = [];
        // Roll the address bar and breadcrumbs back to the folder that
        // actually loaded, not the path that failed.
        cwd = lastGoodCwd;
        const input = $('#file-path');
        if (input) input.value = absPath();
        renderCrumbs();
      } finally { busy = false; }
    };

    $('#files-path-form').onsubmit = (e) => {
      e.preventDefault();
      const target = normalizeTypedPath($('#file-path').value);
      showPathError('');
      if (target === cwd) { load(); return; }
      setCwd(target);
    };
    $('#file-up').onclick = () => setCwd(cwd.split('/').slice(0, -1).join('/'));
    $('#file-refresh').onclick = () => load();
    $('#file-mkdir').onclick = () => openNew('folder');
    $('#file-newfile').onclick = () => openNew('file');
    $('#file-archive').onclick = openArchive;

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
        const count = input.files.length;
        for (const f of input.files) fd.append('files', f, f.name);
        const r = await fetch(apiUrl('/api/files/upload'), { method: 'POST', body: fd, credentials: 'same-origin' });
        if (!r.ok) {
          let msg = `Upload failed (${r.status})`;
          try { msg = (await r.json()).error || msg; } catch {}
          throw new Error(msg);
        }
        input.value = '';
        toast(`Uploaded ${count} file${count === 1 ? '' : 's'}`);
        await load();
      } catch (e) { toast(e.message, 'error'); }
      btn.disabled = false;
      btn.innerHTML = old;
    };

    await load();
  },
});
