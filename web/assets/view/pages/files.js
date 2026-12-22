/* ============================================================
   RSPanel view: files page templates.
   ============================================================ */

/* ---------- files ---------- */
function filesPageHtml() {
  return `
      <div class="card">
        <div class="card-head" style="flex-wrap:wrap">
          <div class="toolbar">
            <button class="btn sm" id="file-up" title="Parent folder" aria-label="Parent folder">${icon('arrow_up_right', 14)} Up</button>
          </div>
          <div class="toolbar">
            <button class="btn sm" id="file-mkdir">${icon('folder', 14)} New folder</button>
            <button class="btn sm" id="file-upload-btn">${icon('upload', 14)} Upload</button>
            <input type="file" id="file-upload" multiple hidden>
            <button class="btn sm" id="file-refresh" title="Refresh" aria-label="Refresh">${icon('refresh', 15)}</button>
          </div>
        </div>
        <div class="card-pad-top" style="padding-bottom:8px">
          <nav class="crumbs" id="crumbs" aria-label="Current folder"></nav>
        </div>
        <div id="files-list"></div>
      </div>`;
}

function filesCrumbsHtml(cwd) {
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
  return crumb.join('');
}

function filesEmptyHtml() {
  return emptyState('folder', 'This folder is empty', 'Upload files or create a folder to get started.');
}

function filesTableHtml(entries) {
  const rows = entries.map((f) => `
        <tr>
          <td>
            ${f.is_dir
              ? `<a href="#" data-dir="${esc(f.path)}" class="cell-title" style="display:inline-flex;align-items:center;gap:8px">${icon('folder', 17, 'file-ico dir')}${esc(f.name)}${f.symlink ? ' <span class="badge">link</span>' : ''}</a>`
              : `<span class="cell-title" style="display:inline-flex;align-items:center;gap:8px">${icon('file', 17, 'file-ico')}${esc(f.name)}${f.symlink ? ' <span class="badge">link</span>' : ''}</span>`}
          </td>
          <td class="num sub">${f.is_dir ? '—' : fmtBytes(f.size)}</td>
          <td class="sub">${f.modified ? esc(fmtTime(f.modified)) : '—'}</td>
          <td class="mono sub">${(f.mode || 0).toString(8)}</td>
          <td>
            <div class="row-actions">
              ${f.is_dir ? '' : `<button class="btn sm" data-edit="${esc(f.path)}" title="Edit" aria-label="Edit">${icon('edit', 14)}</button>`}
              ${f.is_dir ? '' : `<button class="btn sm" data-dl="${esc(f.path)}" title="Download" aria-label="Download">${icon('download', 14)}</button>`}
              <button class="btn sm danger" data-del="${esc(f.path)}" title="Delete" aria-label="Delete">${icon('trash', 14)}</button>
            </div>
          </td>
        </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
            <thead><tr><th>Name</th><th class="num">Size</th><th>Modified</th><th>Mode</th><th style="width:1%">Actions</th></tr></thead>
            <tbody>${rows}</tbody></table></div>`;
}

function filesEditorBodyHtml(content) {
  return `<textarea class="input editor" id="file-editor" spellcheck="false">${esc(content)}</textarea>`;
}
