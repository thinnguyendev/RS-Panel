/* ============================================================
   RSPanel view: files page templates.
   ============================================================ */

/* ---------- files ---------- */
const FILE_LANG_BY_EXT = {
  js: 'javascript', mjs: 'javascript', cjs: 'javascript', jsx: 'javascript',
  ts: 'javascript', tsx: 'javascript',
  json: 'javascript',
  css: 'css', scss: 'css', less: 'css',
  html: 'htmlmixed', htm: 'htmlmixed', vue: 'htmlmixed', svelte: 'htmlmixed',
  xml: 'xml', svg: 'xml',
  php: 'php',
  py: 'python',
  sh: 'shell', bash: 'shell', zsh: 'shell', env: 'shell',
  sql: 'sql',
  md: 'markdown', markdown: 'markdown',
  yml: 'yaml', yaml: 'yaml',
  rs: 'rust', toml: 'properties', ini: 'properties', conf: 'properties', cfg: 'properties',
  nginx: 'nginx',
  go: 'go',
  c: 'clike', h: 'clike', cpp: 'clike', hpp: 'clike', java: 'clike',
  dockerfile: 'dockerfile',
};

function filesLangFor(name) {
  const base = String(name || '').split('/').pop();
  if (base === 'Dockerfile') return 'dockerfile';
  const ext = base.includes('.') ? base.split('.').pop().toLowerCase() : '';
  return FILE_LANG_BY_EXT[ext] || null;
}

function filesLangLabel(mode) {
  const labels = {
    javascript: 'JavaScript / JSON', css: 'CSS', htmlmixed: 'HTML',
    xml: 'XML', php: 'PHP', python: 'Python', shell: 'Shell', sql: 'SQL',
    markdown: 'Markdown', yaml: 'YAML', rust: 'Rust', properties: 'Config',
    nginx: 'Nginx', go: 'Go', clike: 'C / C++ / Java', dockerfile: 'Dockerfile',
  };
  return labels[mode] || 'Text';
}

function filesPageHtml() {
  return `
      <div class="card files-card">
        <div class="files-bar">
          <button class="icon-btn" id="file-up" title="Parent folder" aria-label="Parent folder">${icon('arrow_up', 16)}</button>
          <form class="files-path" id="files-path-form">
            <label class="files-path-label" for="file-path">Path</label>
            <input class="input mono" id="file-path" name="path" autocomplete="off" spellcheck="false" placeholder="/">
            <button class="btn sm" type="submit">Go</button>
          </form>
          <div class="toolbar files-actions">
            <button class="btn sm" id="file-newfile">${icon('file', 14)} New file</button>
            <button class="btn sm" id="file-mkdir">${icon('folder', 14)} Folder</button>
            <button class="btn sm" id="file-upload-btn">${icon('upload', 14)} Upload</button>
            <input type="file" id="file-upload" multiple hidden>
            <button class="btn sm" id="file-archive" hidden>${icon('inbox', 14)} Archive</button>
            <button class="icon-btn" id="file-refresh" title="Refresh" aria-label="Refresh">${icon('refresh', 16)}</button>
          </div>
        </div>
        <nav class="crumbs" id="crumbs" aria-label="Current folder"></nav>
        <div id="files-list"></div>
      </div>`;
}

function filesCrumbsHtml(cwd, rootPath = '') {
  const parts = cwd ? cwd.split('/') : [];
  const crumb = [`<button data-crumb="" class="${parts.length ? '' : 'current'}">${icon('folder', 14)} ${esc(rootPath || 'root')}</button>`];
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

function filesNoMatchHtml(q) {
  return emptyState('search', 'No matches', `Nothing matches “${q}”.`);
}

function filesTableHtml(entries) {
  const rows = entries.map((f) => `
        <tr>
          <td class="file-check"><input type="checkbox" data-sel="${esc(f.path)}" aria-label="Select ${esc(f.name)}"></td>
          <td>
            ${f.is_dir
              ? `<a href="#" data-dir="${esc(f.path)}" class="file-name"><span class="file-ico dir">${icon('folder', 17)}</span>${esc(f.name)}${f.symlink ? ' <span class="badge">link</span>' : ''}</a>`
              : `<a href="#" data-open="${esc(f.path)}" class="file-name"><span class="file-ico">${icon('file', 17)}</span>${esc(f.name)}${f.symlink ? ' <span class="badge">link</span>' : ''}</a>`}
          </td>
          <td class="num sub">${f.is_dir ? '—' : fmtBytes(f.size)}</td>
          <td class="sub">${f.modified ? esc(fmtTime(f.modified)) : '—'}</td>
          <td class="mono sub">${(f.mode || 0).toString(8)}</td>
          <td>
            <div class="row-actions">
              ${f.is_dir ? '' : `<button class="btn sm" data-edit="${esc(f.path)}" title="Edit" aria-label="Edit">${icon('edit', 14)}</button>`}
              ${f.is_dir ? '' : `<button class="btn sm" data-dl="${esc(f.path)}" title="Download" aria-label="Download">${icon('download', 14)}</button>`}
              ${isArchive(f.name) ? `<button class="btn sm" data-extract="${esc(f.path)}" title="Extract here" aria-label="Extract here">${icon('inbox', 14)}</button>` : ''}
              <button class="btn sm" data-perm="${esc(f.path)}" data-mode="${(f.mode || 0).toString(8)}" title="Permissions" aria-label="Permissions">${icon('key', 14)}</button>
              <button class="btn sm" data-copy="${esc(f.path)}" title="Copy to…" aria-label="Copy to…">${icon('copy', 14)}</button>
              <button class="btn sm" data-rename="${esc(f.path)}" title="Rename" aria-label="Rename">${icon('pencil', 14)}</button>
              <button class="btn sm danger" data-del="${esc(f.path)}" title="Delete" aria-label="Delete">${icon('trash', 14)}</button>
            </div>
          </td>
        </tr>`).join('');
  return `<div class="table-wrap"><table class="data files-table">
            <thead><tr><th class="file-check"><input type="checkbox" id="files-sel-all" aria-label="Select all"></th><th>Name</th><th class="num">Size</th><th>Modified</th><th>Mode</th><th style="width:1%">Actions</th></tr></thead>
            <tbody>${rows}</tbody></table></div>`;
}

function isArchive(name) {
  const l = String(name || '').toLowerCase();
  return l.endsWith('.tar.gz') || l.endsWith('.tgz') || l.endsWith('.tar') || l.endsWith('.zip');
}

/* The editor modal: a full-height code editor with language, position and
   save state; CodeMirror is used when it loaded, a textarea otherwise. */
function filesEditorBodyHtml(path, content, lang) {
  return `
          <div class="editor-bar">
            <div class="editor-file">
              <span class="cell-title">${esc(path.split('/').pop())}</span>
              <span class="sub mono">${esc(path.split('/').slice(0, -1).join('/') || '/')}</span>
            </div>
            <div class="toolbar">
              <select class="input editor-lang" id="editor-lang" aria-label="Language"></select>
              <span class="editor-state sub" id="editor-state"></span>
              <button class="btn sm" id="editor-wrapl" aria-pressed="false" title="Toggle line wrap">${icon('list', 14)} Wrap</button>
            </div>
          </div>
          <div class="editor-shell">
            <textarea class="editor-text" id="file-editor" spellcheck="false" wrap="off">${esc(content)}</textarea>
          </div>`;
}

function filesNewFileBodyHtml() {
  return `
          <div class="form-error" id="file-new-error" hidden></div>
          <div class="form-stack">
            <div class="field">
              <label for="file-new-name">File name</label>
              <input class="input mono" id="file-new-name" placeholder="index.html" autocomplete="off" spellcheck="false" required>
              <span class="hint">Use a path with slashes to create a file in a sub-folder, e.g. <span class="mono">css/app.css</span>.</span>
            </div>
          </div>`;
}

function filesRenameBodyHtml(path, name) {
  return `
          <div class="form-error" id="file-rename-error" hidden></div>
          <div class="form-stack">
            <div class="field">
              <label for="file-rename-name">New name</label>
              <input class="input mono" id="file-rename-name" value="${esc(name)}" autocomplete="off" spellcheck="false" required>
              <span class="hint">Rename inside <span class="mono">${esc(path.split('/').slice(0, -1).join('/') || '/')}</span>. Use a path to move it to another folder.</span>
            </div>
          </div>`;
}

function filesNewFolderBodyHtml() {
  return `
          <div class="form-error" id="file-new-error" hidden></div>
          <div class="form-stack">
            <div class="field">
              <label for="file-new-name">Folder name</label>
              <input class="input mono" id="file-new-name" placeholder="assets" autocomplete="off" spellcheck="false" required>
              <span class="hint">Relative to the folder you are in.</span>
            </div>
          </div>`;
}

function filesPermBodyHtml(path, mode) {
  return `
          <div class="form-error" id="file-perm-error" hidden></div>
          <div class="form-stack">
            <div class="field">
              <label for="file-perm-mode">Mode (octal, e.g. 644 or 755)</label>
              <input class="input mono" id="file-perm-mode" value="${esc(mode)}" autocomplete="off" spellcheck="false" maxlength="4">
              <span class="hint">Applies to <span class="mono">${esc(path)}</span>.</span>
            </div>
          </div>`;
}

function filesCopyBodyHtml(path) {
  return `
          <div class="form-error" id="file-copy-error" hidden></div>
          <div class="form-stack">
            <div class="field">
              <label for="file-copy-dest">Destination path</label>
              <input class="input mono" id="file-copy-dest" value="${esc(path + '.copy')}" autocomplete="off" spellcheck="false">
              <span class="hint">Relative to the managed root. The destination must not exist yet.</span>
            </div>
          </div>`;
}

function filesArchiveBodyHtml(dest) {
  return `
          <div class="form-error" id="file-archive-error" hidden></div>
          <div class="form-stack">
            <div class="field">
              <label for="file-archive-dest">Archive path</label>
              <input class="input mono" id="file-archive-dest" value="${esc(dest)}" autocomplete="off" spellcheck="false">
              <span class="hint">The selected entries are packed into a .tar.gz inside the managed root.</span>
            </div>
          </div>`;
}
