/* ============================================================
   RSPanel view: small UI builders, toast and modal stack.
   Pure rendering/DOM helpers — no API access, no business state.
   ============================================================ */

/* ---------- small UI builders ---------- */
function emptyState(iconName, title, text, extra = '') {
  return `<div class="empty">
    <div class="empty-icon">${icon(iconName, 22)}</div>
    <b>${esc(title)}</b>
    ${text ? `<p>${esc(text)}</p>` : ''}
    ${extra}
  </div>`;
}
function loadingBlock(text = 'Loading…') {
  return `<div class="view-loading"><span class="spinner"></span><span class="sub" style="margin-left:10px">${esc(text)}</span></div>`;
}
function errorBlock(msg) {
  return `<div class="card card-pad"><div class="form-error" style="margin:0">${icon('alert', 16)}<span>${esc(msg)}</span></div></div>`;
}
function badge(text, tone = '') {
  return `<span class="badge ${tone}">${text}</span>`;
}
function statusPill(text, ok, title = '') {
  return `<span class="pill ${ok ? 'ok' : 'bad'}" ${title ? `title="${esc(title)}"` : ''}><span class="dot"></span>${esc(text)}</span>`;
}
function iconAction(name, title, attrs = '') {
  return `<button class="icon-btn" title="${esc(title)}" aria-label="${esc(title)}" ${attrs}>${icon(name, 16)}</button>`;
}

/* ---------- toast ---------- */
function toastContainer() {
  let c = $('#toasts');
  if (!c) { c = document.createElement('div'); c.id = 'toasts'; c.className = 'toasts'; document.body.appendChild(c); }
  return c;
}
function toast(msg, kind = 'ok', timeout = 4200) {
  const c = toastContainer();
  const icons = { ok: 'check', error: 'alert', info: 'info' };
  const el = document.createElement('div');
  el.className = `toast ${kind === 'error' ? 'error' : kind === 'info' ? 'info' : ''}`;
  el.innerHTML = `${icon(icons[kind] || 'check', 16)}<div style="flex:1">${esc(msg)}</div>`;
  c.appendChild(el);
  setTimeout(() => {
    el.style.opacity = '0';
    el.style.transform = 'translateY(6px)';
    setTimeout(() => el.remove(), 200);
  }, timeout);
}

/* ---------- modal ---------- */
let modalStack = [];
function openModal({ title = '', icon: iconName = '', body = '', foot = '', wide = false, onClose = null, dismissible = true }) {
  const backdrop = document.createElement('div');
  backdrop.className = 'modal-backdrop';
  backdrop.innerHTML = `
    <div class="modal ${wide ? 'wide' : ''}" role="dialog" aria-modal="true">
      <div class="modal-head">
        <div class="modal-title">${iconName ? icon(iconName, 18) : ''}<span>${esc(title)}</span></div>
        <button class="icon-btn" data-modal-close aria-label="Close">${icon('x', 18)}</button>
      </div>
      <div class="modal-body"></div>
      ${foot ? `<div class="modal-foot"></div>` : ''}
    </div>`;
  const bodyEl = $('.modal-body', backdrop);
  const footEl = $('.modal-foot', backdrop);
  if (typeof body === 'string') bodyEl.innerHTML = body; else if (body) bodyEl.appendChild(body);
  if (footEl) { if (typeof foot === 'string') footEl.innerHTML = foot; else if (foot) footEl.appendChild(foot); }
  const handle = {
    el: backdrop, body: bodyEl, foot: footEl,
    close() {
      if (!backdrop.isConnected) return;
      backdrop.remove();
      modalStack = modalStack.filter((h) => h !== handle);
      if (onClose) onClose();
    },
  };
  const close = () => { if (dismissible) handle.close(); };
  $$('[data-modal-close]', backdrop).forEach((b) => (b.onclick = close));
  backdrop.addEventListener('mousedown', (e) => { if (e.target === backdrop) close(); });
  document.body.appendChild(backdrop);
  modalStack.push(handle);
  setTimeout(() => {
    const f = bodyEl.querySelector('input:not([type=hidden]), textarea, select');
    if (f) f.focus();
  }, 30);
  return handle;
}
function closeAllModals() { [...modalStack].reverse().forEach((m) => m.close()); }
function clearModals() {
  modalStack.forEach((m) => m.el.remove());
  modalStack = [];
}
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && modalStack.length) {
    const top = modalStack[modalStack.length - 1];
    const btn = top.el.querySelector('[data-modal-close]');
    if (btn && !btn.disabled) btn.click();
  }
});
function closeModal() { if (modalStack.length) modalStack[modalStack.length - 1].close(); }

function confirmDialog({ title = 'Confirm', message = '', confirmLabel = 'Confirm', danger = false } = {}) {
  return new Promise((resolve) => {
    let decided = false;
    const done = (v) => { if (decided) return; decided = true; resolve(v); };
    const h = openModal({
      title,
      icon: danger ? 'alert' : 'info',
      body: `<p style="margin:0;color:var(--text-2);font-size:13px;line-height:1.6">${esc(message)}</p>`,
      foot: `<button class="btn" data-no>Cancel</button><button class="btn primary ${danger ? 'danger-solid' : ''}" data-yes>${esc(confirmLabel)}</button>`,
      onClose: () => done(false),
    });
    $('[data-no]', h.el).onclick = () => { done(false); h.close(); };
    $('[data-yes]', h.el).onclick = () => { done(true); h.close(); };
    $('[data-yes]', h.el).focus();
  });
}
