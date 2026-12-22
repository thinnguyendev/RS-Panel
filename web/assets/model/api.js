/* ============================================================
   RSPanel model: base path, API client and HTTP helpers.
   Reads location only to derive the secret entrance prefix.
   ============================================================ */

/* ---------- base path / API ---------- */
// When RSPanel is served under a secret entrance ("/my-secret-entrance"), every URL the
// browser uses must carry that prefix. The server rewrites the prefix away, so
// fetch()/WebSocket URLs are built from the current document location.
const BASE_PATH = (() => {
  // Derive from the initial document URL at script load, e.g. "/my-secret-entrance".
  const p = location.pathname.replace(/\/+$/, '');
  return p === '' ? '' : p;
})();
function apiUrl(path) {
  if (path.startsWith('http://') || path.startsWith('https://')) return path;
  if (path.startsWith(BASE_PATH + '/')) return path;
  return BASE_PATH + (path.startsWith('/') ? path : '/' + path);
}
function wsUrl(path) {
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${proto}//${location.host}${apiUrl(path)}`;
}
// History routes stay relative to the entrance: "#/sites" is just a hash, and
// the document URL is always BASE_PATH + "/".
function pageBase() {
  return (BASE_PATH || '') + '/';
}
class ApiError extends Error {
  constructor(message, status) { super(message); this.status = status; }
}
let unauthorizedHandler = () => {};
function setUnauthorizedHandler(fn) { unauthorizedHandler = fn; }

async function api(method, path, body) {
  const opts = { method, headers: {}, credentials: 'same-origin' };
  if (body !== undefined) {
    opts.headers['Content-Type'] = 'application/json';
    opts.body = JSON.stringify(body);
  }
  let res;
  try {
    res = await fetch(apiUrl(path), opts);
  } catch (e) {
    throw new ApiError('Cannot reach the server. Is it still running?', 0);
  }
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch { data = { raw: text }; }
  if (res.status === 401 && !path.startsWith('/api/auth/login') && !path.startsWith('/api/auth/bootstrap')) {
    unauthorizedHandler();
    throw new ApiError(data?.error || 'Unauthorized', 401);
  }
  if (!res.ok) {
    const msg = data?.error || data?.raw || `${res.status} ${res.statusText}`;
    throw new ApiError(typeof msg === 'string' ? msg : JSON.stringify(msg), res.status);
  }
  return data;
}
const GET = (p) => api('GET', p);
const POST = (p, b = {}) => api('POST', p, b);
const PUT = (p, b) => api('PUT', p, b);
const DEL = (p) => api('DELETE', p);
