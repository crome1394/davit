// Talks to the server. Every request carries the header the server's
// cross-site check asks for; a 401 anywhere means the session ended.

export class ApiError extends Error {
  constructor(status, data) {
    super((data && data.error) || `Request failed (${status}).`);
    this.status = status;
    this.data = data || {};
  }
}

export async function api(method, path, body, { raw = false } = {}) {
  const headers = { 'X-Davit': '1' };
  let payload;
  if (body !== undefined && body !== null) {
    if (raw) {
      payload = body;
      headers['Content-Type'] = 'application/octet-stream';
    } else {
      payload = JSON.stringify(body);
      headers['Content-Type'] = 'application/json';
    }
  }
  let res;
  try {
    res = await fetch('/api' + path, { method, headers, body: payload, credentials: 'same-origin' });
  } catch {
    throw new ApiError(0, { error: 'Cannot reach the server. Check your connection.' });
  }
  let data = null;
  const text = await res.text();
  if (text) {
    try { data = JSON.parse(text); } catch { data = { error: text.slice(0, 200) }; }
  }
  if (!res.ok) {
    if (res.status === 401 && path !== '/login' && path !== '/session') {
      window.dispatchEvent(new Event('davit:signed-out'));
    }
    throw new ApiError(res.status, data);
  }
  return data;
}

export const get = (path) => api('GET', path);
export const post = (path, body = {}) => api('POST', path, body);
export const put = (path, body = {}) => api('PUT', path, body);
export const del = (path) => api('DELETE', path);
