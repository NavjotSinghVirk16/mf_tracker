export const state = {
    token: localStorage.getItem('mf_token') || '',
    user: { user_id: '', role: 'user', display_name: '', email: '' },
};

const inrFmt = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 2 });
export const inrCompact = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', notation: 'compact', maximumFractionDigits: 2 });

export function fmtINR(v) { return inrFmt.format(v || 0); }
export function signClass(v) { return v > 0 ? 'text-gain' : (v < 0 ? 'text-loss' : 'text-slate-300'); }
export function escHtml(s) {
    return String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

export function formatBytes(bytes) {
    if (!bytes) return '0 B';
    const units = ['B', 'KB', 'MB', 'GB'];
    let idx = 0, val = bytes;
    while (val >= 1024 && idx < units.length - 1) { val /= 1024; idx++; }
    return `${val.toFixed(1)} ${units[idx]}`;
}

export async function apiFetch(url, options = {}) {
    const headers = options.headers || {};
    if (state.token) headers['Authorization'] = `Bearer ${state.token}`;
    const res = await fetch(url, { ...options, headers });
    if (res.status === 401 && window.logout) {
        window.logout();
        throw new Error('Session expired');
    }
    return res;
}
