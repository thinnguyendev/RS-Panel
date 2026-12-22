/* ============================================================
   RSPanel presenter: files controller.
   ============================================================ */

/* ---------- files ---------- */
registerView('/files', {
  title: 'Files',
  subtitle: 'Browse and edit files inside the managed root',
  async render(root) {
    root.innerHTML = filesPageHtml();
    root.querySelector('.card').classList.add('files-card');

    let cwd = '';
    let entries = [];
    let busy = false;

    const setCwd = (p) => {
      cwd = p.replace(/^\/+/, '').replace(/\/+$/, '');
      load();
    };

    const renderCrumbs = () => {
      $('#crumbs').innerHTML = filesCrumbsHtml(cwd);
      $$('#crumbs [data-crumb]').forEach((b) => { b.onclick = () => setCwd(b.dataset.crumb); });
    };

    const render = () => {
      $('#files-list').innerHTML = entries.length ? filesTableHtml(entries) : filesEmptyHtml();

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
              body: filesEditorBodyHtml(r.content),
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
